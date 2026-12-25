//! Local address detection and URL construction helpers.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// Detects a non-loopback local IPv4 address by asking the OS which source address it would use
/// to reach a public IPv4 destination.
///
/// Connecting a UDP socket does not send any packet; it only selects a route. `None` is returned
/// when no route exists or the selected address is loopback/unspecified.
pub(crate) fn detect_lan_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(8, 8, 8, 8), 80)).ok()?;
    match socket.local_addr().ok()? {
        SocketAddr::V4(addr) if !addr.ip().is_loopback() && !addr.ip().is_unspecified() => {
            Some(*addr.ip())
        }
        _ => None,
    }
}

/// Loopback host to use for an unspecified bind address.
pub(crate) fn loopback_host(bind_addr: IpAddr) -> &'static str {
    match bind_addr {
        IpAddr::V4(_) => "127.0.0.1",
        IpAddr::V6(_) => "::1",
    }
}

/// Formats `host` and `port` as an HTTP origin, bracketing IPv6 literals.
pub(crate) fn origin(host: &str, port: u16) -> String {
    let host = host.trim();
    if host.contains(':') && !host.starts_with('[') {
        format!("http://[{host}]:{port}")
    } else {
        format!("http://{host}:{port}")
    }
}

/// Resolves the host used for `base_url` and `invite_url`.
///
/// Precedence: explicit `advertised_host`, loopback bind address, specific non-loopback bind
/// address, detected LAN IPv4, loopback fallback.
pub(crate) fn resolve_base_host(
    bind_addr: IpAddr,
    advertised_host: Option<&str>,
    detected_lan: Option<Ipv4Addr>,
) -> String {
    if let Some(host) = advertised_host
        .map(str::trim)
        .filter(|host| !host.is_empty())
    {
        return host.to_owned();
    }
    if bind_addr.is_loopback() {
        return bind_addr.to_string();
    }
    if !bind_addr.is_unspecified() {
        return bind_addr.to_string();
    }
    match detected_lan {
        Some(ip) => ip.to_string(),
        None => loopback_host(bind_addr).to_owned(),
    }
}

/// Resolves the host used for `local_url` (the URL used by the Master on the same machine).
pub(crate) fn resolve_local_host(bind_addr: IpAddr) -> String {
    if bind_addr.is_unspecified() {
        loopback_host(bind_addr).to_owned()
    } else {
        bind_addr.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_host_resolution_prefers_override_then_bind_then_lan() {
        let any: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
        let lan = Some(Ipv4Addr::new(192, 168, 1, 42));

        assert_eq!(
            resolve_base_host(any, Some(" party.example "), lan),
            "party.example"
        );
        assert_eq!(resolve_base_host(any, Some("127.0.0.1"), lan), "127.0.0.1");
        assert_eq!(resolve_base_host(any, Some("   "), lan), "192.168.1.42");
        assert_eq!(resolve_base_host(any, None, lan), "192.168.1.42");
        assert_eq!(resolve_base_host(any, None, None), "127.0.0.1");

        let loopback: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
        assert_eq!(resolve_base_host(loopback, None, lan), "127.0.0.1");

        let specific: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7));
        assert_eq!(resolve_base_host(specific, None, lan), "10.0.0.7");

        let v6_any: IpAddr = IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED);
        assert_eq!(resolve_base_host(v6_any, None, None), "::1");
        assert_eq!(resolve_base_host(v6_any, None, lan), "192.168.1.42");
    }

    #[test]
    fn origins_bracket_ipv6_and_use_loopback_for_unspecified_binds() {
        assert_eq!(origin("192.168.1.42", 8080), "http://192.168.1.42:8080");
        assert_eq!(origin("::1", 8080), "http://[::1]:8080");
        assert_eq!(origin("[fe80::1]", 8080), "http://[fe80::1]:8080");
        assert_eq!(
            resolve_local_host(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
            "127.0.0.1"
        );
        assert_eq!(
            resolve_local_host(IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED)),
            "::1"
        );
        assert_eq!(
            resolve_local_host(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7))),
            "10.0.0.7"
        );
    }
}
