//! Master-side relay state and privacy-preserving egress detection.
//!
//! Raw IP addresses and salted egress hashes are kept in memory only. They are
//! never logged, persisted, or exposed through the serializable DTOs in this
//! module. The JSON DTOs intentionally contain no IP or hash fields.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use party_relay::{
    ConsentState, DEFAULT_MIN_THROUGHPUT_KBPS, RelayFamily, canonicalize_ip,
    generate_party_salt_hex, host_egress_hash,
};
use party_server::{GuestRelayConfig, GuestRelayLaneReport};
use serde::Serialize;

/// Detection hosts delivered to guests through [`GuestRelayConfig`].
pub(crate) const DETECTION_HOSTS: [&str; 7] = [
    "api.ipify.org",
    "api64.ipify.org",
    "api6.ipify.org",
    "ipv4.icanhazip.com",
    "ipv6.icanhazip.com",
    "ipv4.seeip.org",
    "ipv6.seeip.org",
];

const DETECTION_TIMEOUT: Duration = Duration::from_millis(2500);
const MAX_DETECTION_BODY_BYTES: u64 = 1024;

const IPV4_DETECTION_URLS: [&str; 3] = [
    "https://api.ipify.org?format=json",
    "https://ipv4.icanhazip.com",
    "https://ipv4.seeip.org/jsonip",
];
const IPV6_DETECTION_URLS: [&str; 3] = [
    "https://api6.ipify.org?format=json",
    "https://ipv6.icanhazip.com",
    "https://ipv6.seeip.org/jsonip",
];
const AUTO_DETECTION_URL: &str = "https://api64.ipify.org?format=json";

const DEFAULT_CAPABILITY_MODE: &str = "unknown";

/// Privacy-safe view of one device/family relay lane for the Master UI.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct RelayLaneView {
    pub participant: String,
    pub display_name: String,
    pub family: RelayFamily,
    pub consent: ConsentState,
    pub throughput_kbps: f64,
    pub rtt_ms: f64,
    pub probe_ok: bool,
    pub eligible: bool,
    pub prompt_eligible: bool,
    pub capability_mode: String,
    pub active_jobs: u32,
    pub bytes_relayed: u64,
    pub failures: u32,
    pub paused: bool,
    pub hidden: bool,
    pub metered: bool,
    pub low_battery: bool,
    pub last_heartbeat_secs: u64,
}

/// Privacy-safe Master egress detection status.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct RelayMasterDetectionView {
    pub ipv4: bool,
    pub ipv6: bool,
    pub last_error: Option<String>,
}

/// Aggregated operational relay queue counters.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct RelayQueueStatsView {
    pub active_jobs: u32,
    pub bytes_relayed: u64,
    pub failures: u32,
}

/// Complete privacy-safe relay state for the Master UI.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct RelayStateDto {
    pub enabled: bool,
    pub phase0_approved: bool,
    pub party_instance_id: String,
    pub min_throughput_kbps: f64,
    pub master_detection: RelayMasterDetectionView,
    pub devices: Vec<RelayLaneView>,
    pub queue_stats: RelayQueueStatsView,
}

#[derive(Clone, Debug)]
struct LaneState {
    participant: String,
    display_name: String,
    family: RelayFamily,
    /// Salted egress hash only; never serialized or logged.
    egress_hash: String,
    consent: ConsentState,
    throughput_kbps: f64,
    rtt_ms: f64,
    probe_ok: bool,
    eligible: bool,
    prompt_eligible: bool,
    active_jobs: u32,
    bytes_relayed: u64,
    failures: u32,
    paused: bool,
    hidden: bool,
    metered: bool,
    low_battery: bool,
    last_heartbeat_secs: u64,
}

impl LaneState {
    fn new(participant: &str, family: RelayFamily) -> Self {
        Self {
            participant: participant.to_owned(),
            display_name: participant.to_owned(),
            family,
            egress_hash: String::new(),
            consent: ConsentState::None,
            throughput_kbps: 0.0,
            rtt_ms: 0.0,
            probe_ok: false,
            eligible: false,
            prompt_eligible: false,
            active_jobs: 0,
            bytes_relayed: 0,
            failures: 0,
            paused: false,
            hidden: false,
            metered: false,
            low_battery: false,
            last_heartbeat_secs: 0,
        }
    }
}

struct RelayState {
    enabled: bool,
    party_instance_id: String,
    salt_hex: String,
    min_throughput_kbps: f64,
    probe_urls: Vec<String>,
    /// Salted Master egress hashes only, kept in memory for the party.
    master_hashes: BTreeMap<RelayFamily, String>,
    master_ipv4_detected: bool,
    master_ipv6_detected: bool,
    master_last_error: Option<String>,
    /// Keyed by `(participant, family)` so iteration is deterministic.
    devices: BTreeMap<(String, RelayFamily), LaneState>,
}

/// Thread-safe, in-memory relay coordinator owned by the Master.
pub(crate) struct RelayManager {
    inner: Mutex<RelayState>,
}

impl Default for RelayManager {
    fn default() -> Self {
        Self::new()
    }
}

impl RelayManager {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(RelayState {
                enabled: false,
                party_instance_id: random_hex_16(),
                salt_hex: generate_salt_hex(),
                min_throughput_kbps: DEFAULT_MIN_THROUGHPUT_KBPS,
                probe_urls: Vec::new(),
                master_hashes: BTreeMap::new(),
                master_ipv4_detected: false,
                master_ipv6_detected: false,
                master_last_error: None,
                devices: BTreeMap::new(),
            }),
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, RelayState> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn enabled(&self) -> bool {
        self.lock_state().enabled
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        let mut inner = self.lock_state();
        if enabled && inner.salt_hex.is_empty() {
            inner.salt_hex = generate_salt_hex();
        }
        inner.enabled = enabled;
        if !enabled {
            // Host disable stops active work immediately; ephemeral lane history and
            // usage counters remain in memory until `reset_party`.
            for lane in inner.devices.values_mut() {
                lane.active_jobs = 0;
            }
        }
    }

    /// Clears ephemeral party relay state (salt, hashes, detection flags and lanes).
    #[allow(dead_code)]
    pub(crate) fn reset_party(&self) {
        let mut inner = self.lock_state();
        inner.enabled = false;
        inner.party_instance_id = random_hex_16();
        inner.salt_hex = generate_salt_hex();
        inner.probe_urls.clear();
        inner.master_hashes.clear();
        inner.master_ipv4_detected = false;
        inner.master_ipv6_detected = false;
        inner.master_last_error = None;
        inner.devices.clear();
    }

    pub(crate) fn guest_config(&self) -> GuestRelayConfig {
        let inner = self.lock_state();
        GuestRelayConfig {
            enabled: inner.enabled,
            party_instance_id: inner.party_instance_id.clone(),
            salt_hex: inner.salt_hex.clone(),
            min_throughput_kbps: inner.min_throughput_kbps,
            detection_hosts: DETECTION_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect(),
            probe_urls: inner.probe_urls.clone(),
        }
    }

    pub(crate) fn snapshot(&self) -> RelayStateDto {
        let inner = self.lock_state();
        let mut devices = Vec::with_capacity(inner.devices.len());
        let mut queue_stats = RelayQueueStatsView {
            active_jobs: 0,
            bytes_relayed: 0,
            failures: 0,
        };

        for lane in inner.devices.values() {
            queue_stats.active_jobs = queue_stats.active_jobs.saturating_add(lane.active_jobs);
            queue_stats.bytes_relayed =
                queue_stats.bytes_relayed.saturating_add(lane.bytes_relayed);
            queue_stats.failures = queue_stats.failures.saturating_add(lane.failures);

            let display_name = if lane.display_name.trim().is_empty() {
                lane.participant.clone()
            } else {
                lane.display_name.clone()
            };
            devices.push(RelayLaneView {
                participant: lane.participant.clone(),
                display_name,
                family: lane.family,
                consent: lane.consent,
                throughput_kbps: lane.throughput_kbps,
                rtt_ms: lane.rtt_ms,
                probe_ok: lane.probe_ok,
                eligible: lane.eligible,
                prompt_eligible: lane.prompt_eligible,
                capability_mode: DEFAULT_CAPABILITY_MODE.to_owned(),
                active_jobs: lane.active_jobs,
                bytes_relayed: lane.bytes_relayed,
                failures: lane.failures,
                paused: lane.paused,
                hidden: lane.hidden,
                metered: lane.metered,
                low_battery: lane.low_battery,
                last_heartbeat_secs: lane.last_heartbeat_secs,
            });
        }

        devices.sort_by(|left, right| {
            left.participant
                .cmp(&right.participant)
                .then_with(|| left.family.cmp(&right.family))
        });

        RelayStateDto {
            enabled: inner.enabled,
            phase0_approved: false,
            party_instance_id: inner.party_instance_id.clone(),
            min_throughput_kbps: inner.min_throughput_kbps,
            master_detection: RelayMasterDetectionView {
                ipv4: inner.master_ipv4_detected,
                ipv6: inner.master_ipv6_detected,
                last_error: inner.master_last_error.clone(),
            },
            devices,
            queue_stats,
        }
    }

    /// Applies one guest/screen relay status report.
    ///
    /// Consent is never reset by an updated egress hash: an accepted lane stays
    /// accepted (and is not re-prompted) across IP changes.
    pub(crate) fn report_status(
        &self,
        participant: &str,
        display_name: Option<&str>,
        lanes: &[GuestRelayLaneReport],
    ) -> Vec<RelayFamily> {
        let now = now_secs();
        let mut inner = self.lock_state();
        let min_kbps = inner.min_throughput_kbps;
        let provided_display_name = display_name.map(str::trim).filter(|name| !name.is_empty());
        let RelayState {
            master_hashes,
            devices,
            ..
        } = &mut *inner;

        let mut reported = [false; 2];
        for report in lanes {
            let family_index = match report.family {
                RelayFamily::Ipv4 => 0,
                RelayFamily::Ipv6 => 1,
            };
            reported[family_index] = true;

            let key = (participant.to_owned(), report.family);
            let lane = devices
                .entry(key)
                .or_insert_with(|| LaneState::new(participant, report.family));

            if let Some(name) = provided_display_name {
                lane.display_name = name.to_owned();
            } else if lane.display_name.trim().is_empty() {
                lane.display_name = participant.to_owned();
            }
            lane.participant = participant.to_owned();
            lane.family = report.family;
            lane.egress_hash = report.egress_hash.clone();
            lane.consent = report.consent;
            lane.throughput_kbps = report.throughput_kbps;
            lane.rtt_ms = report.rtt_ms;
            lane.probe_ok = report.probe_ok;
            lane.paused = report.paused;
            lane.hidden = report.hidden;
            lane.metered = report.metered;
            lane.low_battery = report.low_battery;
            lane.last_heartbeat_secs = now;
            recompute_lane_eligibility(lane, master_hashes, min_kbps);
        }

        let mut prompt_families = Vec::new();
        for (index, family) in [RelayFamily::Ipv4, RelayFamily::Ipv6]
            .into_iter()
            .enumerate()
        {
            if !reported[index] {
                continue;
            }
            let key = (participant.to_owned(), family);
            if devices.get(&key).is_some_and(|lane| lane.prompt_eligible) {
                prompt_families.push(family);
            }
        }
        prompt_families
    }

    /// Starts a background Master egress detection pass without blocking the caller.
    pub(crate) fn refresh_master_egress(self: &Arc<Self>) {
        if !self.enabled() {
            return;
        }
        let manager = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("party-relay-egress".to_owned())
            .spawn(move || {
                manager.detect_master_egress_blocking();
            });
    }

    /// Performs Master IPv4/IPv6 egress detection synchronously and updates state.
    pub(crate) fn detect_master_egress_blocking(&self) -> (bool, bool, Option<String>) {
        let (enabled, salt_hex) = {
            let inner = self.lock_state();
            (inner.enabled, inner.salt_hex.clone())
        };
        if !enabled {
            return (false, false, None);
        }
        if salt_hex.is_empty() {
            return self.apply_master_detection(None, None);
        }

        let mut ipv4_hash = detect_family_hash(RelayFamily::Ipv4, &salt_hex);
        let mut ipv6_hash = detect_family_hash(RelayFamily::Ipv6, &salt_hex);
        if (ipv4_hash.is_none() || ipv6_hash.is_none())
            && let Some((family, hash)) = detect_auto_hash(&salt_hex)
        {
            match family {
                RelayFamily::Ipv4 if ipv4_hash.is_none() => ipv4_hash = Some(hash),
                RelayFamily::Ipv6 if ipv6_hash.is_none() => ipv6_hash = Some(hash),
                _ => {}
            }
        }
        self.apply_master_detection(ipv4_hash, ipv6_hash)
    }

    fn apply_master_detection(
        &self,
        ipv4_hash: Option<String>,
        ipv6_hash: Option<String>,
    ) -> (bool, bool, Option<String>) {
        let mut inner = self.lock_state();
        if !inner.enabled {
            return (false, false, None);
        }

        let ipv4_ok = ipv4_hash.is_some();
        let ipv6_ok = ipv6_hash.is_some();
        let error = sanitized_master_error(ipv4_ok, ipv6_ok);

        if let Some(hash) = ipv4_hash {
            inner.master_hashes.insert(RelayFamily::Ipv4, hash);
        } else {
            inner.master_hashes.remove(&RelayFamily::Ipv4);
        }
        if let Some(hash) = ipv6_hash {
            inner.master_hashes.insert(RelayFamily::Ipv6, hash);
        } else {
            inner.master_hashes.remove(&RelayFamily::Ipv6);
        }
        inner.master_ipv4_detected = ipv4_ok;
        inner.master_ipv6_detected = ipv6_ok;
        inner.master_last_error = error.clone();

        let min_kbps = inner.min_throughput_kbps;
        let RelayState {
            master_hashes,
            devices,
            ..
        } = &mut *inner;
        for lane in devices.values_mut() {
            recompute_lane_eligibility(lane, master_hashes, min_kbps);
        }

        (ipv4_ok, ipv6_ok, error)
    }
}

fn recompute_lane_eligibility(
    lane: &mut LaneState,
    master_hashes: &BTreeMap<RelayFamily, String>,
    min_throughput_kbps: f64,
) {
    let master_hash = master_hashes.get(&lane.family).map(String::as_str);
    let eligible = master_hash.is_some_and(|master_hash| {
        !master_hash.is_empty()
            && !lane.egress_hash.is_empty()
            && lane.egress_hash != master_hash
            && lane.probe_ok
            && lane.throughput_kbps.is_finite()
            && lane.throughput_kbps >= min_throughput_kbps
            && !lane.paused
            && !lane.hidden
            && !lane.metered
            && !lane.low_battery
    });
    lane.eligible = eligible;
    lane.prompt_eligible = lane.consent == ConsentState::None && eligible;
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random_hex_16() -> String {
    generate_party_salt_hex().unwrap_or_else(|_| fallback_hex_16())
}

fn generate_salt_hex() -> String {
    generate_party_salt_hex().unwrap_or_else(|_| fallback_hex_16())
}

fn fallback_hex_16() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mixed = nanos ^ (u128::from(std::process::id()) << 64) ^ nanos.rotate_left(37);
    hex::encode(mixed.to_be_bytes())
}

fn sanitized_master_error(ipv4_detected: bool, ipv6_detected: bool) -> Option<String> {
    match (ipv4_detected, ipv6_detected) {
        (true, true) => None,
        (false, false) => Some("master egress detection failed".to_owned()),
        (false, true) => Some("master IPv4 detection failed".to_owned()),
        (true, false) => Some("master IPv6 detection failed".to_owned()),
    }
}

fn build_detection_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(DETECTION_TIMEOUT))
        .http_status_as_error(false)
        .build();
    config.into()
}

fn fetch_detection_body(agent: &ureq::Agent, url: &str) -> Option<String> {
    let mut response = agent
        .get(url)
        .header(
            "User-Agent",
            concat!("party-player/", env!("CARGO_PKG_VERSION")),
        )
        .header("Accept", "application/json, text/plain")
        .call()
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(MAX_DETECTION_BODY_BYTES)
        .read_to_string()
        .ok()
}

fn extract_detected_ip_candidate(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_DETECTION_BODY_BYTES as usize {
        return None;
    }
    if trimmed.starts_with('{') {
        let value: serde_json::Value = serde_json::from_str(trimmed).ok()?;
        let object = value.as_object()?;
        let ip = object.get("ip")?.as_str()?.trim();
        if ip.is_empty() {
            None
        } else {
            Some(ip.to_owned())
        }
    } else {
        Some(trimmed.to_owned())
    }
}

fn parse_detected_ip(body: &str, family: RelayFamily) -> Option<String> {
    let candidate = extract_detected_ip_candidate(body)?;
    canonicalize_ip(&candidate, family)
}

fn parse_detected_ip_any(body: &str) -> Option<(RelayFamily, String)> {
    let candidate = extract_detected_ip_candidate(body)?;
    if let Some(canonical) = canonicalize_ip(&candidate, RelayFamily::Ipv4) {
        return Some((RelayFamily::Ipv4, canonical));
    }
    canonicalize_ip(&candidate, RelayFamily::Ipv6).map(|canonical| (RelayFamily::Ipv6, canonical))
}

fn detect_family_hash(family: RelayFamily, salt_hex: &str) -> Option<String> {
    let agent = build_detection_agent();
    let urls: &[&str] = match family {
        RelayFamily::Ipv4 => &IPV4_DETECTION_URLS,
        RelayFamily::Ipv6 => &IPV6_DETECTION_URLS,
    };
    for url in urls {
        let Some(body) = fetch_detection_body(&agent, url) else {
            continue;
        };
        let Some(canonical_ip) = parse_detected_ip(&body, family) else {
            continue;
        };
        // Hash immediately and let the raw IP go out of scope; it is never stored or logged.
        if let Some(hash) = host_egress_hash(salt_hex, family, &canonical_ip) {
            return Some(hash);
        }
    }
    None
}

fn detect_auto_hash(salt_hex: &str) -> Option<(RelayFamily, String)> {
    let agent = build_detection_agent();
    let body = fetch_detection_body(&agent, AUTO_DETECTION_URL)?;
    let (family, canonical_ip) = parse_detected_ip_any(&body)?;
    let hash = host_egress_hash(salt_hex, family, &canonical_ip)?;
    Some((family, hash))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn test_lane(
        family: RelayFamily,
        egress_hash: impl Into<String>,
        throughput_kbps: f64,
        consent: ConsentState,
    ) -> GuestRelayLaneReport {
        GuestRelayLaneReport {
            family,
            egress_hash: egress_hash.into(),
            throughput_kbps,
            rtt_ms: 15.0,
            probe_ok: true,
            consent,
            paused: false,
            hidden: false,
            metered: false,
            low_battery: false,
        }
    }

    fn enabled_manager_with_master_hashes(
        ipv4_hash: impl Into<String>,
        ipv6_hash: impl Into<String>,
    ) -> RelayManager {
        let manager = RelayManager::new();
        manager.set_enabled(true);
        let _ = manager.apply_master_detection(Some(ipv4_hash.into()), Some(ipv6_hash.into()));
        manager
    }

    fn host_hash(manager: &RelayManager, family: RelayFamily, raw_ip: &str) -> String {
        let salt_hex = manager.lock_state().salt_hex.clone();
        host_egress_hash(&salt_hex, family, raw_ip).expect("valid test IP")
    }

    fn only_lane(manager: &RelayManager) -> RelayLaneView {
        let mut devices = manager.snapshot().devices;
        assert_eq!(devices.len(), 1);
        devices.remove(0)
    }

    fn assert_no_forbidden_keys(value: &Value) {
        match value {
            Value::Object(map) => {
                for (key, nested) in map {
                    assert_ne!(key, "ip", "DTO must not expose an ip key");
                    assert_ne!(key, "hash", "DTO must not expose a hash key");
                    assert_ne!(key, "egress_hash", "DTO must not expose egress_hash");
                    assert!(!key.contains("hash"), "DTO must not expose hash fields");
                    assert_no_forbidden_keys(nested);
                }
            }
            Value::Array(items) => {
                for item in items {
                    assert_no_forbidden_keys(item);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn dto_json_contains_no_ip_or_hash_keys_or_raw_ip() {
        let manager = enabled_manager_with_master_hashes("master-v4-hash", "master-v6-hash");
        let raw_ip = "198.51.100.42";
        let guest_hash = host_hash(&manager, RelayFamily::Ipv4, raw_ip);
        let _ = manager.report_status(
            "device-a",
            Some("Alice"),
            &[test_lane(
                RelayFamily::Ipv4,
                guest_hash,
                1200.0,
                ConsentState::Accepted,
            )],
        );

        let snapshot = manager.snapshot();
        assert!(!snapshot.phase0_approved);
        let value = serde_json::to_value(&snapshot).expect("serialize snapshot");
        assert_no_forbidden_keys(&value);
        let json = value.to_string();
        assert!(!json.contains("\"ip\":"));
        assert!(!json.contains("\"hash\":"));
        assert!(!json.contains("\"egress_hash\":"));
        assert!(!json.contains(raw_ip));
    }

    #[test]
    fn prompt_only_when_eligible_and_consent_none() {
        let manager = enabled_manager_with_master_hashes("master-v4-hash", "master-v6-hash");

        let prompts = manager.report_status(
            "device-a",
            Some("Alice"),
            &[test_lane(
                RelayFamily::Ipv4,
                "guest-v4-hash",
                1000.0,
                ConsentState::None,
            )],
        );
        assert_eq!(prompts, vec![RelayFamily::Ipv4]);
        let lane = manager
            .snapshot()
            .devices
            .into_iter()
            .find(|lane| lane.family == RelayFamily::Ipv4)
            .expect("ipv4 lane");
        assert!(lane.eligible);
        assert!(lane.prompt_eligible);

        for consent in [
            ConsentState::Prompted,
            ConsentState::Accepted,
            ConsentState::Declined,
            ConsentState::Revoked,
        ] {
            let prompts = manager.report_status(
                "device-a",
                Some("Alice"),
                &[test_lane(
                    RelayFamily::Ipv4,
                    "guest-v4-hash",
                    1000.0,
                    consent,
                )],
            );
            assert!(prompts.is_empty(), "no prompt for {consent:?}");
            let lane = manager
                .snapshot()
                .devices
                .into_iter()
                .find(|lane| lane.family == RelayFamily::Ipv4)
                .expect("ipv4 lane");
            assert!(!lane.prompt_eligible);
        }

        // Ineligible lane with `none` consent must not prompt.
        let mut failed_probe = test_lane(
            RelayFamily::Ipv4,
            "guest-v4-hash",
            600.0,
            ConsentState::None,
        );
        failed_probe.probe_ok = false;
        let prompts = manager.report_status("device-a", Some("Alice"), &[failed_probe]);
        assert!(prompts.is_empty());
    }

    #[test]
    fn ip_change_hash_update_keeps_accepted_consent_without_reprompt() {
        let manager = RelayManager::new();
        manager.set_enabled(true);
        let master_v4_a = host_hash(&manager, RelayFamily::Ipv4, "203.0.113.10");
        let master_v6 = host_hash(&manager, RelayFamily::Ipv6, "2001:db8::10");
        let _ = manager.apply_master_detection(Some(master_v4_a), Some(master_v6));

        let guest_v4_a = host_hash(&manager, RelayFamily::Ipv4, "198.51.100.20");
        let prompts = manager.report_status(
            "device-a",
            Some("Alice"),
            &[test_lane(
                RelayFamily::Ipv4,
                guest_v4_a,
                1500.0,
                ConsentState::Accepted,
            )],
        );
        assert!(prompts.is_empty());

        // Master egress changes; guest also re-detects a new IP under existing consent.
        let master_v4_b = host_hash(&manager, RelayFamily::Ipv4, "203.0.113.11");
        let _ = manager
            .apply_master_detection(Some(master_v4_b.clone()), Some("master-v6-hash".to_owned()));
        let guest_v4_b = host_hash(&manager, RelayFamily::Ipv4, "198.51.100.21");
        let prompts = manager.report_status(
            "device-a",
            Some("Alice"),
            &[test_lane(
                RelayFamily::Ipv4,
                guest_v4_b,
                1500.0,
                ConsentState::Accepted,
            )],
        );
        assert!(prompts.is_empty());
        let lane = only_lane(&manager);
        assert_eq!(lane.consent, ConsentState::Accepted);
        assert!(lane.eligible);
        assert!(!lane.prompt_eligible);

        // Guest moves to the Master's egress: ineligible but still no re-prompt.
        let prompts = manager.report_status(
            "device-a",
            Some("Alice"),
            &[test_lane(
                RelayFamily::Ipv4,
                master_v4_b,
                1500.0,
                ConsentState::Accepted,
            )],
        );
        assert!(prompts.is_empty());
        let lane = only_lane(&manager);
        assert_eq!(lane.consent, ConsentState::Accepted);
        assert!(!lane.eligible);
        assert!(!lane.prompt_eligible);
    }

    #[test]
    fn same_hash_lane_is_ineligible() {
        let manager = enabled_manager_with_master_hashes("same-master-hash", "master-v6-hash");
        let prompts = manager.report_status(
            "device-a",
            Some("Alice"),
            &[test_lane(
                RelayFamily::Ipv4,
                "same-master-hash",
                2000.0,
                ConsentState::None,
            )],
        );
        assert!(prompts.is_empty());
        let lane = only_lane(&manager);
        assert!(!lane.eligible);
        assert!(!lane.prompt_eligible);
    }

    #[test]
    fn throughput_threshold_is_500_kbps() {
        let manager = enabled_manager_with_master_hashes("master-v4-hash", "master-v6-hash");

        let prompts = manager.report_status(
            "device-a",
            Some("Alice"),
            &[test_lane(
                RelayFamily::Ipv4,
                "guest-v4-hash",
                499.99,
                ConsentState::None,
            )],
        );
        assert!(prompts.is_empty());
        let lane = only_lane(&manager);
        assert!(!lane.eligible);
        assert!(!lane.prompt_eligible);

        let prompts = manager.report_status(
            "device-a",
            Some("Alice"),
            &[test_lane(
                RelayFamily::Ipv4,
                "guest-v4-hash",
                500.0,
                ConsentState::None,
            )],
        );
        assert_eq!(prompts, vec![RelayFamily::Ipv4]);
        let lane = only_lane(&manager);
        assert!(lane.eligible);
        assert!(lane.prompt_eligible);
    }

    #[test]
    fn snapshot_ordering_and_prompt_family_order_are_deterministic() {
        let manager = enabled_manager_with_master_hashes("master-v4-hash", "master-v6-hash");

        let prompts = manager.report_status(
            "zeta",
            None,
            &[
                test_lane(
                    RelayFamily::Ipv6,
                    "zeta-guest-v6",
                    1000.0,
                    ConsentState::None,
                ),
                test_lane(
                    RelayFamily::Ipv4,
                    "zeta-guest-v4",
                    1000.0,
                    ConsentState::None,
                ),
            ],
        );
        assert_eq!(prompts, vec![RelayFamily::Ipv4, RelayFamily::Ipv6]);
        let _ = manager.report_status(
            "alpha",
            Some("Alpha"),
            &[
                test_lane(
                    RelayFamily::Ipv6,
                    "alpha-guest-v6",
                    1000.0,
                    ConsentState::Accepted,
                ),
                test_lane(
                    RelayFamily::Ipv4,
                    "alpha-guest-v4",
                    1000.0,
                    ConsentState::Accepted,
                ),
            ],
        );

        let snapshot = manager.snapshot();
        let ordered: Vec<(String, String, RelayFamily)> = snapshot
            .devices
            .iter()
            .map(|lane| {
                (
                    lane.participant.clone(),
                    lane.display_name.clone(),
                    lane.family,
                )
            })
            .collect();
        assert_eq!(
            ordered,
            vec![
                ("alpha".to_owned(), "Alpha".to_owned(), RelayFamily::Ipv4),
                ("alpha".to_owned(), "Alpha".to_owned(), RelayFamily::Ipv6),
                ("zeta".to_owned(), "zeta".to_owned(), RelayFamily::Ipv4),
                ("zeta".to_owned(), "zeta".to_owned(), RelayFamily::Ipv6),
            ]
        );
    }

    #[test]
    fn sanitized_error_never_contains_raw_input_or_provider_details() {
        let raw_input = "203.0.113.77";
        let manager = RelayManager::new();
        manager.set_enabled(true);
        let (ipv4_ok, ipv6_ok, error) =
            manager.apply_master_detection(None, Some("master-v6-hash".to_owned()));
        assert!(!ipv4_ok);
        assert!(ipv6_ok);
        let error = error.expect("generic error");
        assert_eq!(error, "master IPv4 detection failed");
        assert!(!error.contains(raw_input));
        assert!(!error.contains("203.0.113"));
        assert!(!error.contains("http"));

        let snapshot = manager.snapshot();
        assert_eq!(
            snapshot.master_detection.last_error.as_deref(),
            Some("master IPv4 detection failed")
        );
        assert_eq!(
            sanitized_master_error(false, false).as_deref(),
            Some("master egress detection failed")
        );
        assert_eq!(sanitized_master_error(true, true), None);
    }

    #[test]
    fn detection_response_parsing_supports_json_and_text() {
        assert_eq!(
            parse_detected_ip(r#"{"ip":"203.0.113.5"}"#, RelayFamily::Ipv4).as_deref(),
            Some("203.0.113.5")
        );
        assert_eq!(
            parse_detected_ip("  2001:0db8::1\n", RelayFamily::Ipv6).as_deref(),
            Some("2001:db8::1")
        );
        assert_eq!(parse_detected_ip("2001:db8::1", RelayFamily::Ipv4), None);
        assert_eq!(parse_detected_ip("not-an-ip", RelayFamily::Ipv4), None);
        assert_eq!(parse_detected_ip("", RelayFamily::Ipv4), None);
    }

    #[test]
    fn new_defaults_are_disabled_and_ephemeral_ids_are_hex() {
        let manager = RelayManager::new();
        assert!(!manager.enabled());
        let config = manager.guest_config();
        assert!(!config.enabled);
        assert_eq!(config.min_throughput_kbps, 500.0);
        assert!(config.probe_urls.is_empty());
        assert_eq!(
            config.detection_hosts,
            DETECTION_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect::<Vec<_>>()
        );
        assert_eq!(config.party_instance_id.len(), 32);
        assert!(
            config
                .party_instance_id
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        );
        assert_eq!(config.salt_hex.len(), 32);
        assert!(config.salt_hex.bytes().all(|byte| byte.is_ascii_hexdigit()));

        let snapshot = manager.snapshot();
        assert!(!snapshot.enabled);
        assert!(!snapshot.phase0_approved);
        assert!(!snapshot.master_detection.ipv4);
        assert!(!snapshot.master_detection.ipv6);
        assert!(snapshot.master_detection.last_error.is_none());
        assert!(snapshot.devices.is_empty());
        assert_eq!(snapshot.queue_stats.active_jobs, 0);
    }

    #[test]
    fn manager_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RelayManager>();
        assert_send_sync::<RelayStateDto>();
    }
}
