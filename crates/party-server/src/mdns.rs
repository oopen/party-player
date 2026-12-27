//! mDNS advertisement for the guest server.
//!
//! The advertised records are intentionally minimal: the DNS-SD service instance name, the host
//! name and three TXT entries (`v`, `id`, `name`). The invite token, tunnel URLs and participant
//! data are never published over mDNS.

use std::net::IpAddr;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceInfo};

/// DNS-SD service type advertised on the LAN.
pub const MDNS_SERVICE_TYPE: &str = "_partyplayer._tcp.local.";

/// Maximum wire length of a single DNS label (RFC 1035).
const MAX_INSTANCE_LABEL_BYTES: usize = 63;

/// Maximum byte length of the party name inside the TXT record (well below the 255-byte TXT
/// property limit once the `name=` key is added).
const MAX_TXT_NAME_BYTES: usize = 128;

/// Time to wait for the mDNS daemon to acknowledge unregister/shutdown.
const MDNS_STATUS_TIMEOUT: Duration = Duration::from_millis(500);

/// Normalises a party name for public service metadata: control characters and repeated
/// whitespace are collapsed and an empty name falls back to `Party`.
pub(crate) fn sanitize_party_name(party_name: &str) -> String {
    let collapsed = party_name
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        "Party".to_owned()
    } else {
        collapsed
    }
}

/// Byte length of one character in its DNS-SD instance-label wire form (`.` and `\` are escaped
/// by `mdns-sd`).
fn escaped_label_len(ch: char) -> usize {
    match ch {
        '.' | '\\' => 2,
        _ => ch.len_utf8(),
    }
}

/// Builds the DNS-SD instance label `<party name> (<short id>)`, truncated so that the escaped
/// wire label never exceeds 63 bytes.
pub(crate) fn build_instance_name(party_name: &str, short_id: &str) -> String {
    let clean = sanitize_party_name(party_name);
    let suffix = format!(" ({short_id})");
    let budget = MAX_INSTANCE_LABEL_BYTES.saturating_sub(suffix.len());
    let mut used = 0usize;
    let mut truncated = String::new();
    for ch in clean.chars() {
        let width = escaped_label_len(ch);
        if used + width > budget {
            break;
        }
        truncated.push(ch);
        used += width;
    }
    let truncated = truncated.trim_end();
    let base = if truncated.is_empty() {
        "Party"
    } else {
        truncated
    };
    format!("{base}{suffix}")
}

/// Truncates `input` to at most `max_bytes` bytes on a UTF-8 character boundary.
pub(crate) fn truncate_utf8(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].trim_end()
}

/// TXT properties advertised for a party. Only version, non-secret short id and party name.
pub(crate) fn txt_properties(party_name: &str, short_id: &str) -> [(&'static str, String); 3] {
    let clean = sanitize_party_name(party_name);
    let truncated = truncate_utf8(&clean, MAX_TXT_NAME_BYTES);
    let name = if truncated.is_empty() {
        "Party".to_owned()
    } else {
        truncated.to_owned()
    };
    [
        ("v", "1".to_owned()),
        ("id", short_id.to_owned()),
        ("name", name),
    ]
}

/// Host name advertised for a party: `party-<shortid>.local.`.
pub(crate) fn service_host(short_id: &str) -> String {
    format!("party-{short_id}.local.")
}

/// Builds the complete mDNS service description for a party.
pub(crate) fn service_info(
    party_name: &str,
    short_id: &str,
    ip: IpAddr,
    port: u16,
) -> Result<ServiceInfo, String> {
    let instance = build_instance_name(party_name, short_id);
    let host = service_host(short_id);
    let properties = txt_properties(party_name, short_id);
    ServiceInfo::new(
        MDNS_SERVICE_TYPE,
        &instance,
        &host,
        ip,
        port,
        &properties[..],
    )
    .map_err(|err| format!("mdns service description is invalid: {err}"))
}

/// A registered mDNS service that unregisters and stops its daemon on shutdown.
pub(crate) struct MdnsRegistration {
    daemon: ServiceDaemon,
    fullname: String,
}

impl MdnsRegistration {
    /// Starts an mDNS daemon and registers the party service. Errors are returned as plain
    /// strings so the caller can keep serving HTTP even when mDNS is unavailable.
    pub(crate) fn register(
        party_name: &str,
        short_id: &str,
        ip: IpAddr,
        port: u16,
    ) -> Result<Self, String> {
        let service = service_info(party_name, short_id, ip, port)?;
        let fullname = service.get_fullname().to_owned();
        let daemon =
            ServiceDaemon::new().map_err(|err| format!("mdns daemon could not start: {err}"))?;
        if let Err(err) = daemon.register(service) {
            let _ = daemon.shutdown();
            return Err(format!("mdns service could not be registered: {err}"));
        }
        Ok(Self { daemon, fullname })
    }

    /// Full DNS-SD service instance name (used for unregister).
    pub(crate) fn fullname(&self) -> &str {
        &self.fullname
    }

    /// Unregisters the service (sending goodbye packets) and shuts the daemon down.
    pub(crate) fn shutdown(self) {
        if let Ok(status) = self.daemon.unregister(&self.fullname) {
            let _ = status.recv_timeout(MDNS_STATUS_TIMEOUT);
        }
        if let Ok(status) = self.daemon.shutdown() {
            let _ = status.recv_timeout(MDNS_STATUS_TIMEOUT);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[test]
    fn service_info_advertises_only_safe_metadata() {
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 42));
        let info = service_info("Friday Night", "a1b2c3", ip, 43123).expect("service info");

        assert_eq!(
            info.get_fullname(),
            "Friday Night (a1b2c3)._partyplayer._tcp.local."
        );
        assert_eq!(info.get_hostname(), "party-a1b2c3.local.");
        assert_eq!(info.get_port(), 43123);
        assert!(info.get_addresses().contains(&ip));

        let properties = info.get_properties();
        assert_eq!(properties.len(), 3, "only v, id and name are published");
        assert_eq!(properties.get_property_val_str("v"), Some("1"));
        assert_eq!(properties.get_property_val_str("id"), Some("a1b2c3"));
        assert_eq!(
            properties.get_property_val_str("name"),
            Some("Friday Night")
        );
        assert!(properties.get_property_val_str("token").is_none());
        assert!(properties.get_property_val_str("url").is_none());
    }

    #[test]
    fn instance_name_is_sanitized_and_bounded_to_63_bytes() {
        let short_id = "0f1e2d";
        let long_name = format!("  A.\\.very\\long\tparty   name {}  ", "x".repeat(120));
        let instance = build_instance_name(&long_name, short_id);
        assert!(instance.ends_with(&format!(" ({short_id})")));
        let name_part = instance
            .strip_suffix(&format!(" ({short_id})"))
            .expect("suffix");

        // Escaped wire length: dots and backslashes count twice.
        let wire_len: usize = name_part
            .chars()
            .map(|ch| {
                if ch == '.' || ch == '\\' {
                    2
                } else {
                    ch.len_utf8()
                }
            })
            .sum();
        assert!(
            wire_len + short_id.len() + 3 <= 63,
            "wire label fits in 63 bytes"
        );
        assert!(!instance.contains('\t'));
        assert!(!instance.contains("  "));

        // Dots are preserved (mdns-sd escapes them when building the fullname).
        let info = service_info(&long_name, short_id, IpAddr::V4(Ipv4Addr::LOCALHOST), 8080)
            .expect("service info");
        let first_label = info
            .get_fullname()
            .split("._partyplayer._tcp.local.")
            .next()
            .expect("label");
        assert!(first_label.contains("\\."));
    }

    #[test]
    fn txt_name_is_truncated_and_empty_names_fall_back_to_party() {
        let long_name = "é".repeat(200);
        let properties = txt_properties(&long_name, "abcdef");
        assert_eq!(properties[0], ("v", "1".to_owned()));
        assert_eq!(properties[1], ("id", "abcdef".to_owned()));
        assert!(properties[2].1.len() <= MAX_TXT_NAME_BYTES);
        assert!(properties[2].1.chars().all(|ch| ch == 'é'));

        let empty = txt_properties("   \n\t ", "abcdef");
        assert_eq!(empty[2].1, "Party");

        let info = service_info(&long_name, "abcdef", IpAddr::V4(Ipv4Addr::LOCALHOST), 80)
            .expect("service info");
        let txt_name = info
            .get_properties()
            .get_property_val_str("name")
            .expect("name property");
        assert!(txt_name.len() <= MAX_TXT_NAME_BYTES);

        let empty_instance = build_instance_name("   ", "abcdef");
        assert_eq!(empty_instance, "Party (abcdef)");
    }
}
