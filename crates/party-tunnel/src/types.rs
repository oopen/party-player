//! Lease, status and validation helpers shared by providers and the manager.

use serde::Serialize;

use crate::TunnelError;

/// Longest DNS label (RFC 1035).
const MAX_LABEL_LEN: usize = 63;

/// A started tunnel route. The route URL is public and should be returned only to the
/// Host UI/QR code, never written to logs alongside invite tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TunnelLease {
    /// Validated `https://` public URL of the route.
    pub public_url: String,
    /// OpenTunnel route name (`@` or a DNS label).
    pub route_name: String,
    /// Local loopback port that receives forwarded traffic.
    pub local_port: u16,
    /// Provider name that owns the lease (for example `"opentunnel"`).
    pub provider: &'static str,
}

impl TunnelLease {
    /// Builds a lease after validating the public URL.
    pub fn new(
        provider: &'static str,
        public_url: impl Into<String>,
        route_name: impl Into<String>,
        local_port: u16,
    ) -> Result<Self, TunnelError> {
        let public_url = validate_public_url(&public_url.into())?;
        Ok(Self {
            public_url,
            route_name: route_name.into(),
            local_port,
            provider,
        })
    }
}

/// Serializable snapshot of tunnel state for the Host UI and Party Doctor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TunnelStatus {
    /// Whether a tunnel lease is currently active.
    pub active: bool,
    /// Public route URL while active. Never contains the invite token.
    pub public_url: Option<String>,
    /// Provider name, even while inactive or failed.
    pub provider: &'static str,
    /// Bounded, redacted detail of the last failure, if any.
    pub error: Option<String>,
}

/// Validates that a provider-supplied URL is an `https://` URL with a host and no
/// whitespace, control characters or embedded credentials. Returns the trimmed URL.
pub fn validate_public_url(raw: &str) -> Result<String, TunnelError> {
    let url = raw.trim();
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(TunnelError::InvalidUrl {
            reason: "URL must start with https://".to_owned(),
        });
    };
    if rest.is_empty() {
        return Err(TunnelError::InvalidUrl {
            reason: "URL is missing a host".to_owned(),
        });
    }
    if url
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(TunnelError::InvalidUrl {
            reason: "URL must not contain whitespace or control characters".to_owned(),
        });
    }
    if url.contains('\\') {
        return Err(TunnelError::InvalidUrl {
            reason: "URL must not contain backslashes".to_owned(),
        });
    }
    if url.contains('?') || url.contains('#') {
        return Err(TunnelError::InvalidUrl {
            reason: "URL must not contain a query or fragment".to_owned(),
        });
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err(TunnelError::InvalidUrl {
            reason: "URL is missing a host".to_owned(),
        });
    }
    if authority.contains('@') {
        return Err(TunnelError::InvalidUrl {
            reason: "URL must not contain credentials".to_owned(),
        });
    }
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((host, _)) = bracketed.split_once(']') else {
            return Err(TunnelError::InvalidUrl {
                reason: "URL has an invalid IPv6 host".to_owned(),
            });
        };
        host
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    if host.is_empty() || host == "." {
        return Err(TunnelError::InvalidUrl {
            reason: "URL is missing a host".to_owned(),
        });
    }
    Ok(url.to_owned())
}

/// Returns whether `value` is a lowercase DNS label accepted by OpenTunnel.
fn is_valid_label(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_LABEL_LEN {
        return false;
    }
    let Some(first) = bytes.first() else {
        return false;
    };
    let Some(last) = bytes.last() else {
        return false;
    };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && (last.is_ascii_lowercase() || last.is_ascii_digit())
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// OpenTunnel profile names follow the same lowercase DNS-label rules.
pub fn is_valid_profile(profile: &str) -> bool {
    is_valid_label(profile)
}

/// OpenTunnel route names are `@` (the tunnel hostname) or one lowercase DNS label.
pub fn is_valid_route_name(name: &str) -> bool {
    name == "@" || is_valid_label(name)
}

/// Generates an unguessable 16-character lowercase hex route name, matching the
/// official CLI's default.
pub fn generate_route_name() -> String {
    format!("{:016x}", rand::random::<u64>())
}

pub(crate) fn validate_route_name(name: &str) -> Result<(), TunnelError> {
    if is_valid_route_name(name) {
        Ok(())
    } else {
        Err(TunnelError::invalid_input(
            "route name must be `@` or one lowercase DNS label",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_https_urls() {
        assert_eq!(
            validate_public_url("  https://abc.123.opentunnel.xyz  ")
                .ok()
                .as_deref(),
            Some("https://abc.123.opentunnel.xyz")
        );
        assert_eq!(
            validate_public_url("https://party.example/path")
                .ok()
                .as_deref(),
            Some("https://party.example/path")
        );
        assert!(validate_public_url("https://[::1]:8443").is_ok());
    }

    #[test]
    fn rejects_insecure_and_malformed_urls_without_echoing_them() {
        for bad in [
            "http://abc.opentunnel.xyz",
            "https://",
            "https:///path",
            "https://user:pass@example.com",
            "https://example.com/#invite=SECRET",
            "https://example.com/with space",
            "https://example.com\\evil",
            "ftp://example.com",
            "not a url",
        ] {
            let error = match validate_public_url(bad) {
                Ok(url) => panic!("expected rejection for {bad:?}, got {url:?}"),
                Err(error) => error,
            };
            assert!(matches!(error, TunnelError::InvalidUrl { .. }));
            assert!(!error.to_string().contains("SECRET"));
        }
    }

    #[test]
    fn validates_route_names_and_profiles() {
        assert!(is_valid_route_name("@"));
        assert!(is_valid_route_name("party"));
        assert!(is_valid_route_name("a1-b2"));
        assert!(!is_valid_route_name(""));
        assert!(!is_valid_route_name("Party"));
        assert!(!is_valid_route_name("-party"));
        assert!(!is_valid_route_name("party-"));
        assert!(!is_valid_route_name("a.b"));
        assert!(!is_valid_route_name(&"a".repeat(64)));

        assert!(is_valid_profile("default"));
        assert!(is_valid_profile("party-player-2"));
        assert!(!is_valid_profile("Party"));
        assert!(!is_valid_profile(""));
        assert!(!is_valid_profile("../escape"));
    }

    #[test]
    fn generated_route_names_are_16_hex_characters() {
        let first = generate_route_name();
        let second = generate_route_name();
        assert_eq!(first.len(), 16);
        assert!(is_valid_route_name(&first));
        assert!(
            first
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
        assert!(is_valid_route_name(&second));
    }

    #[test]
    fn status_serializes_for_the_ui() {
        let status = TunnelStatus {
            active: true,
            public_url: Some("https://abc.opentunnel.xyz".to_owned()),
            provider: "opentunnel",
            error: None,
        };
        let value = match serde_json::to_value(&status) {
            Ok(value) => value,
            Err(error) => panic!("serialization failed: {error}"),
        };
        assert_eq!(value["active"], true);
        assert_eq!(value["public_url"], "https://abc.opentunnel.xyz");
        assert_eq!(value["provider"], "opentunnel");
        assert!(value["error"].is_null());
    }
}
