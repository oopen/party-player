//! Lane, consent and provider-capability state for guest relays.
//!
//! Consent is bound to the device/session for the party, not to an IP value.
//! Updating an observation (including a changed egress hash) never resets or
//! re-prompts consent; eligibility is always derived from the current lane
//! state.

use serde::{Deserialize, Serialize};

use crate::hash::RelayFamily;

/// Explicit per-device/per-family consent state for relaying.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentState {
    /// No prompt has been shown yet.
    #[default]
    None,
    /// A prompt was shown and the guest has not answered yet.
    Prompted,
    /// The guest explicitly accepted sharing for the party.
    Accepted,
    /// The guest declined; never prompt again for the party.
    Declined,
    /// The guest explicitly revoked sharing; relaying stops immediately.
    Revoked,
}

/// Supported audio providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    YouTube,
    SoundCloud,
}

/// Effective capability mode for a lane/provider combination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityMode {
    Unknown,
    Browser,
    NativeHelper,
    Unavailable,
}

/// Per-lane, per-provider capability probe result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderCapability {
    pub provider: ProviderKind,
    pub family: RelayFamily,
    pub browser_ok: bool,
    pub helper_ok: bool,
    pub range_supported: bool,
    pub cors_ok: bool,
    pub probe_ok: bool,
    pub throughput_kbps: f64,
    pub rtt_ms: f64,
    pub checked_at_secs: u64,
}

impl Default for ProviderCapability {
    fn default() -> Self {
        Self {
            provider: ProviderKind::YouTube,
            family: RelayFamily::Ipv4,
            browser_ok: false,
            helper_ok: false,
            range_supported: false,
            cors_ok: false,
            probe_ok: false,
            throughput_kbps: 0.0,
            rtt_ms: 0.0,
            checked_at_secs: 0,
        }
    }
}

impl ProviderCapability {
    /// Whether this provider can be fetched through a browser relay.
    pub fn browser_eligible(&self) -> bool {
        self.probe_ok && self.browser_ok
    }

    /// Whether this provider can be fetched through the optional native helper.
    pub fn helper_eligible(&self) -> bool {
        self.probe_ok && self.helper_ok
    }

    /// Effective mode reported by this capability entry.
    pub fn mode(&self) -> CapabilityMode {
        if self.browser_eligible() {
            CapabilityMode::Browser
        } else if self.helper_eligible() {
            CapabilityMode::NativeHelper
        } else {
            CapabilityMode::Unavailable
        }
    }
}

/// One IPv4 or IPv6 relay lane of a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaneRecord {
    pub device_id: String,
    pub family: RelayFamily,
    pub egress_hash: Option<String>,
    pub master_hash: Option<String>,
    pub consent: ConsentState,
    pub throughput_kbps: f64,
    pub rtt_ms: f64,
    pub probe_ok: bool,
    pub paused: bool,
    pub hidden: bool,
    pub metered: bool,
    pub low_battery: bool,
    pub capabilities: Vec<ProviderCapability>,
    pub active_jobs: u32,
    pub bytes_relayed: u64,
    pub failures: u32,
    pub success_rate: f64,
    pub ewma_throughput_kbps: f64,
    pub ewma_rtt_ms: f64,
    pub last_heartbeat_secs: u64,
}

impl Default for LaneRecord {
    fn default() -> Self {
        Self {
            device_id: String::new(),
            family: RelayFamily::Ipv4,
            egress_hash: None,
            master_hash: None,
            consent: ConsentState::None,
            throughput_kbps: 0.0,
            rtt_ms: 0.0,
            probe_ok: false,
            paused: false,
            hidden: false,
            metered: false,
            low_battery: false,
            capabilities: Vec::new(),
            active_jobs: 0,
            bytes_relayed: 0,
            failures: 0,
            success_rate: 1.0,
            ewma_throughput_kbps: 0.0,
            ewma_rtt_ms: 0.0,
            last_heartbeat_secs: 0,
        }
    }
}

impl LaneRecord {
    /// True only when a non-empty guest egress hash differs from a non-empty
    /// Master hash for the same family.
    pub fn lane_hash_differs(&self) -> bool {
        match (&self.egress_hash, &self.master_hash) {
            (Some(egress), Some(master)) => {
                !egress.is_empty() && !master.is_empty() && egress != master
            }
            _ => false,
        }
    }

    /// Hard eligibility rules shared by prompt and active states.
    pub fn base_eligible(&self, min_kbps: f64) -> bool {
        self.lane_hash_differs()
            && self.probe_ok
            && self.throughput_kbps >= min_kbps
            && !self.paused
            && !self.hidden
            && !self.metered
            && !self.low_battery
    }

    /// Whether the guest should be prompted for consent.
    pub fn prompt_eligible(&self, min_kbps: f64) -> bool {
        self.consent == ConsentState::None && self.base_eligible(min_kbps)
    }

    /// Whether this lane may currently be scheduled for relay jobs.
    pub fn active_eligible(&self, min_kbps: f64) -> bool {
        self.consent == ConsentState::Accepted && self.base_eligible(min_kbps)
    }

    /// Apply a fresh detection/probe observation.
    ///
    /// Consent is deliberately never touched: an IP change under existing
    /// consent re-evaluates eligibility without re-prompting, a declined
    /// consent stays declined, and an accepted consent stays accepted even
    /// while the lane is temporarily ineligible.
    pub fn update_observation(
        &mut self,
        egress_hash: Option<String>,
        master_hash: Option<String>,
        probe_ok: bool,
        throughput_kbps: f64,
        rtt_ms: f64,
        now_secs: u64,
    ) {
        self.egress_hash = egress_hash;
        self.master_hash = master_hash;
        self.probe_ok = probe_ok;
        self.throughput_kbps = throughput_kbps;
        self.rtt_ms = rtt_ms;
        self.last_heartbeat_secs = now_secs;
    }

    /// Record explicit consent acceptance.
    pub fn accept_consent(&mut self) {
        self.consent = ConsentState::Accepted;
    }

    /// Record explicit consent decline (remembered for the party).
    pub fn decline_consent(&mut self) {
        self.consent = ConsentState::Declined;
    }

    /// Revoke sharing immediately for this lane.
    pub fn revoke_consent(&mut self) {
        self.consent = ConsentState::Revoked;
    }

    /// Explicit pause: stop new relay work immediately.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Resume after an explicit guest pause.
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Latest recorded capability for a provider (by `checked_at_secs`).
    pub fn capability_for(&self, provider: ProviderKind) -> Option<&ProviderCapability> {
        self.capabilities
            .iter()
            .filter(|capability| capability.provider == provider)
            .max_by_key(|capability| capability.checked_at_secs)
    }

    /// Effective capability mode derived from the lane's capability entries.
    ///
    /// Browser mode is preferred over the helper when both are usable for any
    /// provider. An empty capability list reports `Unknown`; recorded but
    /// unusable capabilities report `Unavailable`.
    pub fn effective_mode(&self) -> CapabilityMode {
        if self.capabilities.is_empty() {
            return CapabilityMode::Unknown;
        }
        let browser = self
            .capabilities
            .iter()
            .any(|capability| capability.browser_eligible());
        if browser {
            return CapabilityMode::Browser;
        }
        let helper = self
            .capabilities
            .iter()
            .any(|capability| capability.helper_eligible());
        if helper {
            CapabilityMode::NativeHelper
        } else {
            CapabilityMode::Unavailable
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::DEFAULT_MIN_THROUGHPUT_KBPS;

    fn eligible_lane() -> LaneRecord {
        LaneRecord {
            device_id: "device-a".to_string(),
            family: RelayFamily::Ipv4,
            egress_hash: Some("egress-a".to_string()),
            master_hash: Some("master".to_string()),
            consent: ConsentState::Accepted,
            throughput_kbps: 1000.0,
            rtt_ms: 25.0,
            probe_ok: true,
            ..LaneRecord::default()
        }
    }

    fn capability(provider: ProviderKind, family: RelayFamily) -> ProviderCapability {
        ProviderCapability {
            provider,
            family,
            browser_ok: true,
            helper_ok: false,
            range_supported: true,
            cors_ok: true,
            probe_ok: true,
            throughput_kbps: 1000.0,
            rtt_ms: 25.0,
            checked_at_secs: 10,
        }
    }

    #[test]
    fn enum_serde_values_are_stable() {
        assert_eq!(
            serde_json::to_string(&ConsentState::None).expect("serialize"),
            "\"none\""
        );
        assert_eq!(
            serde_json::to_string(&ConsentState::Prompted).expect("serialize"),
            "\"prompted\""
        );
        assert_eq!(
            serde_json::to_string(&ConsentState::Accepted).expect("serialize"),
            "\"accepted\""
        );
        assert_eq!(
            serde_json::to_string(&ConsentState::Declined).expect("serialize"),
            "\"declined\""
        );
        assert_eq!(
            serde_json::to_string(&ConsentState::Revoked).expect("serialize"),
            "\"revoked\""
        );
        assert_eq!(
            serde_json::to_string(&ProviderKind::YouTube).expect("serialize"),
            "\"youtube\""
        );
        assert_eq!(
            serde_json::to_string(&ProviderKind::SoundCloud).expect("serialize"),
            "\"soundcloud\""
        );
        assert_eq!(
            serde_json::to_string(&CapabilityMode::Unknown).expect("serialize"),
            "\"unknown\""
        );
        assert_eq!(
            serde_json::to_string(&CapabilityMode::Browser).expect("serialize"),
            "\"browser\""
        );
        assert_eq!(
            serde_json::to_string(&CapabilityMode::NativeHelper).expect("serialize"),
            "\"native_helper\""
        );
        assert_eq!(
            serde_json::to_string(&CapabilityMode::Unavailable).expect("serialize"),
            "\"unavailable\""
        );
    }

    #[test]
    fn defaults_are_safe() {
        let capability = ProviderCapability::default();
        assert_eq!(capability.provider, ProviderKind::YouTube);
        assert_eq!(capability.family, RelayFamily::Ipv4);
        assert!(!capability.probe_ok);
        assert_eq!(capability.mode(), CapabilityMode::Unavailable);
        let lane = LaneRecord::default();
        assert_eq!(lane.consent, ConsentState::None);
        assert_eq!(lane.success_rate, 1.0);
        assert!(!lane.base_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
    }

    #[test]
    fn threshold_exactly_500_passes_and_499_99_fails() {
        let mut lane = eligible_lane();
        lane.throughput_kbps = 500.0;
        assert!(lane.base_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));

        lane.throughput_kbps = 499.99;
        assert!(!lane.base_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
    }

    #[test]
    fn same_or_missing_hashes_are_not_eligible() {
        let mut lane = eligible_lane();
        lane.egress_hash = Some("master".to_string());
        assert!(!lane.lane_hash_differs());
        assert!(!lane.base_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));

        lane.egress_hash = None;
        assert!(!lane.lane_hash_differs());
        lane.egress_hash = Some("egress-a".to_string());
        lane.master_hash = None;
        assert!(!lane.lane_hash_differs());

        lane.master_hash = Some(String::new());
        assert!(!lane.lane_hash_differs());
        lane.master_hash = Some("master".to_string());
        lane.egress_hash = Some(String::new());
        assert!(!lane.lane_hash_differs());
        lane.egress_hash = Some("egress-b".to_string());
        assert!(lane.lane_hash_differs());
    }

    #[test]
    fn prompt_requires_consent_none_and_active_requires_accepted() {
        let mut lane = eligible_lane();
        lane.consent = ConsentState::None;
        assert!(lane.base_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));

        lane.consent = ConsentState::Prompted;
        assert!(!lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));

        lane.accept_consent();
        assert_eq!(lane.consent, ConsentState::Accepted);
        assert!(lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(!lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
    }

    #[test]
    fn hash_change_under_accepted_keeps_consent_and_toggles_active() {
        let mut lane = eligible_lane();
        lane.consent = ConsentState::Accepted;
        assert!(lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));

        // Same egress as Master after an IP change: ineligible but still accepted.
        lane.update_observation(
            Some("master".to_string()),
            Some("master".to_string()),
            true,
            1200.0,
            20.0,
            50,
        );
        assert_eq!(lane.consent, ConsentState::Accepted);
        assert_eq!(lane.last_heartbeat_secs, 50);
        assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(!lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));

        // Different egress again: automatically resumes without re-consent.
        lane.update_observation(
            Some("egress-new".to_string()),
            Some("master".to_string()),
            true,
            900.0,
            30.0,
            60,
        );
        assert_eq!(lane.consent, ConsentState::Accepted);
        assert_eq!(lane.last_heartbeat_secs, 60);
        assert!(lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(!lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));

        // Low throughput under existing consent: active false, no prompt.
        lane.update_observation(
            Some("egress-new".to_string()),
            Some("master".to_string()),
            true,
            100.0,
            30.0,
            70,
        );
        assert_eq!(lane.consent, ConsentState::Accepted);
        assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(!lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
    }

    #[test]
    fn declined_is_remembered_across_ip_changes() {
        let mut lane = eligible_lane();
        lane.consent = ConsentState::None;
        lane.decline_consent();
        assert_eq!(lane.consent, ConsentState::Declined);

        lane.update_observation(
            Some("egress-after-ip-change".to_string()),
            Some("master".to_string()),
            true,
            5000.0,
            10.0,
            100,
        );
        assert_eq!(lane.consent, ConsentState::Declined);
        assert!(!lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(lane.base_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
    }

    #[test]
    fn none_observation_stays_none_and_prompt_eligible() {
        let mut lane = eligible_lane();
        lane.consent = ConsentState::None;
        lane.update_observation(
            Some("egress-new".to_string()),
            Some("master".to_string()),
            true,
            700.0,
            40.0,
            123,
        );
        assert_eq!(lane.consent, ConsentState::None);
        assert_eq!(lane.last_heartbeat_secs, 123);
        assert_eq!(lane.egress_hash.as_deref(), Some("egress-new"));
        assert!(lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
    }

    #[test]
    fn pause_hidden_metered_low_battery_and_probe_disable_immediately() {
        let mut lane = eligible_lane();
        lane.pause();
        assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        lane.resume();
        assert!(lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));

        for flag in ["hidden", "metered", "low_battery", "probe"] {
            let mut lane = eligible_lane();
            match flag {
                "hidden" => lane.hidden = true,
                "metered" => lane.metered = true,
                "low_battery" => lane.low_battery = true,
                _ => lane.probe_ok = false,
            }
            assert!(!lane.base_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
            assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
            assert!(!lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        }

        let mut lane = eligible_lane();
        lane.hidden = true;
        lane.metered = true;
        lane.low_battery = true;
        lane.paused = true;
        assert!(!lane.base_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        lane.hidden = false;
        lane.metered = false;
        lane.low_battery = false;
        lane.resume();
        assert!(lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
    }

    #[test]
    fn revoke_clears_active_and_prompt_eligibility() {
        let mut lane = eligible_lane();
        assert!(lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        lane.revoke_consent();
        assert_eq!(lane.consent, ConsentState::Revoked);
        assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
        assert!(!lane.prompt_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));

        lane.update_observation(
            Some("egress-other".to_string()),
            Some("master".to_string()),
            true,
            2000.0,
            15.0,
            200,
        );
        assert_eq!(lane.consent, ConsentState::Revoked);
        assert!(!lane.active_eligible(DEFAULT_MIN_THROUGHPUT_KBPS));
    }

    #[test]
    fn effective_mode_prefers_browser_then_helper() {
        let mut lane = eligible_lane();
        assert_eq!(lane.effective_mode(), CapabilityMode::Unknown);

        let mut failing = capability(ProviderKind::YouTube, RelayFamily::Ipv4);
        failing.probe_ok = false;
        lane.capabilities = vec![failing];
        assert_eq!(lane.effective_mode(), CapabilityMode::Unavailable);

        lane.capabilities = vec![capability(ProviderKind::YouTube, RelayFamily::Ipv4)];
        assert_eq!(lane.effective_mode(), CapabilityMode::Browser);

        let mut helper = capability(ProviderKind::SoundCloud, RelayFamily::Ipv4);
        helper.browser_ok = false;
        helper.helper_ok = true;
        lane.capabilities = vec![helper];
        assert_eq!(lane.effective_mode(), CapabilityMode::NativeHelper);

        let browser = capability(ProviderKind::YouTube, RelayFamily::Ipv4);
        let mut helper = capability(ProviderKind::SoundCloud, RelayFamily::Ipv4);
        helper.browser_ok = false;
        helper.helper_ok = true;
        lane.capabilities = vec![browser, helper];
        assert_eq!(lane.effective_mode(), CapabilityMode::Browser);
    }

    #[test]
    fn capability_lookup_uses_latest_observation() {
        let mut lane = eligible_lane();
        let old = capability(ProviderKind::YouTube, RelayFamily::Ipv4);
        let mut newer = capability(ProviderKind::YouTube, RelayFamily::Ipv4);
        newer.browser_ok = false;
        newer.helper_ok = true;
        newer.checked_at_secs = 20;
        lane.capabilities = vec![old, newer];
        let latest = lane
            .capability_for(ProviderKind::YouTube)
            .expect("capability exists");
        assert_eq!(latest.checked_at_secs, 20);
        assert_eq!(latest.mode(), CapabilityMode::NativeHelper);
        assert!(lane.capability_for(ProviderKind::SoundCloud).is_none());
    }
}
