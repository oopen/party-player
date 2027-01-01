//! Deterministic relay lane selection, quotas, scoring and provider budgets.
//!
//! Hard filters run before scoring: consent/eligibility/throughput via
//! [`LaneRecord::active_eligible`], per-provider capability probes, provider
//! circuit-breaker cooldown/concurrency, and shared per-device and global
//! quotas. Eligible relay lanes are ranked deterministically and always come
//! before [`RouteChoice::Master`] in a fallback plan.

use std::collections::BTreeMap;
use std::fmt;

use crate::hash::RelayFamily;
use crate::model::{CapabilityMode, LaneRecord, ProviderKind};

/// Shared per-device quota limits and usage across IPv4 and IPv6 lanes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeviceQuota {
    pub max_bytes: u64,
    pub used_bytes: u64,
    pub max_concurrency: u32,
    pub active_jobs: u32,
    pub rate_kbps: f64,
}

impl DeviceQuota {
    /// Unlimited quota used when a device has no explicit configuration.
    pub const fn unlimited() -> Self {
        Self {
            max_bytes: u64::MAX,
            used_bytes: 0,
            max_concurrency: u32::MAX,
            active_jobs: 0,
            rate_kbps: f64::INFINITY,
        }
    }

    /// Create a fresh quota with no bytes or jobs used yet.
    pub fn new(max_bytes: u64, max_concurrency: u32, rate_kbps: f64) -> Self {
        Self {
            max_bytes,
            used_bytes: 0,
            max_concurrency,
            active_jobs: 0,
            rate_kbps,
        }
    }

    pub fn remaining_bytes(&self) -> u64 {
        self.max_bytes.saturating_sub(self.used_bytes)
    }

    pub fn remaining_concurrency(&self) -> u32 {
        self.max_concurrency.saturating_sub(self.active_jobs)
    }

    /// Whether the device can accept new relay work.
    pub fn has_capacity(&self) -> bool {
        self.used_bytes < self.max_bytes && self.active_jobs < self.max_concurrency
    }

    /// Whether a job needing `bytes` could start within this quota.
    pub fn can_start(&self, bytes: u64) -> bool {
        self.has_capacity() && bytes <= self.remaining_bytes()
    }

    /// Increment active jobs if concurrency and byte quota permit new work.
    pub fn try_start_job(&mut self) -> Result<(), QuotaError> {
        if self.active_jobs >= self.max_concurrency {
            return Err(QuotaError::ConcurrencyExceeded);
        }
        if self.used_bytes >= self.max_bytes {
            return Err(QuotaError::BytesExceeded);
        }
        self.active_jobs += 1;
        Ok(())
    }

    /// Release one active job slot.
    pub fn finish_job(&mut self) {
        self.active_jobs = self.active_jobs.saturating_sub(1);
    }

    /// Account relayed bytes, rejecting accounting that would exceed the cap.
    pub fn record_bytes(&mut self, bytes: u64) -> Result<(), QuotaError> {
        let next = self
            .used_bytes
            .checked_add(bytes)
            .ok_or(QuotaError::BytesExceeded)?;
        if next > self.max_bytes {
            return Err(QuotaError::BytesExceeded);
        }
        self.used_bytes = next;
        Ok(())
    }
}

impl Default for DeviceQuota {
    fn default() -> Self {
        Self::unlimited()
    }
}

/// Quota map keyed by device id so IPv4/IPv6 lanes share one budget.
pub type DeviceQuotaMap = BTreeMap<String, DeviceQuota>;

/// Quota accounting failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaError {
    BytesExceeded,
    ConcurrencyExceeded,
}

impl fmt::Display for QuotaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BytesExceeded => f.write_str("device relay byte quota exceeded"),
            Self::ConcurrencyExceeded => f.write_str("device relay concurrency quota exceeded"),
        }
    }
}

impl std::error::Error for QuotaError {}

/// Host-configured global relay caps across all devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalCaps {
    pub max_bytes: u64,
    pub used_bytes: u64,
    pub max_concurrency: u32,
    pub active_jobs: u32,
}

impl GlobalCaps {
    pub const fn unlimited() -> Self {
        Self {
            max_bytes: u64::MAX,
            used_bytes: 0,
            max_concurrency: u32::MAX,
            active_jobs: 0,
        }
    }

    pub fn has_capacity(&self) -> bool {
        self.used_bytes < self.max_bytes && self.active_jobs < self.max_concurrency
    }

    pub fn remaining_bytes(&self) -> u64 {
        self.max_bytes.saturating_sub(self.used_bytes)
    }

    pub fn remaining_concurrency(&self) -> u32 {
        self.max_concurrency.saturating_sub(self.active_jobs)
    }
}

impl Default for GlobalCaps {
    fn default() -> Self {
        Self::unlimited()
    }
}

/// Base exponential backoff for provider 429/403 failures.
pub const BASE_BACKOFF_SECS: u64 = 5;

/// Maximum exponential backoff (an explicit `Retry-After` is still honored).
pub const MAX_BACKOFF_SECS: u64 = 300;

/// Per-provider circuit breaker, concurrency and retry-after state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderBudget {
    pub provider: ProviderKind,
    pub active: u32,
    pub max_concurrency: u32,
    pub cooldown_until_secs: u64,
    pub retry_after_secs: u64,
    pub failures: u32,
}

impl ProviderBudget {
    pub fn new(provider: ProviderKind, max_concurrency: u32) -> Self {
        Self {
            provider,
            active: 0,
            max_concurrency,
            cooldown_until_secs: 0,
            retry_after_secs: 0,
            failures: 0,
        }
    }

    /// Whether the breaker permits an attempt at `now_secs`.
    ///
    /// Once the cooldown has elapsed the breaker becomes half-open/available;
    /// a success resets failures, while a repeated failure backs off further.
    pub fn allow(&self, now_secs: u64) -> bool {
        now_secs >= self.cooldown_until_secs
    }

    /// Whether the provider has a free concurrency slot.
    pub fn has_capacity(&self) -> bool {
        self.active < self.max_concurrency
    }

    pub fn cooldown_remaining(&self, now_secs: u64) -> u64 {
        self.cooldown_until_secs.saturating_sub(now_secs)
    }

    /// Record a provider 429, honoring `Retry-After` at least as long as the
    /// exponential backoff for the accumulated failure count.
    pub fn record_429(&mut self, now_secs: u64, retry_after_secs: u64) {
        self.failures = self.failures.saturating_add(1);
        self.retry_after_secs = retry_after_secs;
        let delay = retry_after_secs.max(backoff_for_failures(self.failures));
        self.cooldown_until_secs = now_secs.saturating_add(delay);
    }

    /// Record a provider 403 with exponential backoff cooldown.
    pub fn record_403(&mut self, now_secs: u64) {
        self.failures = self.failures.saturating_add(1);
        self.retry_after_secs = 0;
        let delay = backoff_for_failures(self.failures);
        self.cooldown_until_secs = now_secs.saturating_add(delay);
    }

    /// Record a successful request and close the breaker.
    pub fn record_success(&mut self) {
        self.failures = 0;
        self.retry_after_secs = 0;
        self.cooldown_until_secs = 0;
    }
}

fn backoff_for_failures(failures: u32) -> u64 {
    let exponent = failures.saturating_sub(1).min(6);
    BASE_BACKOFF_SECS
        .saturating_mul(1_u64 << exponent)
        .min(MAX_BACKOFF_SECS)
}

/// One eligible relay lane chosen for a job.
#[derive(Debug, Clone, PartialEq)]
pub struct RelaySelection {
    pub device_id: String,
    pub family: RelayFamily,
    pub provider: ProviderKind,
    pub mode: CapabilityMode,
    pub score: f64,
}

impl RelaySelection {
    /// Convert to the route plan entry for this candidate.
    pub fn route_choice(&self) -> RouteChoice {
        RouteChoice::Relay {
            device_id: self.device_id.clone(),
            family: self.family,
        }
    }
}

/// Routing decision: a specific relay lane or falling back to the Master.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteChoice {
    Relay {
        device_id: String,
        family: RelayFamily,
    },
    Master,
}

/// Deterministic lane score incorporating success, throughput, RTT, quota,
/// load, capability mode and failure history.
pub fn score_lane(lane: &LaneRecord, quota: &DeviceQuota, mode: CapabilityMode) -> f64 {
    let success = if lane.success_rate.is_finite() {
        lane.success_rate.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut throughput = if lane.ewma_throughput_kbps.is_finite() && lane.ewma_throughput_kbps > 0.0
    {
        lane.ewma_throughput_kbps
    } else if lane.throughput_kbps.is_finite() {
        lane.throughput_kbps.max(0.0)
    } else {
        0.0
    };
    if quota.rate_kbps.is_finite() && quota.rate_kbps > 0.0 {
        throughput = throughput.min(quota.rate_kbps);
    }
    let throughput_score = (throughput.min(20_000.0) / 20_000.0) * 25.0;

    let rtt = if lane.ewma_rtt_ms.is_finite() && lane.ewma_rtt_ms > 0.0 {
        lane.ewma_rtt_ms
    } else if lane.rtt_ms.is_finite() && lane.rtt_ms > 0.0 {
        lane.rtt_ms
    } else {
        500.0
    };
    let rtt_score = 10.0 / (1.0 + rtt / 100.0);

    let quota_ratio = if quota.max_bytes == u64::MAX {
        1.0
    } else if quota.max_bytes == 0 {
        0.0
    } else {
        (quota.remaining_bytes() as f64 / quota.max_bytes as f64).clamp(0.0, 1.0)
    };
    // Shared quota load penalizes both family lanes of a busy device, which
    // spreads parallel work across devices/lanes without needing global state.
    let active_load = lane.active_jobs.max(quota.active_jobs) as f64;
    let load_penalty = active_load * 15.0;
    let failures_penalty = (lane.failures as f64).min(10.0) * 1.5;
    let mode_bonus = match mode {
        CapabilityMode::Browser => 5.0,
        CapabilityMode::NativeHelper => 2.0,
        _ => 0.0,
    };

    let score = success * 30.0 + throughput_score + rtt_score + quota_ratio * 10.0 - load_penalty
        + mode_bonus
        - failures_penalty;
    if score.is_finite() {
        score
    } else {
        f64::NEG_INFINITY
    }
}

/// Rank all eligible relay lanes for a provider.
pub fn rank_candidates(
    lanes: &[LaneRecord],
    quotas: &DeviceQuotaMap,
    provider: ProviderKind,
    min_kbps: f64,
    now_secs: u64,
    budgets: &[ProviderBudget],
) -> Vec<RelaySelection> {
    rank_candidates_with_caps(
        lanes,
        quotas,
        &GlobalCaps::unlimited(),
        provider,
        min_kbps,
        now_secs,
        budgets,
    )
}

/// Rank eligible relay lanes while also applying global host caps.
pub fn rank_candidates_with_caps(
    lanes: &[LaneRecord],
    quotas: &DeviceQuotaMap,
    global: &GlobalCaps,
    provider: ProviderKind,
    min_kbps: f64,
    now_secs: u64,
    budgets: &[ProviderBudget],
) -> Vec<RelaySelection> {
    let mut candidates: Vec<RelaySelection> = lanes
        .iter()
        .filter_map(|lane| {
            candidate_for_lane(lane, provider, min_kbps, now_secs, quotas, budgets, global)
        })
        .collect();
    candidates.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.device_id.cmp(&right.device_id))
            .then_with(|| left.family.cmp(&right.family))
            .then_with(|| mode_rank(left.mode).cmp(&mode_rank(right.mode)))
    });
    candidates
}

/// Select the single best eligible relay lane, or `None` for Master fallback.
pub fn select_candidate(
    lanes: &[LaneRecord],
    quotas: &DeviceQuotaMap,
    provider: ProviderKind,
    min_kbps: f64,
    now_secs: u64,
    budgets: &[ProviderBudget],
) -> Option<RelaySelection> {
    select_candidate_with_caps(
        lanes,
        quotas,
        &GlobalCaps::unlimited(),
        provider,
        min_kbps,
        now_secs,
        budgets,
    )
}

/// Select the best eligible relay lane while applying global host caps.
pub fn select_candidate_with_caps(
    lanes: &[LaneRecord],
    quotas: &DeviceQuotaMap,
    global: &GlobalCaps,
    provider: ProviderKind,
    min_kbps: f64,
    now_secs: u64,
    budgets: &[ProviderBudget],
) -> Option<RelaySelection> {
    rank_candidates_with_caps(lanes, quotas, global, provider, min_kbps, now_secs, budgets)
        .into_iter()
        .next()
}

/// Ordered relay fallback plan ending in [`RouteChoice::Master`].
pub fn fallback_plan(
    lanes: &[LaneRecord],
    quotas: &DeviceQuotaMap,
    provider: ProviderKind,
    min_kbps: f64,
    now_secs: u64,
    budgets: &[ProviderBudget],
) -> Vec<RouteChoice> {
    fallback_plan_with_caps(
        lanes,
        quotas,
        &GlobalCaps::unlimited(),
        provider,
        min_kbps,
        now_secs,
        budgets,
    )
}

/// Ordered relay fallback plan with global caps, ending in Master.
pub fn fallback_plan_with_caps(
    lanes: &[LaneRecord],
    quotas: &DeviceQuotaMap,
    global: &GlobalCaps,
    provider: ProviderKind,
    min_kbps: f64,
    now_secs: u64,
    budgets: &[ProviderBudget],
) -> Vec<RouteChoice> {
    let mut plan: Vec<RouteChoice> =
        rank_candidates_with_caps(lanes, quotas, global, provider, min_kbps, now_secs, budgets)
            .into_iter()
            .map(|selection| selection.route_choice())
            .collect();
    plan.push(RouteChoice::Master);
    plan
}

fn candidate_for_lane(
    lane: &LaneRecord,
    provider: ProviderKind,
    min_kbps: f64,
    now_secs: u64,
    quotas: &DeviceQuotaMap,
    budgets: &[ProviderBudget],
    global: &GlobalCaps,
) -> Option<RelaySelection> {
    if !global.has_capacity() || !lane.active_eligible(min_kbps) {
        return None;
    }
    let capability = lane.capability_for(provider)?;
    if capability.family != lane.family || !capability.probe_ok {
        return None;
    }
    let mode = if capability.browser_ok {
        CapabilityMode::Browser
    } else if capability.helper_ok {
        CapabilityMode::NativeHelper
    } else {
        return None;
    };
    if budgets.iter().any(|budget| {
        budget.provider == provider && (!budget.allow(now_secs) || !budget.has_capacity())
    }) {
        return None;
    }
    let quota = quotas.get(&lane.device_id).copied().unwrap_or_default();
    if !quota.has_capacity() {
        return None;
    }
    Some(RelaySelection {
        device_id: lane.device_id.clone(),
        family: lane.family,
        provider,
        mode,
        score: score_lane(lane, &quota, mode),
    })
}

fn mode_rank(mode: CapabilityMode) -> u8 {
    match mode {
        CapabilityMode::Browser => 0,
        CapabilityMode::NativeHelper => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::DEFAULT_MIN_THROUGHPUT_KBPS;
    use crate::model::{ConsentState, ProviderCapability};

    const MIN_KBPS: f64 = DEFAULT_MIN_THROUGHPUT_KBPS;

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
            rtt_ms: 40.0,
            checked_at_secs: 100,
        }
    }

    fn lane(device_id: &str, family: RelayFamily, throughput_kbps: f64) -> LaneRecord {
        LaneRecord {
            device_id: device_id.to_string(),
            family,
            egress_hash: Some(format!("egress-{device_id}-{}", family.as_str())),
            master_hash: Some("master-hash".to_string()),
            consent: ConsentState::Accepted,
            throughput_kbps,
            rtt_ms: 40.0,
            probe_ok: true,
            capabilities: vec![capability(ProviderKind::YouTube, family)],
            success_rate: 1.0,
            ewma_throughput_kbps: throughput_kbps,
            ewma_rtt_ms: 40.0,
            last_heartbeat_secs: 100,
            ..LaneRecord::default()
        }
    }

    #[test]
    fn eligible_relay_is_preferred_over_master() {
        let lanes = vec![lane("device-a", RelayFamily::Ipv4, 1000.0)];
        let quotas = DeviceQuotaMap::new();
        let selection =
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[])
                .expect("eligible relay");
        assert_eq!(selection.device_id, "device-a");
        assert_eq!(selection.family, RelayFamily::Ipv4);
        assert_eq!(selection.provider, ProviderKind::YouTube);
        assert_eq!(selection.mode, CapabilityMode::Browser);
        assert!(selection.score.is_finite());

        let plan = fallback_plan(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]);
        assert_eq!(
            plan,
            vec![
                RouteChoice::Relay {
                    device_id: "device-a".to_string(),
                    family: RelayFamily::Ipv4,
                },
                RouteChoice::Master,
            ]
        );

        let no_lanes: Vec<LaneRecord> = Vec::new();
        assert!(
            select_candidate(
                &no_lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            )
            .is_none()
        );
        assert_eq!(
            fallback_plan(
                &no_lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            ),
            vec![RouteChoice::Master]
        );
    }

    #[test]
    fn ineligible_lanes_are_excluded() {
        let base = lane("device-a", RelayFamily::Ipv4, 1000.0);
        let quotas = DeviceQuotaMap::new();

        let mut cases = Vec::new();
        let mut same_hash = base.clone();
        same_hash.egress_hash = same_hash.master_hash.clone();
        cases.push(("same hash", same_hash));

        let mut no_consent = base.clone();
        no_consent.consent = ConsentState::None;
        cases.push(("consent none", no_consent));

        let mut prompted = base.clone();
        prompted.consent = ConsentState::Prompted;
        cases.push(("prompted", prompted));

        let mut declined = base.clone();
        declined.consent = ConsentState::Declined;
        cases.push(("declined", declined));

        let mut revoked = base.clone();
        revoked.consent = ConsentState::Revoked;
        cases.push(("revoked", revoked));

        let mut slow = base.clone();
        slow.throughput_kbps = 499.99;
        cases.push(("below 500", slow));

        let mut probe_failed = base.clone();
        probe_failed.probe_ok = false;
        cases.push(("probe failed", probe_failed));

        let mut hidden = base.clone();
        hidden.hidden = true;
        cases.push(("hidden", hidden));

        let mut paused = base.clone();
        paused.paused = true;
        cases.push(("paused", paused));

        let mut metered = base.clone();
        metered.metered = true;
        cases.push(("metered", metered));

        let mut low_battery = base.clone();
        low_battery.low_battery = true;
        cases.push(("low battery", low_battery));

        let mut no_capabilities = base.clone();
        no_capabilities.capabilities.clear();
        cases.push(("no capabilities", no_capabilities));

        let mut no_mode = base.clone();
        let mut unusable = capability(ProviderKind::YouTube, RelayFamily::Ipv4);
        unusable.browser_ok = false;
        unusable.helper_ok = false;
        no_mode.capabilities = vec![unusable];
        cases.push(("no usable mode", no_mode));

        let mut wrong_family = base.clone();
        wrong_family.capabilities = vec![capability(ProviderKind::YouTube, RelayFamily::Ipv6)];
        cases.push(("wrong capability family", wrong_family));

        let mut failed_capability = base.clone();
        failed_capability.capabilities[0].probe_ok = false;
        cases.push(("failed capability", failed_capability));

        let mut wrong_provider = base.clone();
        wrong_provider.capabilities[0].provider = ProviderKind::SoundCloud;
        cases.push(("wrong provider", wrong_provider));

        for (label, case) in cases {
            assert!(
                select_candidate(
                    std::slice::from_ref(&case),
                    &quotas,
                    ProviderKind::YouTube,
                    MIN_KBPS,
                    100,
                    &[]
                )
                .is_none(),
                "expected exclusion for {label}"
            );
        }

        let mut exact = base.clone();
        exact.throughput_kbps = 500.0;
        assert!(
            select_candidate(
                std::slice::from_ref(&exact),
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            )
            .is_some()
        );

        // Custom threshold is respected.
        let mut under_custom = base.clone();
        under_custom.throughput_kbps = 999.9;
        assert!(
            select_candidate(
                std::slice::from_ref(&under_custom),
                &quotas,
                ProviderKind::YouTube,
                1000.0,
                100,
                &[]
            )
            .is_none()
        );
        assert!(
            select_candidate(
                std::slice::from_ref(&exact),
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            )
            .is_some()
        );
    }

    #[test]
    fn ipv4_and_ipv6_lanes_share_one_device_quota() {
        let lanes = vec![
            lane("device-a", RelayFamily::Ipv6, 1500.0),
            lane("device-a", RelayFamily::Ipv4, 2000.0),
        ];
        let mut quotas = DeviceQuotaMap::new();
        let best = select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[])
            .expect("eligible lane");
        assert_eq!(best.family, RelayFamily::Ipv4);
        assert_eq!(
            fallback_plan(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).len(),
            3
        );

        quotas.insert("device-a".to_string(), DeviceQuota::new(10_000, 1, 5000.0));
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_some()
        );
        quotas
            .get_mut("device-a")
            .expect("quota exists")
            .try_start_job()
            .expect("start job");
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_none()
        );
        assert_eq!(
            fallback_plan(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]),
            vec![RouteChoice::Master]
        );

        quotas.insert(
            "device-a".to_string(),
            DeviceQuota {
                max_bytes: 1000,
                used_bytes: 1000,
                max_concurrency: 4,
                active_jobs: 0,
                rate_kbps: 5000.0,
            },
        );
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_none()
        );

        let mut quota = DeviceQuota::new(1000, 1, 5000.0);
        assert!(quota.has_capacity());
        assert!(quota.can_start(1000));
        assert!(!quota.can_start(1001));
        quota.try_start_job().expect("first job");
        assert!(matches!(
            quota.try_start_job(),
            Err(QuotaError::ConcurrencyExceeded)
        ));
        quota.record_bytes(600).expect("within byte quota");
        assert_eq!(quota.remaining_bytes(), 400);
        quota.finish_job();
        assert_eq!(quota.remaining_concurrency(), 1);
        quota.try_start_job().expect("slot released");
        assert!(matches!(
            quota.record_bytes(401),
            Err(QuotaError::BytesExceeded)
        ));
        assert_eq!(quota.used_bytes, 600);
        quota.record_bytes(400).expect("exact byte quota");
        assert_eq!(quota.remaining_bytes(), 0);
        assert!(!quota.has_capacity());
        assert!(!quota.can_start(0));
        assert!(quota.record_bytes(0).is_ok());

        let mut zero_concurrency = DeviceQuota::new(100, 0, 0.0);
        assert!(matches!(
            zero_concurrency.try_start_job(),
            Err(QuotaError::ConcurrencyExceeded)
        ));
        let mut zero_bytes = DeviceQuota::new(0, 2, 0.0);
        assert!(matches!(
            zero_bytes.try_start_job(),
            Err(QuotaError::BytesExceeded)
        ));
    }

    #[test]
    fn provider_budget_429_403_cooldown_and_recovery() {
        let mut budget = ProviderBudget::new(ProviderKind::YouTube, 2);
        assert!(budget.allow(0));
        assert_eq!(budget.cooldown_remaining(0), 0);
        assert!(budget.has_capacity());

        budget.record_429(100, 30);
        assert_eq!(budget.failures, 1);
        assert_eq!(budget.retry_after_secs, 30);
        assert_eq!(budget.cooldown_until_secs, 130);
        assert_eq!(budget.cooldown_remaining(100), 30);
        assert!(!budget.allow(129));
        assert!(budget.allow(130));

        // Without Retry-After the exponential backoff grows with failures.
        budget.record_429(130, 0);
        assert_eq!(budget.failures, 2);
        assert_eq!(budget.retry_after_secs, 0);
        assert_eq!(budget.cooldown_until_secs, 140);
        assert!(!budget.allow(139));
        assert!(budget.allow(140));

        budget.record_403(140);
        assert_eq!(budget.failures, 3);
        assert_eq!(budget.cooldown_until_secs, 160);
        assert!(!budget.allow(159));
        assert!(budget.allow(160));

        budget.record_success();
        assert_eq!(budget.failures, 0);
        assert_eq!(budget.retry_after_secs, 0);
        assert_eq!(budget.cooldown_until_secs, 0);
        assert!(budget.allow(0));

        budget.record_403(10);
        assert_eq!(budget.failures, 1);
        assert_eq!(budget.cooldown_until_secs, 15);

        let lanes = vec![lane("device-a", RelayFamily::Ipv4, 1000.0)];
        let quotas = DeviceQuotaMap::new();
        let mut budgets = vec![ProviderBudget::new(ProviderKind::YouTube, 4)];
        budgets[0].record_429(100, 30);
        assert!(
            select_candidate(
                &lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                129,
                &budgets
            )
            .is_none()
        );
        assert_eq!(
            fallback_plan(
                &lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                129,
                &budgets
            ),
            vec![RouteChoice::Master]
        );
        assert!(
            select_candidate(
                &lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                130,
                &budgets
            )
            .is_some()
        );

        budgets[0].record_success();
        budgets[0].record_403(200);
        assert!(
            select_candidate(
                &lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                204,
                &budgets
            )
            .is_none()
        );
        assert!(
            select_candidate(
                &lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                205,
                &budgets
            )
            .is_some()
        );

        let mut busy_budget = ProviderBudget::new(ProviderKind::YouTube, 1);
        busy_budget.active = 1;
        assert!(
            select_candidate(
                &lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                300,
                &[busy_budget.clone()]
            )
            .is_none()
        );
        busy_budget.active = 0;
        assert!(
            select_candidate(
                &lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                300,
                &[busy_budget]
            )
            .is_some()
        );

        // A cooldown for another provider does not block this provider.
        let mut other_provider = ProviderBudget::new(ProviderKind::SoundCloud, 4);
        other_provider.record_403(100);
        assert!(
            select_candidate(
                &lanes,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[other_provider]
            )
            .is_some()
        );
    }

    #[test]
    fn fallback_plan_sorts_by_score_then_deterministic_ties() {
        let quotas = DeviceQuotaMap::new();

        let ties = vec![
            lane("device-b", RelayFamily::Ipv4, 900.0),
            lane("device-a", RelayFamily::Ipv4, 900.0),
        ];
        assert_eq!(
            fallback_plan(&ties, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]),
            vec![
                RouteChoice::Relay {
                    device_id: "device-a".to_string(),
                    family: RelayFamily::Ipv4,
                },
                RouteChoice::Relay {
                    device_id: "device-b".to_string(),
                    family: RelayFamily::Ipv4,
                },
                RouteChoice::Master,
            ]
        );

        let same_device = vec![
            lane("device-a", RelayFamily::Ipv6, 900.0),
            lane("device-a", RelayFamily::Ipv4, 900.0),
        ];
        assert_eq!(
            fallback_plan(
                &same_device,
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            ),
            vec![
                RouteChoice::Relay {
                    device_id: "device-a".to_string(),
                    family: RelayFamily::Ipv4,
                },
                RouteChoice::Relay {
                    device_id: "device-a".to_string(),
                    family: RelayFamily::Ipv6,
                },
                RouteChoice::Master,
            ]
        );

        let fast = lane("fast", RelayFamily::Ipv4, 3000.0);
        let mut slow = lane("slow", RelayFamily::Ipv4, 600.0);
        slow.success_rate = 0.5;
        slow.rtt_ms = 120.0;
        slow.ewma_rtt_ms = 120.0;
        slow.ewma_throughput_kbps = 600.0;
        assert!(
            score_lane(&fast, &DeviceQuota::unlimited(), CapabilityMode::Browser)
                > score_lane(&slow, &DeviceQuota::unlimited(), CapabilityMode::Browser)
        );
        let plan = fallback_plan(
            &[slow.clone(), fast.clone()],
            &quotas,
            ProviderKind::YouTube,
            MIN_KBPS,
            100,
            &[],
        );
        assert_eq!(
            plan,
            vec![
                RouteChoice::Relay {
                    device_id: "fast".to_string(),
                    family: RelayFamily::Ipv4,
                },
                RouteChoice::Relay {
                    device_id: "slow".to_string(),
                    family: RelayFamily::Ipv4,
                },
                RouteChoice::Master,
            ]
        );

        // Excluding the preferred lane falls back to the second lane, then Master.
        let mut quotas_with_fast_exhausted = DeviceQuotaMap::new();
        quotas_with_fast_exhausted.insert(
            "fast".to_string(),
            DeviceQuota {
                max_bytes: 1000,
                used_bytes: 1000,
                max_concurrency: 4,
                active_jobs: 0,
                rate_kbps: 5000.0,
            },
        );
        assert_eq!(
            fallback_plan(
                &[slow.clone(), fast.clone()],
                &quotas_with_fast_exhausted,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            ),
            vec![
                RouteChoice::Relay {
                    device_id: "slow".to_string(),
                    family: RelayFamily::Ipv4,
                },
                RouteChoice::Master,
            ]
        );

        let mut all_exhausted = quotas_with_fast_exhausted;
        all_exhausted.insert("slow".to_string(), DeviceQuota::new(1000, 4, 5000.0));
        all_exhausted
            .get_mut("slow")
            .expect("slow quota")
            .record_bytes(1000)
            .expect("fill quota");
        assert_eq!(
            fallback_plan(
                &[slow, fast],
                &all_exhausted,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            ),
            vec![RouteChoice::Master]
        );
    }

    #[test]
    fn score_reflects_load_mode_quota_and_failures() {
        let base = lane("device-a", RelayFamily::Ipv4, 2000.0);
        let unlimited = DeviceQuota::unlimited();
        let base_score = score_lane(&base, &unlimited, CapabilityMode::Browser);
        assert!(base_score.is_finite());

        let mut loaded = base.clone();
        loaded.active_jobs = 2;
        assert!(score_lane(&loaded, &unlimited, CapabilityMode::Browser) < base_score);

        let mut failed = base.clone();
        failed.failures = 4;
        assert!(score_lane(&failed, &unlimited, CapabilityMode::Browser) < base_score);

        let mut busy_device_quota = DeviceQuota::unlimited();
        busy_device_quota.active_jobs = 2;
        assert!(score_lane(&base, &busy_device_quota, CapabilityMode::Browser) < base_score);

        assert!(
            score_lane(&base, &unlimited, CapabilityMode::Browser)
                > score_lane(&base, &unlimited, CapabilityMode::NativeHelper)
        );
        assert!(
            score_lane(&base, &unlimited, CapabilityMode::NativeHelper)
                > score_lane(&base, &unlimited, CapabilityMode::Unavailable)
        );

        let mut capped_quota = DeviceQuota::new(10_000, 2, 600.0);
        capped_quota.used_bytes = 1000;
        assert!(
            score_lane(&base, &capped_quota, CapabilityMode::Browser)
                < score_lane(&base, &unlimited, CapabilityMode::Browser)
        );

        let nan_lane = LaneRecord {
            success_rate: f64::NAN,
            throughput_kbps: f64::NAN,
            ewma_throughput_kbps: f64::NAN,
            rtt_ms: f64::NAN,
            ewma_rtt_ms: f64::NAN,
            ..base
        };
        assert!(score_lane(&nan_lane, &unlimited, CapabilityMode::Browser).is_finite());
    }

    #[test]
    fn helper_mode_and_latest_capability_selection() {
        let quotas = DeviceQuotaMap::new();
        let mut helper_lane = lane("helper", RelayFamily::Ipv4, 1000.0);
        let mut helper_cap = capability(ProviderKind::YouTube, RelayFamily::Ipv4);
        helper_cap.browser_ok = false;
        helper_cap.helper_ok = true;
        helper_lane.capabilities = vec![helper_cap];
        let selection = select_candidate(
            std::slice::from_ref(&helper_lane),
            &quotas,
            ProviderKind::YouTube,
            MIN_KBPS,
            100,
            &[],
        )
        .expect("helper lane eligible");
        assert_eq!(selection.mode, CapabilityMode::NativeHelper);

        let mut latest_failed = helper_lane.clone();
        let mut newer = capability(ProviderKind::YouTube, RelayFamily::Ipv4);
        newer.probe_ok = false;
        newer.checked_at_secs = 200;
        latest_failed.capabilities.push(newer);
        assert!(
            select_candidate(
                std::slice::from_ref(&latest_failed),
                &quotas,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            )
            .is_none()
        );

        let mut older_browser = helper_lane.clone();
        let old_browser = capability(ProviderKind::YouTube, RelayFamily::Ipv4);
        older_browser.capabilities = vec![old_browser];
        older_browser
            .capabilities
            .push(capability(ProviderKind::YouTube, RelayFamily::Ipv4));
        let selection = select_candidate(
            std::slice::from_ref(&older_browser),
            &quotas,
            ProviderKind::YouTube,
            MIN_KBPS,
            100,
            &[],
        )
        .expect("browser lane eligible");
        assert_eq!(selection.mode, CapabilityMode::Browser);
    }

    #[test]
    fn global_caps_filter_and_fallback_to_master() {
        let lanes = vec![lane("device-a", RelayFamily::Ipv4, 1000.0)];
        let quotas = DeviceQuotaMap::new();
        assert!(
            select_candidate_with_caps(
                &lanes,
                &quotas,
                &GlobalCaps::unlimited(),
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            )
            .is_some()
        );

        let bytes_full = GlobalCaps {
            max_bytes: 1000,
            used_bytes: 1000,
            max_concurrency: 4,
            active_jobs: 0,
        };
        assert!(!bytes_full.has_capacity());
        assert!(
            select_candidate_with_caps(
                &lanes,
                &quotas,
                &bytes_full,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            )
            .is_none()
        );
        assert_eq!(
            fallback_plan_with_caps(
                &lanes,
                &quotas,
                &bytes_full,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            ),
            vec![RouteChoice::Master]
        );

        let jobs_full = GlobalCaps {
            max_bytes: 1000,
            used_bytes: 0,
            max_concurrency: 1,
            active_jobs: 1,
        };
        assert!(
            select_candidate_with_caps(
                &lanes,
                &quotas,
                &jobs_full,
                ProviderKind::YouTube,
                MIN_KBPS,
                100,
                &[]
            )
            .is_none()
        );
        let cap = GlobalCaps {
            max_bytes: 1000,
            used_bytes: 999,
            max_concurrency: 1,
            active_jobs: 0,
        };
        assert!(cap.has_capacity());
        assert_eq!(cap.remaining_bytes(), 1);
        assert_eq!(cap.remaining_concurrency(), 1);
        assert_eq!(GlobalCaps::default(), GlobalCaps::unlimited());
    }

    #[test]
    fn pause_hidden_and_revoke_disable_immediately() {
        let quotas = DeviceQuotaMap::new();
        let mut lanes = vec![lane("device-a", RelayFamily::Ipv4, 1000.0)];
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_some()
        );

        lanes[0].pause();
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_none()
        );
        lanes[0].resume();
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_some()
        );

        lanes[0].hidden = true;
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_none()
        );
        lanes[0].hidden = false;

        lanes[0].metered = true;
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_none()
        );
        lanes[0].metered = false;

        lanes[0].low_battery = true;
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_none()
        );
        lanes[0].low_battery = false;

        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_some()
        );
        lanes[0].revoke_consent();
        assert!(
            select_candidate(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]).is_none()
        );
        assert_eq!(
            fallback_plan(&lanes, &quotas, ProviderKind::YouTube, MIN_KBPS, 100, &[]),
            vec![RouteChoice::Master]
        );
    }

    #[test]
    fn quota_error_display_and_device_quota_default() {
        let quota = DeviceQuota::default();
        assert_eq!(quota, DeviceQuota::unlimited());
        assert!(quota.has_capacity());
        assert_eq!(quota.remaining_bytes(), u64::MAX);
        assert_eq!(quota.remaining_concurrency(), u32::MAX);
        assert!(QuotaError::BytesExceeded.to_string().contains("byte"));
        assert!(
            QuotaError::ConcurrencyExceeded
                .to_string()
                .contains("concurrency")
        );
    }
}
