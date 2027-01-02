//! Guest relay configuration, status reporting and validation.
//!
//! The relay configuration shared with guests contains no secrets or network identity: only the
//! feature flag, party instance/salt, throughput threshold, exact detection hosts and optional
//! reviewed probe URLs. Lane reports contain hashed egress observations only and are validated
//! before they are handed to the Master-provided [`GuestRelayProvider`].

use std::fmt;
use std::sync::Arc;

use party_relay::{ConsentState, RelayFamily, SignedRelayJob};
use serde::{Deserialize, Serialize};

/// Exact detection host allowlist shared with the guest CSP and config.
pub(crate) const DEFAULT_DETECTION_HOSTS: [&str; 7] = [
    "api.ipify.org",
    "api64.ipify.org",
    "api6.ipify.org",
    "ipv4.icanhazip.com",
    "ipv6.icanhazip.com",
    "ipv4.seeip.org",
    "ipv6.seeip.org",
];

/// Default minimum sustained download throughput in kbit/s for a lane to be eligible.
const DEFAULT_MIN_THROUGHPUT_KBPS: f64 = 500.0;
/// Maximum accepted lanes per device report (IPv4 and IPv6).
const MAX_RELAY_LANES: usize = 2;
/// Length of a lowercase hexadecimal SHA-1 egress hash.
const EGRESS_HASH_LEN: usize = 40;
/// Upper bounds for report metrics.
const MAX_THROUGHPUT_KBPS: f64 = 1_000_000.0;
const MAX_RTT_MS: f64 = 60_000.0;

/// Non-secret relay configuration delivered to guests through the authenticated sync view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GuestRelayConfig {
    /// Whether the host enabled relay detection/consent for this party.
    pub enabled: bool,
    /// Stable non-secret party instance identifier.
    pub party_instance_id: String,
    /// Per-party ephemeral salt (lowercase hex) used for local egress hashing.
    pub salt_hex: String,
    /// Minimum sustained download throughput in kbit/s for lane eligibility.
    pub min_throughput_kbps: f64,
    /// Exact hostnames the guest may contact for public egress detection.
    pub detection_hosts: Vec<String>,
    /// Optional reviewed provider probe URLs; empty until approved.
    pub probe_urls: Vec<String>,
}

impl Default for GuestRelayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            party_instance_id: String::new(),
            salt_hex: String::new(),
            min_throughput_kbps: DEFAULT_MIN_THROUGHPUT_KBPS,
            detection_hosts: DEFAULT_DETECTION_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect(),
            probe_urls: Vec::new(),
        }
    }
}

/// One IPv4 or IPv6 family lane reported by a guest or screen (hashes only, never raw IPs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct GuestRelayLaneReport {
    /// Address family of this lane.
    pub family: RelayFamily,
    /// Lowercase hex salted SHA-1 egress hash (exactly 40 characters).
    pub egress_hash: String,
    /// Measured sustained download throughput in kbit/s.
    pub throughput_kbps: f64,
    /// Measured probe RTT in milliseconds.
    pub rtt_ms: f64,
    /// Whether the provider capability probe passed.
    pub probe_ok: bool,
    /// Existing per-device/per-family consent state.
    pub consent: ConsentState,
    /// Guest explicitly paused sharing.
    pub paused: bool,
    /// Hidden/background tab state.
    pub hidden: bool,
    /// Save-data/metered connection signal.
    pub metered: bool,
    /// Low-battery signal.
    pub low_battery: bool,
}

/// Request body for `POST /api/relay/status`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct GuestRelayStatusRequest {
    /// Reported lanes (at most one IPv4 and one IPv6 lane).
    pub lanes: Vec<GuestRelayLaneReport>,
}

/// Response body for `POST /api/relay/status` listing families eligible for a consent prompt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct GuestRelayStatusResponse {
    /// Families the Master wants the guest to prompt for explicit consent.
    pub prompt_families: Vec<RelayFamily>,
}

/// Response body for `GET /api/relay/job`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayJobResponse {
    /// Pending signed relay job for the requesting participant, if any.
    pub job: Option<SignedRelayJob>,
}

/// Parsed metadata for one raw binary upload chunk to `POST /api/relay/upload`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayUploadChunkMeta {
    /// Signed job identifier.
    pub job_id: String,
    /// Relay device identifier bound to the job (verified against the session participant).
    pub relay_device_id: String,
    /// Upload job token carried in `x-relay-token` (the signed job signature).
    pub token: String,
    /// Zero-based deterministic chunk sequence.
    pub sequence: u32,
    /// Byte offset relative to the start of the job range.
    pub offset: u64,
    /// Optional total payload size for this job.
    pub total_size: Option<u64>,
}

/// Acknowledgement for one accepted upload chunk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayUploadAck {
    /// Signed job identifier.
    pub job_id: String,
    /// Accepted chunk sequence.
    pub sequence: u32,
    /// Total bytes received so far for this job.
    pub received_bytes: u64,
    /// Whether the complete file was reassembled, validated and finalized.
    pub complete: bool,
}

/// Sanitized upload/relay errors returned by the host provider to the guest HTTP layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayUploadError {
    Disabled,
    Unsupported,
    JobNotFound,
    InvalidToken,
    InvalidJob,
    InvalidChunk(String),
    Conflict(String),
    TooLarge,
    QuotaExceeded,
    Internal,
}

impl fmt::Display for RelayUploadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => f.write_str("relay is disabled"),
            Self::Unsupported => f.write_str("relay uploads are unavailable"),
            Self::JobNotFound => f.write_str("relay job not found"),
            Self::InvalidToken => f.write_str("invalid relay job token"),
            Self::InvalidJob => f.write_str("invalid relay job"),
            Self::InvalidChunk(message) => f.write_str(message),
            Self::Conflict(message) => f.write_str(message),
            Self::TooLarge => f.write_str("relay chunk is too large"),
            Self::QuotaExceeded => f.write_str("relay quota exceeded"),
            Self::Internal => f.write_str("relay upload failed"),
        }
    }
}

impl std::error::Error for RelayUploadError {}

/// Master-provided relay status sink. Implementations must never log raw hashes or addresses.
pub trait GuestRelayProvider: Send + Sync {
    /// Records the validated lane reports for `participant` and returns families to prompt.
    fn report_status(&self, participant: &str, lanes: &[GuestRelayLaneReport]) -> Vec<RelayFamily>;

    /// Returns a pending signed relay job bound to `participant`, if any.
    fn next_job(&self, _participant: &str) -> Option<SignedRelayJob> {
        None
    }

    /// Validates and stores one raw upload chunk for a signed relay job.
    fn upload_chunk(
        &self,
        _participant: &str,
        _meta: &RelayUploadChunkMeta,
        _data: &[u8],
    ) -> Result<RelayUploadAck, RelayUploadError> {
        Err(RelayUploadError::Unsupported)
    }
}

/// Validates the shape and value ranges of a guest relay status report.
pub(crate) fn validate_lanes(lanes: &[GuestRelayLaneReport]) -> Result<(), &'static str> {
    if lanes.len() > MAX_RELAY_LANES {
        return Err("too many relay lanes");
    }
    let mut seen_ipv4 = false;
    let mut seen_ipv6 = false;
    for lane in lanes {
        match lane.family {
            RelayFamily::Ipv4 => {
                if seen_ipv4 {
                    return Err("duplicate relay lane family");
                }
                seen_ipv4 = true;
            }
            RelayFamily::Ipv6 => {
                if seen_ipv6 {
                    return Err("duplicate relay lane family");
                }
                seen_ipv6 = true;
            }
        }
        if !is_valid_egress_hash(&lane.egress_hash) {
            return Err("invalid egress hash");
        }
        if !lane.throughput_kbps.is_finite()
            || !(0.0..=MAX_THROUGHPUT_KBPS).contains(&lane.throughput_kbps)
        {
            return Err("invalid throughput");
        }
        if !lane.rtt_ms.is_finite() || !(0.0..=MAX_RTT_MS).contains(&lane.rtt_ms) {
            return Err("invalid rtt");
        }
    }
    Ok(())
}

fn is_valid_egress_hash(hash: &str) -> bool {
    hash.len() == EGRESS_HASH_LEN
        && hash
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Shared relay configuration cell shared between the server handle and app state.
pub(crate) type SharedRelayConfig = Arc<std::sync::Mutex<GuestRelayConfig>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_hash(seed: u8) -> String {
        format!("{seed:02x}").repeat(20)
    }

    fn lane(family: RelayFamily) -> GuestRelayLaneReport {
        GuestRelayLaneReport {
            family,
            egress_hash: valid_hash(0xab),
            throughput_kbps: 500.0,
            rtt_ms: 25.0,
            probe_ok: true,
            consent: ConsentState::None,
            paused: false,
            hidden: false,
            metered: false,
            low_battery: false,
        }
    }

    #[test]
    fn default_config_is_disabled_with_exact_detection_hosts() {
        let config = GuestRelayConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.party_instance_id, "");
        assert_eq!(config.salt_hex, "");
        assert_eq!(config.min_throughput_kbps, 500.0);
        assert_eq!(
            config.detection_hosts,
            vec![
                "api.ipify.org",
                "api64.ipify.org",
                "api6.ipify.org",
                "ipv4.icanhazip.com",
                "ipv6.icanhazip.com",
                "ipv4.seeip.org",
                "ipv6.seeip.org",
            ]
        );
        assert!(config.probe_urls.is_empty());
    }

    #[test]
    fn config_serde_uses_snake_case_and_defaults_missing_fields() {
        let config = GuestRelayConfig {
            enabled: true,
            party_instance_id: "party-1".to_owned(),
            salt_hex: "0123456789abcdef0123456789abcdef".to_owned(),
            min_throughput_kbps: 750.0,
            detection_hosts: vec!["api.ipify.org".to_owned()],
            probe_urls: vec!["https://example.invalid/probe".to_owned()],
        };
        let json = serde_json::to_value(&config).expect("serialize config");
        assert_eq!(json["party_instance_id"], "party-1");
        assert_eq!(json["salt_hex"], "0123456789abcdef0123456789abcdef");
        assert_eq!(json["min_throughput_kbps"], 750.0);
        assert_eq!(json["detection_hosts"][0], "api.ipify.org");
        assert_eq!(json["probe_urls"][0], "https://example.invalid/probe");

        let partial: GuestRelayConfig =
            serde_json::from_str(r#"{"enabled":true}"#).expect("partial config");
        assert!(partial.enabled);
        assert_eq!(
            partial.detection_hosts,
            GuestRelayConfig::default().detection_hosts
        );
        assert_eq!(partial.min_throughput_kbps, 500.0);
        assert!(partial.probe_urls.is_empty());
    }

    #[test]
    fn lane_report_requires_exact_fields_and_rejects_unknown_fields() {
        let valid = serde_json::json!({
            "family": "ipv4",
            "egress_hash": valid_hash(0x12),
            "throughput_kbps": 500.0,
            "rtt_ms": 20.0,
            "probe_ok": true,
            "consent": "none",
            "paused": false,
            "hidden": false,
            "metered": false,
            "low_battery": false
        });
        let parsed: GuestRelayLaneReport =
            serde_json::from_value(valid.clone()).expect("valid lane report");
        assert_eq!(parsed.family, RelayFamily::Ipv4);
        assert_eq!(parsed.consent, ConsentState::None);

        let mut unknown = valid.clone();
        unknown["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<GuestRelayLaneReport>(unknown).is_err());

        let mut missing = valid;
        missing
            .as_object_mut()
            .expect("object")
            .remove("egress_hash");
        assert!(serde_json::from_value::<GuestRelayLaneReport>(missing).is_err());
    }

    #[test]
    fn validation_accepts_valid_lanes_and_boundaries() {
        assert!(validate_lanes(&[]).is_ok());

        let mut ipv4 = lane(RelayFamily::Ipv4);
        ipv4.throughput_kbps = 0.0;
        ipv4.rtt_ms = 0.0;
        let mut ipv6 = lane(RelayFamily::Ipv6);
        ipv6.egress_hash = valid_hash(0x00);
        ipv6.throughput_kbps = 1_000_000.0;
        ipv6.rtt_ms = 60_000.0;
        assert!(validate_lanes(&[ipv4, ipv6]).is_ok());
    }

    #[test]
    fn validation_rejects_too_many_or_duplicate_families() {
        let ipv4 = lane(RelayFamily::Ipv4);
        let ipv4_again = GuestRelayLaneReport {
            family: RelayFamily::Ipv4,
            ..lane(RelayFamily::Ipv4)
        };
        let ipv6 = lane(RelayFamily::Ipv6);
        assert!(validate_lanes(&[ipv4.clone(), ipv4_again]).is_err());
        assert!(validate_lanes(&[ipv4.clone(), ipv6.clone(), ipv4]).is_err());
    }

    #[test]
    fn validation_rejects_invalid_hashes_and_ranges() {
        let base = lane(RelayFamily::Ipv4);

        for hash in [
            String::new(),
            "a".repeat(39),
            "a".repeat(41),
            "A".repeat(40),
            format!("{}g", "a".repeat(39)),
            format!(" {}", "a".repeat(39)),
        ] {
            let mut report = base.clone();
            report.egress_hash = hash;
            assert!(validate_lanes(&[report]).is_err());
        }

        for throughput in [-0.1, f64::NAN, f64::INFINITY, 1_000_000.1] {
            let mut report = base.clone();
            report.throughput_kbps = throughput;
            assert!(validate_lanes(&[report]).is_err());
        }

        for rtt in [-1.0, f64::NAN, f64::INFINITY, 60_000.1] {
            let mut report = base.clone();
            report.rtt_ms = rtt;
            assert!(validate_lanes(&[report]).is_err());
        }
    }

    #[test]
    fn status_response_serializes_prompt_families() {
        let response = GuestRelayStatusResponse {
            prompt_families: vec![RelayFamily::Ipv4, RelayFamily::Ipv6],
        };
        let json = serde_json::to_value(&response).expect("serialize response");
        assert_eq!(
            json,
            serde_json::json!({"prompt_families": ["ipv4", "ipv6"]})
        );
        let empty = GuestRelayStatusResponse {
            prompt_families: Vec::new(),
        };
        assert_eq!(
            serde_json::to_value(&empty).expect("serialize empty response"),
            serde_json::json!({"prompt_families": []})
        );
    }

    #[test]
    fn provider_trait_is_invoked_with_participant_and_lanes() {
        struct FakeProvider {
            calls: std::sync::Mutex<Vec<(String, Vec<GuestRelayLaneReport>)>>,
        }
        impl GuestRelayProvider for FakeProvider {
            fn report_status(
                &self,
                participant: &str,
                lanes: &[GuestRelayLaneReport],
            ) -> Vec<RelayFamily> {
                self.calls
                    .lock()
                    .expect("calls lock")
                    .push((participant.to_owned(), lanes.to_vec()));
                lanes.iter().map(|lane| lane.family).collect()
            }
        }

        let provider = FakeProvider {
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let reports = vec![lane(RelayFamily::Ipv4), lane(RelayFamily::Ipv6)];
        let prompts = provider.report_status("participant-1", &reports);
        assert_eq!(prompts, vec![RelayFamily::Ipv4, RelayFamily::Ipv6]);
        let calls = provider.calls.lock().expect("calls lock");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "participant-1");
        assert_eq!(calls[0].1, reports);
    }
}
