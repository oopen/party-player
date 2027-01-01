//! Privacy-preserving egress hashing for relay lanes.
//!
//! Raw IP addresses never leave the client/helper/Master memory. Only a salted
//! SHA-1 digest of the canonicalized address (and family) is transmitted or
//! compared. SHA-1 is implemented locally so the exact same algorithm and input
//! formatting can be shared with the guest page's pure-JS implementation.

use std::fmt;
use std::net::{IpAddr, Ipv6Addr};

use serde::{Deserialize, Serialize};

/// Minimum sustained download throughput (kbit/s) for a lane to be eligible.
pub const DEFAULT_MIN_THROUGHPUT_KBPS: f64 = 500.0;

/// IP family of a relay lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayFamily {
    Ipv4,
    Ipv6,
}

impl RelayFamily {
    /// Stable wire/text representation used in hash inputs.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
        }
    }
}

impl fmt::Display for RelayFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Canonicalize a raw IP string for the expected family.
///
/// IPv4 is rendered as dotted decimal. IPv6 uses the standard library's
/// RFC 5952 lowercase compressed representation. IPv4-mapped IPv6 addresses
/// are canonicalized as IPv6 here; the SSRF policy layer blocks them
/// separately. Returns `None` for invalid input or a family mismatch.
pub fn canonicalize_ip(raw: &str, expected: RelayFamily) -> Option<String> {
    let parsed: IpAddr = raw.trim().parse().ok()?;
    match (parsed, expected) {
        (IpAddr::V4(address), RelayFamily::Ipv4) => Some(address.to_string()),
        (IpAddr::V6(address), RelayFamily::Ipv6) => Some(address.to_string()),
        _ => None,
    }
}

/// Salted SHA-1 of `"{salt_hex}:{family}:{canonical_ip}"` as lowercase hex.
///
/// The caller must pass an already-canonicalized IP string; use
/// [`host_egress_hash`] to canonicalize raw input first.
pub fn salted_egress_hash(salt_hex: &str, family: RelayFamily, canonical_ip: &str) -> String {
    let input = format!("{salt_hex}:{}:{canonical_ip}", family.as_str());
    hex::encode(sha1(input.as_bytes()))
}

/// Canonicalize a raw IP for the family and return its salted egress hash.
pub fn host_egress_hash(salt_hex: &str, family: RelayFamily, raw_ip: &str) -> Option<String> {
    let canonical = canonicalize_ip(raw_ip, family)?;
    Some(salted_egress_hash(salt_hex, family, &canonical))
}

/// Salted SHA-1 of the IPv6 `/64` prefix hash.
///
/// The lower 64 bits are zeroed and the prefix is rendered using the standard
/// library's canonical compressed form followed by `/64`, e.g.
/// `2001:db8::1` becomes `2001:db8::/64` and the hashed input is
/// `"{salt_hex}:ipv6:2001:db8::/64"`. Returns `None` for IPv4 or invalid input.
pub fn salted_ipv6_prefix_hash(salt_hex: &str, canonical_ip: &str) -> Option<String> {
    let parsed: IpAddr = canonical_ip.trim().parse().ok()?;
    let IpAddr::V6(address) = parsed else {
        return None;
    };
    let mut octets = address.octets();
    for byte in &mut octets[8..] {
        *byte = 0;
    }
    let prefix = Ipv6Addr::from(octets);
    let input = format!("{salt_hex}:ipv6:{prefix}/64");
    Some(hex::encode(sha1(input.as_bytes())))
}

/// Generate a 16-byte random party salt as 32 lowercase hex characters.
pub fn generate_party_salt_hex() -> Result<String, String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("failed to generate party salt: {error}"))?;
    Ok(hex::encode(bytes))
}

/// Pure Rust SHA-1 over a byte slice.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xefcd_ab89;
    let mut h2: u32 = 0x98ba_dcfe;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xc3d2_e1f0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let padded_len = (data.len() + 9).div_ceil(64) * 64;
    let mut message = Vec::with_capacity(padded_len);
    message.extend_from_slice(data);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in message.as_chunks::<64>().0 {
        let mut words = [0_u32; 80];
        for (index, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            words[index] = u32::from_be_bytes(*word);
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }

        let mut a = h0;
        let mut b = h1;
        let mut c = h2;
        let mut d = h3;
        let mut e = h4;

        for (index, &word) in words.iter().enumerate() {
            let (function, constant) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999_u32),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1_u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc_u32),
                _ => (b ^ c ^ d, 0xca62_c1d6_u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(function)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut digest = [0_u8; 20];
    digest[0..4].copy_from_slice(&h0.to_be_bytes());
    digest[4..8].copy_from_slice(&h1.to_be_bytes());
    digest[8..12].copy_from_slice(&h2.to_be_bytes());
    digest[12..16].copy_from_slice(&h3.to_be_bytes());
    digest[16..20].copy_from_slice(&h4.to_be_bytes());
    digest
}

#[cfg(test)]
mod tests {
    use super::*;

    const SALT: &str = "00112233445566778899aabbccddeeff";

    #[test]
    fn sha1_known_vectors() {
        assert_eq!(
            hex::encode(sha1(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            hex::encode(sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex::encode(sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn shared_hash_vectors() {
        assert_eq!(
            salted_egress_hash(SALT, RelayFamily::Ipv4, "192.0.2.10"),
            "f50d90f0d9891f93d87cf7c55fa4a2607b2e5f10"
        );
        assert_eq!(
            salted_egress_hash(SALT, RelayFamily::Ipv6, "2001:db8::1"),
            "2aa5135bf5dcf4b66097bf9ec3939a21f3fa513a"
        );
        assert_eq!(
            salted_ipv6_prefix_hash(SALT, "2001:db8::1").as_deref(),
            Some("2ef06ae6288139f3900261bf7ee3a9b49a41654a")
        );
    }

    #[test]
    fn canonicalization_compresses_and_lowercases_ipv6() {
        assert_eq!(
            canonicalize_ip("2001:0DB8:0000:0000:0000:0000:0000:0001", RelayFamily::Ipv6)
                .as_deref(),
            Some("2001:db8::1")
        );
        assert_eq!(
            canonicalize_ip(" 2001:db8:0:0:1:2:3:4 ", RelayFamily::Ipv6).as_deref(),
            Some("2001:db8::1:2:3:4")
        );
        assert_eq!(
            canonicalize_ip(" 192.0.2.10\n", RelayFamily::Ipv4).as_deref(),
            Some("192.0.2.10")
        );
    }

    #[test]
    fn canonicalization_rejects_invalid_and_mismatched_families() {
        assert_eq!(canonicalize_ip("not-an-ip", RelayFamily::Ipv4), None);
        assert_eq!(canonicalize_ip("192.0.2.10", RelayFamily::Ipv6), None);
        assert_eq!(canonicalize_ip("2001:db8::1", RelayFamily::Ipv4), None);
        assert_eq!(canonicalize_ip("192.0.2.10:80", RelayFamily::Ipv4), None);
        assert_eq!(canonicalize_ip("", RelayFamily::Ipv6), None);
    }

    #[test]
    fn ipv4_mapped_ipv6_is_treated_as_canonical_ipv6() {
        let canonical = canonicalize_ip("::FFFF:192.0.2.10", RelayFamily::Ipv6)
            .expect("mapped address is valid IPv6");
        assert!(!canonical.bytes().any(|byte| byte.is_ascii_uppercase()));
        assert_eq!(
            canonical.parse::<IpAddr>().expect("roundtrip parse"),
            "::ffff:192.0.2.10"
                .parse::<IpAddr>()
                .expect("expected address")
        );
        assert_eq!(
            canonicalize_ip("::ffff:192.0.2.10", RelayFamily::Ipv4),
            None
        );
    }

    #[test]
    fn host_hash_canonicalizes_before_hashing() {
        let expanded = host_egress_hash(
            SALT,
            RelayFamily::Ipv6,
            "2001:0DB8:0000:0000:0000:0000:0000:0001",
        );
        let compressed = host_egress_hash(SALT, RelayFamily::Ipv6, "2001:db8::1");
        assert_eq!(expanded, compressed);
        assert_eq!(
            compressed.as_deref(),
            Some("2aa5135bf5dcf4b66097bf9ec3939a21f3fa513a")
        );
        assert_eq!(
            host_egress_hash(SALT, RelayFamily::Ipv4, "192.0.2.10").as_deref(),
            Some("f50d90f0d9891f93d87cf7c55fa4a2607b2e5f10")
        );
        assert_eq!(
            host_egress_hash(SALT, RelayFamily::Ipv6, "192.0.2.10"),
            None
        );
        assert_eq!(host_egress_hash(SALT, RelayFamily::Ipv4, "invalid"), None);
    }

    #[test]
    fn salted_hash_changes_with_salt_and_family() {
        let other_salt = "ffeeddccbbaa99887766554433221100";
        assert_ne!(
            salted_egress_hash(SALT, RelayFamily::Ipv4, "192.0.2.10"),
            salted_egress_hash(other_salt, RelayFamily::Ipv4, "192.0.2.10")
        );
        assert_ne!(
            salted_egress_hash(SALT, RelayFamily::Ipv4, "192.0.2.10"),
            salted_egress_hash(SALT, RelayFamily::Ipv6, "192.0.2.10")
        );
    }

    #[test]
    fn ipv6_prefix_hash_masks_lower_64_bits() {
        assert_eq!(
            salted_ipv6_prefix_hash(SALT, "2001:db8::1"),
            salted_ipv6_prefix_hash(SALT, "2001:db8::2")
        );
        assert_eq!(
            salted_ipv6_prefix_hash(SALT, "2001:0db8:0000:0000:ffff:ffff:ffff:ffff"),
            salted_ipv6_prefix_hash(SALT, "2001:db8::1")
        );
        assert_ne!(
            salted_ipv6_prefix_hash(SALT, "2001:db8:1:2:3:4:5:6"),
            salted_ipv6_prefix_hash(SALT, "2001:db8:1:3:3:4:5:6")
        );
        assert_eq!(
            salted_ipv6_prefix_hash(SALT, "2001:db8:1:2:3:4:5:6"),
            Some(hex::encode(sha1(
                format!("{SALT}:ipv6:2001:db8:1:2::/64").as_bytes()
            )))
        );
        assert_eq!(salted_ipv6_prefix_hash(SALT, "192.0.2.10"), None);
        assert_eq!(salted_ipv6_prefix_hash(SALT, "not-an-ip"), None);
    }

    #[test]
    fn family_as_str_and_serde() {
        assert_eq!(RelayFamily::Ipv4.as_str(), "ipv4");
        assert_eq!(RelayFamily::Ipv6.as_str(), "ipv6");
        assert_eq!(RelayFamily::Ipv4.to_string(), "ipv4");
        assert_eq!(
            serde_json::to_string(&RelayFamily::Ipv6).expect("serialize"),
            "\"ipv6\""
        );
        assert_eq!(
            serde_json::from_str::<RelayFamily>("\"ipv4\"").expect("deserialize"),
            RelayFamily::Ipv4
        );
    }

    #[test]
    fn party_salt_is_32_lowercase_hex_chars() {
        let salt = generate_party_salt_hex().expect("salt generation");
        let other = generate_party_salt_hex().expect("salt generation");
        assert_eq!(salt.len(), 32);
        assert!(
            salt.bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
        assert_eq!(hex::decode(&salt).expect("valid hex").len(), 16);
        assert_eq!(other.len(), 32);
        assert_ne!(salt, other);
    }
}
