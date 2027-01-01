//! Provider allowlist and SSRF policy for relay URLs and DNS results.
//!
//! Relay URLs are always HTTPS on port 443, must not contain userinfo or
//! fragments, and must target an allowlisted provider media domain (never an
//! IP literal or localhost). DNS resolution is validated separately so that
//! every pinned address is public; mixed public/private answers are rejected
//! to close DNS-rebinding and split-horizon SSRF paths.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::model::ProviderKind;

/// Maximum accepted relay URL length in bytes.
pub const MAX_RELAY_URL_LEN: usize = 4096;

/// Allowlisted YouTube media host suffixes (exact host or subdomain).
pub const YOUTUBE_MEDIA_DOMAINS: &[&str] = &["googlevideo.com", "youtube.com"];

/// Allowlisted SoundCloud media host suffixes (exact host or subdomain).
pub const SOUNDCLOUD_MEDIA_DOMAINS: &[&str] = &["sndcdn.com", "soundcloud.com"];

/// Canonicalized relay URL that passed the provider allowlist and SSRF checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRelayUrl {
    /// Canonical lowercase host without a trailing dot.
    pub host: String,
    /// Always `443` for accepted relay URLs.
    pub port: u16,
    /// Path plus optional query string, always starting with `/`.
    pub path_and_query: String,
    /// Canonical HTTPS URL with lowercase host and no explicit port.
    pub normalized_url: String,
    /// Provider whose media allowlist matched the host.
    pub provider: ProviderKind,
}

/// Policy violations for relay URLs, redirects and DNS resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayPolicyError {
    UrlTooLong,
    EmptyUrl,
    InvalidUrl,
    UnsupportedScheme,
    UserInfoNotAllowed,
    FragmentsNotAllowed,
    InvalidPort,
    PortNotAllowed,
    HostRequired,
    HostIsIpLiteral,
    LocalhostNotAllowed,
    InvalidHost,
    HostNotAllowed,
    RedirectNotAllowed,
    ResolutionEmpty,
    NonPublicAddress,
}

impl fmt::Display for RelayPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::UrlTooLong => "relay URL exceeds the maximum length",
            Self::EmptyUrl => "relay URL is empty",
            Self::InvalidUrl => "relay URL is malformed",
            Self::UnsupportedScheme => "relay URL must use https",
            Self::UserInfoNotAllowed => "relay URL must not contain userinfo",
            Self::FragmentsNotAllowed => "relay URL must not contain a fragment",
            Self::InvalidPort => "relay URL port is invalid",
            Self::PortNotAllowed => "relay URL must use port 443",
            Self::HostRequired => "relay URL host is required",
            Self::HostIsIpLiteral => "relay host must not be an IP literal",
            Self::LocalhostNotAllowed => "relay host must not be localhost",
            Self::InvalidHost => "relay host is invalid or unsupported",
            Self::HostNotAllowed => "relay host is not on the provider allowlist",
            Self::RedirectNotAllowed => "relay redirect leaves the provider allowlist",
            Self::ResolutionEmpty => "host resolved to no addresses",
            Self::NonPublicAddress => "host resolved to a non-public address",
        };
        f.write_str(message)
    }
}

impl std::error::Error for RelayPolicyError {}

/// True when the host (after lowercase/trailing-dot normalization) is on the
/// exact-or-subdomain allowlist of either reviewed provider.
pub fn provider_allowed_host(host: &str) -> bool {
    provider_for_host(host).is_some()
}

/// Identify the provider whose allowlist matches the host.
pub fn provider_for_host(host: &str) -> Option<ProviderKind> {
    let normalized = normalize_host_syntax(host).ok()?;
    if domain_matches_any(&normalized, YOUTUBE_MEDIA_DOMAINS) {
        Some(ProviderKind::YouTube)
    } else if domain_matches_any(&normalized, SOUNDCLOUD_MEDIA_DOMAINS) {
        Some(ProviderKind::SoundCloud)
    } else {
        None
    }
}

/// Validate and normalize a relay URL.
///
/// Accepts only `https`, port 443 (explicit or omitted), no userinfo, no
/// fragments, ASCII hostnames that are not IP literals/localhost, and hosts on
/// the provider media allowlist. Query strings are allowed.
pub fn validate_relay_url(url_str: &str) -> Result<ParsedRelayUrl, RelayPolicyError> {
    if url_str.is_empty() {
        return Err(RelayPolicyError::EmptyUrl);
    }
    if url_str.len() > MAX_RELAY_URL_LEN {
        return Err(RelayPolicyError::UrlTooLong);
    }
    if !url_str.is_ascii() {
        return Err(RelayPolicyError::InvalidUrl);
    }
    if url_str
        .bytes()
        .any(|byte| byte <= 0x20 || byte == 0x7f || byte == b'\\')
    {
        return Err(RelayPolicyError::InvalidUrl);
    }
    if url_str.contains('#') {
        return Err(RelayPolicyError::FragmentsNotAllowed);
    }
    let Some((scheme, rest)) = url_str.split_once("://") else {
        return Err(RelayPolicyError::InvalidUrl);
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(RelayPolicyError::UnsupportedScheme);
    }
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let raw_path_and_query = &rest[authority_end..];
    if authority.is_empty() {
        return Err(RelayPolicyError::HostRequired);
    }
    let raw_host = parse_authority(authority)?;
    let host = normalize_host_syntax(raw_host)?;
    let provider = provider_for_host(&host).ok_or(RelayPolicyError::HostNotAllowed)?;
    let path_and_query = if raw_path_and_query.is_empty() {
        "/".to_string()
    } else if raw_path_and_query.starts_with('/') {
        raw_path_and_query.to_string()
    } else if raw_path_and_query.starts_with('?') {
        format!("/{raw_path_and_query}")
    } else {
        return Err(RelayPolicyError::InvalidUrl);
    };
    let normalized_url = format!("https://{host}{path_and_query}");
    Ok(ParsedRelayUrl {
        host,
        port: 443,
        path_and_query,
        normalized_url,
        provider,
    })
}

/// Validate a redirect target against the original request host.
///
/// The redirect must pass all relay URL checks and stay within the same
/// provider allowlist as the original host. The returned URL is normalized and
/// ready to be pinned/re-validated after DNS resolution.
pub fn validate_redirect(
    original_host: &str,
    redirect_url: &str,
) -> Result<ParsedRelayUrl, RelayPolicyError> {
    let normalized_original = normalize_host_syntax(original_host)?;
    let original_provider =
        provider_for_host(&normalized_original).ok_or(RelayPolicyError::HostNotAllowed)?;
    let parsed = validate_relay_url(redirect_url)?;
    if parsed.provider != original_provider {
        return Err(RelayPolicyError::RedirectNotAllowed);
    }
    Ok(parsed)
}

/// True when an IP address is globally routable/public for SSRF purposes.
pub fn is_public_ip(ip: IpAddr) -> bool {
    !is_non_public_ip(ip)
}

/// True when an IP address must not be contacted by the Master or a helper.
///
/// Blocks loopback, private, link-local (including cloud metadata),
/// CGNAT, unspecified, documentation/benchmarking/reserved ranges, multicast
/// and broadcast for IPv4, plus loopback, unspecified, ULA, link-local,
/// site-local, multicast, documentation, IPv4-compatible and IPv4-mapped
/// addresses for IPv6. All IPv4-mapped IPv6 addresses are treated as
/// non-public because they are not legitimate global unicast destinations.
pub fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(address) => is_non_public_ipv4(address),
        IpAddr::V6(address) => is_non_public_ipv6(address),
    }
}

/// Validate a resolved address list for an allowlisted host.
///
/// Rejects an empty resolution and rejects the whole set if any address is
/// non-public (mixed public/private answers are a rebinding signal). Returns
/// the pinned public addresses in input order with duplicates removed.
pub fn validate_resolved_host(
    host: &str,
    addrs: &[IpAddr],
) -> Result<Vec<IpAddr>, RelayPolicyError> {
    let normalized = normalize_host_syntax(host)?;
    if provider_for_host(&normalized).is_none() {
        return Err(RelayPolicyError::HostNotAllowed);
    }
    if addrs.is_empty() {
        return Err(RelayPolicyError::ResolutionEmpty);
    }
    if addrs.iter().any(|address| !is_public_ip(*address)) {
        return Err(RelayPolicyError::NonPublicAddress);
    }
    let mut pinned = Vec::with_capacity(addrs.len());
    for address in addrs {
        if !pinned.contains(address) {
            pinned.push(*address);
        }
    }
    Ok(pinned)
}

fn domain_matches_any(host: &str, domains: &[&str]) -> bool {
    domains
        .iter()
        .any(|domain| host_matches_domain(host, domain))
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn normalize_host_syntax(raw: &str) -> Result<String, RelayPolicyError> {
    if raw.is_empty() {
        return Err(RelayPolicyError::HostRequired);
    }
    if !raw.is_ascii() {
        return Err(RelayPolicyError::InvalidHost);
    }
    let lowered = raw.to_ascii_lowercase();
    let host = lowered.strip_suffix('.').unwrap_or(lowered.as_str());
    if host.is_empty() {
        return Err(RelayPolicyError::HostRequired);
    }
    if host.parse::<IpAddr>().is_ok() {
        return Err(RelayPolicyError::HostIsIpLiteral);
    }
    if host == "localhost" || host.ends_with(".localhost") {
        return Err(RelayPolicyError::LocalhostNotAllowed);
    }
    if host.len() > 253 {
        return Err(RelayPolicyError::InvalidHost);
    }
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(RelayPolicyError::InvalidHost);
        }
        let bytes = label.as_bytes();
        if bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-' {
            return Err(RelayPolicyError::InvalidHost);
        }
        if !bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        {
            return Err(RelayPolicyError::InvalidHost);
        }
    }
    Ok(host.to_string())
}

fn parse_authority(authority: &str) -> Result<&str, RelayPolicyError> {
    if authority.is_empty() {
        return Err(RelayPolicyError::HostRequired);
    }
    if authority.contains('@') {
        return Err(RelayPolicyError::UserInfoNotAllowed);
    }
    if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some((literal, remainder)) = after_bracket.split_once(']') else {
            return Err(RelayPolicyError::InvalidHost);
        };
        if literal.is_empty() {
            return Err(RelayPolicyError::HostRequired);
        }
        if !remainder.is_empty() {
            let Some(port) = remainder.strip_prefix(':') else {
                return Err(RelayPolicyError::InvalidPort);
            };
            validate_port(port)?;
        }
        if literal.parse::<Ipv6Addr>().is_ok() {
            return Err(RelayPolicyError::HostIsIpLiteral);
        }
        return Err(RelayPolicyError::InvalidHost);
    }
    if authority.matches(':').count() > 1 {
        return Err(RelayPolicyError::HostIsIpLiteral);
    }
    if let Some((host, port)) = authority.split_once(':') {
        validate_port(port)?;
        Ok(host)
    } else {
        Ok(authority)
    }
}

fn validate_port(port: &str) -> Result<(), RelayPolicyError> {
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(RelayPolicyError::InvalidPort);
    }
    let value = port
        .parse::<u16>()
        .map_err(|_| RelayPolicyError::InvalidPort)?;
    if value == 443 {
        Ok(())
    } else {
        Err(RelayPolicyError::PortNotAllowed)
    }
}

fn is_non_public_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let first = octets[0];
    let second = octets[1];
    if first == 0 || first == 10 || first == 127 {
        return true;
    }
    if first == 100 && (64..=127).contains(&second) {
        return true;
    }
    if first == 169 && second == 254 {
        return true;
    }
    if first == 172 && (16..=31).contains(&second) {
        return true;
    }
    if first == 192 && second == 168 {
        return true;
    }
    if first == 192 && second == 0 && octets[2] == 0 {
        return true;
    }
    if first == 192 && second == 0 && octets[2] == 2 {
        return true;
    }
    if first == 198 && (second == 18 || second == 19) {
        return true;
    }
    if first == 198 && second == 51 && octets[2] == 100 {
        return true;
    }
    if first == 203 && second == 0 && octets[2] == 113 {
        return true;
    }
    if first == 192 && second == 88 && octets[2] == 99 {
        return true;
    }
    first >= 224
}

fn is_non_public_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() {
        return true;
    }
    if ip.to_ipv4_mapped().is_some() {
        return true;
    }
    let segments = ip.segments();
    if segments[0] == 0
        && segments[1] == 0
        && segments[2] == 0
        && segments[3] == 0
        && segments[4] == 0
        && segments[5] == 0
    {
        return true;
    }
    if (segments[0] & 0xfe00) == 0xfc00 {
        return true;
    }
    if (segments[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    if (segments[0] & 0xffc0) == 0xfec0 {
        return true;
    }
    if (segments[0] & 0xff00) == 0xff00 {
        return true;
    }
    segments[0] == 0x2001 && segments[1] == 0x0db8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(value: &str) -> IpAddr {
        value.parse::<IpAddr>().expect("valid test IP")
    }

    fn addrs(values: &[&str]) -> Vec<IpAddr> {
        values.iter().map(|value| addr(value)).collect()
    }

    #[test]
    fn allowlist_matches_exact_domains_and_subdomains_without_suffix_confusion() {
        for host in [
            "googlevideo.com",
            "rr1---sn-abc.googlevideo.com",
            "youtube.com",
            "www.youtube.com",
            "m.youtube.com",
            "sndcdn.com",
            "cf-hls-media.sndcdn.com",
            "soundcloud.com",
            "m.soundcloud.com",
            "WWW.YOUTUBE.COM.",
            "rr1.googlevideo.com",
        ] {
            assert!(provider_allowed_host(host), "expected allowed: {host}");
        }
        assert_eq!(
            provider_for_host("rr1.googlevideo.com"),
            Some(ProviderKind::YouTube)
        );
        assert_eq!(
            provider_for_host("www.youtube.com"),
            Some(ProviderKind::YouTube)
        );
        assert_eq!(
            provider_for_host("cf-hls-media.sndcdn.com"),
            Some(ProviderKind::SoundCloud)
        );
        assert_eq!(
            provider_for_host("soundcloud.com"),
            Some(ProviderKind::SoundCloud)
        );

        for host in [
            "",
            "evilyoutube.com",
            "notyoutube.com",
            "youtube.com.evil.com",
            "googlevideo.com.evil.com",
            "soundcloud.com.evil.com",
            "sndcdn.com.evil",
            "youtube.co",
            "localhost",
            "www.localhost",
            "127.0.0.1",
            "::1",
            "www..youtube.com",
            "www.you_tube.com",
            "-www.youtube.com",
        ] {
            assert!(!provider_allowed_host(host), "expected rejected: {host}");
        }
    }

    #[test]
    fn valid_urls_are_normalized() {
        let parsed = validate_relay_url(
            "https://RR1---SN-ABC.GOOGLEVIDEO.COM.:443/videoplayback?expire=1&id=abc",
        )
        .expect("valid relay URL");
        assert_eq!(parsed.host, "rr1---sn-abc.googlevideo.com");
        assert_eq!(parsed.port, 443);
        assert_eq!(parsed.path_and_query, "/videoplayback?expire=1&id=abc");
        assert_eq!(parsed.provider, ProviderKind::YouTube);
        assert_eq!(
            parsed.normalized_url,
            "https://rr1---sn-abc.googlevideo.com/videoplayback?expire=1&id=abc"
        );

        let parsed = validate_relay_url("https://www.youtube.com/watch?v=123").expect("valid URL");
        assert_eq!(parsed.host, "www.youtube.com");
        assert_eq!(parsed.path_and_query, "/watch?v=123");
        assert_eq!(parsed.provider, ProviderKind::YouTube);

        let parsed =
            validate_relay_url("https://cf-hls-media.sndcdn.com/media/1.mp3").expect("valid URL");
        assert_eq!(parsed.provider, ProviderKind::SoundCloud);

        let parsed = validate_relay_url("https://www.youtube.com").expect("bare host allowed");
        assert_eq!(parsed.path_and_query, "/");
        assert_eq!(parsed.normalized_url, "https://www.youtube.com/");

        let parsed =
            validate_relay_url("https://www.youtube.com?x=1").expect("query-only URL allowed");
        assert_eq!(parsed.path_and_query, "/?x=1");
    }

    #[test]
    fn rejects_bad_schemes_shapes_and_lengths() {
        assert!(matches!(
            validate_relay_url(""),
            Err(RelayPolicyError::EmptyUrl)
        ));
        for url in [
            "http://www.youtube.com/watch",
            "ftp://www.youtube.com/watch",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(
                matches!(
                    validate_relay_url(url),
                    Err(RelayPolicyError::UnsupportedScheme) | Err(RelayPolicyError::InvalidUrl)
                ),
                "expected scheme rejection for {url}"
            );
        }
        for url in [
            "www.youtube.com/watch",
            "https:///watch",
            "https://",
            "https://www.youtube.com/a b",
            "https://www.youtube.com/a\\b",
            "https://www.youtube.com/ü",
            "https://www.youtube.com../watch",
            "https://www.youtube.com:abc/watch",
            "https://www.youtube.com:/watch",
        ] {
            assert!(
                validate_relay_url(url).is_err(),
                "expected rejection for {url}"
            );
        }

        let prefix = "https://www.youtube.com/";
        let max_url = format!("{prefix}{}", "a".repeat(MAX_RELAY_URL_LEN - prefix.len()));
        assert_eq!(max_url.len(), MAX_RELAY_URL_LEN);
        assert!(validate_relay_url(&max_url).is_ok());
        let too_long = format!("{max_url}a");
        assert!(matches!(
            validate_relay_url(&too_long),
            Err(RelayPolicyError::UrlTooLong)
        ));
    }

    #[test]
    fn rejects_userinfo_ports_fragments_ip_literals_and_localhost() {
        for url in [
            "https://user:pass@rr1.googlevideo.com/audio",
            "https://user@www.youtube.com/audio",
        ] {
            assert!(matches!(
                validate_relay_url(url),
                Err(RelayPolicyError::UserInfoNotAllowed)
            ));
        }
        for url in [
            "https://rr1.googlevideo.com:8443/audio",
            "https://rr1.googlevideo.com:80/audio",
            "https://rr1.googlevideo.com:0/audio",
            "https://[::1]:8443/audio",
        ] {
            assert!(
                matches!(
                    validate_relay_url(url),
                    Err(RelayPolicyError::PortNotAllowed) | Err(RelayPolicyError::HostIsIpLiteral)
                ),
                "expected rejection for {url}"
            );
        }
        assert!(matches!(
            validate_relay_url("https://rr1.googlevideo.com:8443/audio"),
            Err(RelayPolicyError::PortNotAllowed)
        ));
        assert!(matches!(
            validate_relay_url("https://www.youtube.com/audio#fragment"),
            Err(RelayPolicyError::FragmentsNotAllowed)
        ));
        for url in [
            "https://127.0.0.1/audio",
            "https://169.254.169.254/latest/meta-data",
            "https://[::1]/audio",
            "https://[2001:db8::1]:443/audio",
            "https://2001:db8::1/audio",
        ] {
            assert!(
                matches!(
                    validate_relay_url(url),
                    Err(RelayPolicyError::HostIsIpLiteral)
                ),
                "expected IP literal rejection for {url}"
            );
        }
        for url in ["https://localhost/audio", "https://foo.localhost/audio"] {
            assert!(matches!(
                validate_relay_url(url),
                Err(RelayPolicyError::LocalhostNotAllowed)
            ));
        }
        for url in [
            "https://evil.com/audio",
            "https://evilyoutube.com/audio",
            "https://youtube.com.evil.com/audio",
            "https://googlevideo.com.evil.com/audio",
        ] {
            assert!(matches!(
                validate_relay_url(url),
                Err(RelayPolicyError::HostNotAllowed)
            ));
        }
        assert!(matches!(
            validate_relay_url("https://www.youtube.com../audio"),
            Err(RelayPolicyError::InvalidHost)
        ));
        assert!(matches!(
            validate_relay_url("https://bücher.youtube.com/audio"),
            Err(RelayPolicyError::InvalidUrl)
        ));
    }

    #[test]
    fn public_ip_classification_blocks_private_and_special_ranges() {
        let blocked = [
            "0.0.0.0",
            "0.1.2.3",
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.255",
            "224.0.0.1",
            "239.255.255.255",
            "240.0.0.1",
            "255.255.255.255",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "198.18.0.1",
            "198.19.255.255",
            "192.0.0.1",
            "192.88.99.1",
            "::",
            "::1",
            "::2",
            "fc00::1",
            "fd12:3456:789a::1",
            "fe80::1",
            "febf::1",
            "fec0::1",
            "ff02::1",
            "2001:db8::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:8.8.8.8",
        ];
        for value in blocked {
            let address = addr(value);
            assert!(!is_public_ip(address), "expected non-public: {value}");
            assert!(is_non_public_ip(address), "expected non-public: {value}");
        }

        let public = [
            "8.8.8.8",
            "1.1.1.1",
            "93.184.216.34",
            "172.15.255.255",
            "172.32.0.1",
            "100.63.255.255",
            "100.128.0.1",
            "192.169.0.1",
            "198.20.0.1",
            "2606:4700:4700::1111",
            "2001:4860:4860::8888",
        ];
        for value in public {
            let address = addr(value);
            assert!(is_public_ip(address), "expected public: {value}");
            assert!(!is_non_public_ip(address), "expected public: {value}");
        }
    }

    #[test]
    fn resolved_hosts_require_all_public_addresses_and_pin_results() {
        let public = addrs(&["93.184.216.34", "2606:4700:4700::1111"]);
        assert_eq!(
            validate_resolved_host("rr1.googlevideo.com", &public).expect("public answers"),
            public
        );

        let duplicates = addrs(&["93.184.216.34", "93.184.216.34", "1.1.1.1"]);
        assert_eq!(
            validate_resolved_host("www.youtube.com", &duplicates).expect("deduped"),
            addrs(&["93.184.216.34", "1.1.1.1"])
        );

        assert!(matches!(
            validate_resolved_host("rr1.googlevideo.com", &[]),
            Err(RelayPolicyError::ResolutionEmpty)
        ));
        for mixed in [
            addrs(&["93.184.216.34", "10.0.0.5"]),
            addrs(&["93.184.216.34", "169.254.169.254"]),
            addrs(&["93.184.216.34", "100.64.0.1"]),
            addrs(&["93.184.216.34", "fc00::1"]),
            addrs(&["93.184.216.34", "fe80::1"]),
            addrs(&["93.184.216.34", "::ffff:127.0.0.1"]),
            addrs(&["192.0.2.10"]),
            addrs(&["2001:db8::1"]),
            addrs(&["224.0.0.1"]),
        ] {
            assert!(matches!(
                validate_resolved_host("rr1.googlevideo.com", &mixed),
                Err(RelayPolicyError::NonPublicAddress)
            ));
        }
        assert!(matches!(
            validate_resolved_host("evil.com", &public),
            Err(RelayPolicyError::HostNotAllowed)
        ));
        assert!(matches!(
            validate_resolved_host("127.0.0.1", &public),
            Err(RelayPolicyError::HostIsIpLiteral)
        ));
        assert!(matches!(
            validate_resolved_host("localhost", &public),
            Err(RelayPolicyError::LocalhostNotAllowed)
        ));
    }

    #[test]
    fn redirects_must_stay_https_on_provider_allowlist() {
        let same_host = validate_redirect(
            "rr1.googlevideo.com",
            "https://rr1.googlevideo.com/audio?range=1",
        )
        .expect("same host redirect");
        assert_eq!(same_host.host, "rr1.googlevideo.com");

        let same_provider = validate_redirect(
            "www.youtube.com",
            "https://redirector.googlevideo.com/videoplayback?id=1",
        )
        .expect("same provider redirect");
        assert_eq!(same_provider.provider, ProviderKind::YouTube);

        assert!(matches!(
            validate_redirect("www.youtube.com", "https://cdn.soundcloud.com/audio"),
            Err(RelayPolicyError::RedirectNotAllowed)
        ));
        assert!(matches!(
            validate_redirect("www.youtube.com", "https://evil.com/audio"),
            Err(RelayPolicyError::HostNotAllowed)
        ));
        assert!(matches!(
            validate_redirect("www.youtube.com", "http://rr1.googlevideo.com/audio"),
            Err(RelayPolicyError::UnsupportedScheme)
        ));
        assert!(matches!(
            validate_redirect("www.youtube.com", "https://rr1.googlevideo.com:8443/audio"),
            Err(RelayPolicyError::PortNotAllowed)
        ));
        assert!(matches!(
            validate_redirect("www.youtube.com", "https://user@rr1.googlevideo.com/audio"),
            Err(RelayPolicyError::UserInfoNotAllowed)
        ));
        assert!(matches!(
            validate_redirect("evil.com", "https://rr1.googlevideo.com/audio"),
            Err(RelayPolicyError::HostNotAllowed)
        ));
        assert!(matches!(
            validate_redirect("www.youtube.com", "https://rr1.googlevideo.com/audio#frag"),
            Err(RelayPolicyError::FragmentsNotAllowed)
        ));
    }
}
