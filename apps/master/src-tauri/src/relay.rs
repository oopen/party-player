//! Master-side relay state and privacy-preserving egress detection.
//!
//! Raw IP addresses and salted egress hashes are kept in memory only. They are
//! never logged, persisted, or exposed through the serializable DTOs in this
//! module. The JSON DTOs intentionally contain no IP or hash fields.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use party_relay::{
    ChunkEnvelope, ConsentState, DEFAULT_CHUNK_SIZE, DEFAULT_MIN_THROUGHPUT_KBPS, JobVerifier,
    ProviderKind, RelayFamily, RelayJob, SignedRelayJob, canonicalize_ip, generate_party_salt_hex,
    host_egress_hash, validate_chunk, validate_job,
};
use party_server::{
    GuestRelayConfig, GuestRelayLaneReport, RelayUploadAck, RelayUploadChunkMeta, RelayUploadError,
};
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
const RELAY_CHUNK_SIZE: u64 = DEFAULT_CHUNK_SIZE;
#[allow(dead_code)]
const RELAY_JOB_MAX_TTL_SECS: u64 = 300;
#[allow(dead_code)]
const RELAY_JOB_DEFAULT_TTL_SECS: u64 = 60;
const MAX_RELAY_AUDIO_SECONDS: f64 = 24.0 * 60.0 * 60.0;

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

/// Request to create one signed Master-issued relay job.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) struct RelayJobRequest {
    pub relay_device_id: String,
    pub provider: ProviderKind,
    pub url: String,
    pub range_start: u64,
    pub range_end_inclusive: Option<u64>,
    pub max_bytes: u64,
    pub destination: PathBuf,
    pub ttl_secs: Option<u64>,
    pub expected_duration_secs: Option<f64>,
}

/// Errors returned when issuing a relay job.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RelayJobIssueError {
    Disabled,
    Phase0NotApproved,
    InvalidRequest,
    SigningFailed,
}

impl fmt::Display for RelayJobIssueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => f.write_str("relay is disabled"),
            Self::Phase0NotApproved => f.write_str("relay phase 0 is not approved"),
            Self::InvalidRequest => f.write_str("invalid relay job request"),
            Self::SigningFailed => f.write_str("relay job signing failed"),
        }
    }
}

impl std::error::Error for RelayJobIssueError {}

#[derive(Debug)]
struct RelayUploadAssembly {
    file: File,
    expected_total: u64,
    received_ranges: Vec<(u64, u64)>,
    received_bytes: u64,
    seen_sequences: HashSet<u32>,
}

#[derive(Debug)]
struct RelayJobRecord {
    signed: SignedRelayJob,
    destination: PathBuf,
    part_path: PathBuf,
    expected_duration_secs: Option<f64>,
    upload: Option<RelayUploadAssembly>,
    complete: bool,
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
    phase0_approved: bool,
    party_instance_id: String,
    salt_hex: String,
    min_throughput_kbps: f64,
    probe_urls: Vec<String>,
    job_verifier: JobVerifier,
    jobs: BTreeMap<String, RelayJobRecord>,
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
                phase0_approved: false,
                party_instance_id: random_hex_16(),
                salt_hex: generate_salt_hex(),
                min_throughput_kbps: DEFAULT_MIN_THROUGHPUT_KBPS,
                probe_urls: Vec::new(),
                job_verifier: JobVerifier::new(&random_job_secret()),
                jobs: BTreeMap::new(),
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
            clear_relay_jobs(&mut inner.jobs);
        }
    }

    /// Clears ephemeral party relay state (salt, hashes, detection flags and lanes).
    #[allow(dead_code)]
    pub(crate) fn reset_party(&self) {
        let mut inner = self.lock_state();
        inner.enabled = false;
        inner.phase0_approved = false;
        inner.party_instance_id = random_hex_16();
        inner.salt_hex = generate_salt_hex();
        inner.probe_urls.clear();
        inner.job_verifier = JobVerifier::new(&random_job_secret());
        clear_relay_jobs(&mut inner.jobs);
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
            phase0_approved: inner.phase0_approved,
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

    /// Marks Phase 0 as approved for isolated unit tests only.
    #[cfg(test)]
    pub(crate) fn approve_phase0_for_test(&self) {
        self.lock_state().phase0_approved = true;
    }

    /// Creates, signs and registers one relay job for delivery to a guest/screen.
    #[allow(dead_code)]
    pub(crate) fn issue_job(
        &self,
        request: RelayJobRequest,
    ) -> Result<SignedRelayJob, RelayJobIssueError> {
        let mut inner = self.lock_state();
        if !inner.enabled {
            return Err(RelayJobIssueError::Disabled);
        }
        if !inner.phase0_approved {
            return Err(RelayJobIssueError::Phase0NotApproved);
        }
        if request.relay_device_id.trim().is_empty()
            || request.destination.as_os_str().is_empty()
            || request.max_bytes == 0
        {
            return Err(RelayJobIssueError::InvalidRequest);
        }
        let now = now_secs();
        let ttl = request
            .ttl_secs
            .unwrap_or(RELAY_JOB_DEFAULT_TTL_SECS)
            .clamp(1, RELAY_JOB_MAX_TTL_SECS);
        let job = RelayJob {
            job_id: format!("job-{}", random_hex_16()),
            party_instance_id: inner.party_instance_id.clone(),
            relay_device_id: request.relay_device_id,
            provider: request.provider,
            url: request.url,
            range_start: request.range_start,
            range_end_inclusive: request.range_end_inclusive,
            max_bytes: request.max_bytes,
            expires_at_secs: now.saturating_add(ttl),
            nonce: random_hex_16(),
            sequence: 0,
            created_at_secs: now,
        };
        validate_job(&job).map_err(|_| RelayJobIssueError::InvalidRequest)?;
        let signed = inner
            .job_verifier
            .sign_job(&job)
            .map_err(|_| RelayJobIssueError::SigningFailed)?;
        let part_path = part_path_for(&request.destination, &job.job_id);
        inner.jobs.insert(
            job.job_id.clone(),
            RelayJobRecord {
                signed: signed.clone(),
                destination: request.destination,
                part_path,
                expected_duration_secs: request.expected_duration_secs,
                upload: None,
                complete: false,
            },
        );
        Ok(signed)
    }

    /// Returns the earliest pending job bound to `participant`, if still unexpired.
    pub(crate) fn next_job(&self, participant: &str) -> Option<SignedRelayJob> {
        let inner = self.lock_state();
        if !inner.enabled {
            return None;
        }
        let now = now_secs();
        inner
            .jobs
            .values()
            .find(|record| {
                !record.complete
                    && record.signed.job.relay_device_id == participant
                    && now <= record.signed.job.expires_at_secs
            })
            .map(|record| record.signed.clone())
    }

    /// Validates and writes one raw upload chunk into the job's `.part` file.
    ///
    /// On the final contiguous chunk the audio container is decoded/probed and atomically
    /// renamed into the Master-owned cache destination.
    pub(crate) fn accept_upload_chunk(
        &self,
        participant: &str,
        meta: &RelayUploadChunkMeta,
        data: &[u8],
    ) -> Result<RelayUploadAck, RelayUploadError> {
        let mut inner = self.lock_state();
        if !inner.enabled {
            return Err(RelayUploadError::Disabled);
        }
        let now = now_secs();
        let Some(record) = inner.jobs.get_mut(&meta.job_id) else {
            return Err(RelayUploadError::JobNotFound);
        };
        if record.signed.job.relay_device_id != participant || meta.relay_device_id != participant {
            return Err(RelayUploadError::InvalidJob);
        }
        if !constant_time_token_eq(&record.signed.signature, &meta.token) {
            return Err(RelayUploadError::InvalidToken);
        }
        if record.complete {
            return Err(RelayUploadError::Conflict(
                "relay job is already complete".to_owned(),
            ));
        }
        if now > record.signed.job.expires_at_secs {
            return Err(RelayUploadError::InvalidJob);
        }
        if data.is_empty() {
            return Err(RelayUploadError::InvalidChunk(
                "empty relay chunk".to_owned(),
            ));
        }
        if data.len() > RELAY_CHUNK_SIZE as usize {
            return Err(RelayUploadError::TooLarge);
        }
        let job = record.signed.job.clone();
        let expected_offset = u64::from(meta.sequence)
            .checked_mul(RELAY_CHUNK_SIZE)
            .ok_or_else(|| RelayUploadError::InvalidChunk("invalid relay offset".to_owned()))?;
        if meta.offset != expected_offset {
            return Err(RelayUploadError::InvalidChunk(
                "chunk offset does not match sequence".to_owned(),
            ));
        }
        let bounded_total = job.bounded_range_len();
        let expected_total = match (bounded_total, meta.total_size) {
            (Some(expected), Some(total)) if expected != total => {
                return Err(RelayUploadError::InvalidChunk(
                    "chunk total size does not match relay job".to_owned(),
                ));
            }
            (Some(expected), _) => expected,
            (None, Some(total)) => total,
            (None, None) => {
                return Err(RelayUploadError::InvalidChunk(
                    "missing relay total size".to_owned(),
                ));
            }
        };
        if expected_total == 0 || expected_total > job.max_bytes {
            return Err(RelayUploadError::InvalidChunk(
                "invalid relay total size".to_owned(),
            ));
        }
        let end = meta
            .offset
            .checked_add(data.len() as u64)
            .ok_or_else(|| RelayUploadError::InvalidChunk("invalid relay offset".to_owned()))?;
        if end > expected_total {
            return Err(RelayUploadError::InvalidChunk(
                "chunk is outside the relay job range".to_owned(),
            ));
        }
        if end < expected_total && data.len() != RELAY_CHUNK_SIZE as usize {
            return Err(RelayUploadError::InvalidChunk(
                "non-final relay chunk has invalid size".to_owned(),
            ));
        }

        if record.upload.is_none() {
            let parent = record
                .destination
                .parent()
                .ok_or(RelayUploadError::Internal)?;
            fs::create_dir_all(parent).map_err(|_| RelayUploadError::Internal)?;
            let file = OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .truncate(true)
                .open(&record.part_path)
                .map_err(|_| RelayUploadError::Internal)?;
            record.upload = Some(RelayUploadAssembly {
                file,
                expected_total,
                received_ranges: Vec::new(),
                received_bytes: 0,
                seen_sequences: HashSet::new(),
            });
        }

        let assembly = record.upload.as_mut().ok_or(RelayUploadError::Internal)?;
        if assembly.expected_total != expected_total {
            return Err(RelayUploadError::InvalidChunk(
                "relay total size changed between chunks".to_owned(),
            ));
        }
        if assembly
            .received_ranges
            .iter()
            .any(|&(start, existing_end)| meta.offset < existing_end && start < end)
        {
            return Err(RelayUploadError::Conflict(
                "relay chunk overlaps existing data".to_owned(),
            ));
        }
        let envelope = ChunkEnvelope {
            job_id: meta.job_id.clone(),
            relay_device_id: meta.relay_device_id.clone(),
            sequence: meta.sequence,
            offset: meta.offset,
            data: data.to_vec(),
            total_size: Some(expected_total),
        };
        let mut seen_probe = assembly.seen_sequences.clone();
        validate_chunk(&envelope, &job, RELAY_CHUNK_SIZE as usize, &mut seen_probe)
            .map_err(|error| RelayUploadError::InvalidChunk(error.to_string()))?;

        assembly
            .file
            .seek(SeekFrom::Start(meta.offset))
            .map_err(|_| RelayUploadError::Internal)?;
        assembly
            .file
            .write_all(data)
            .map_err(|_| RelayUploadError::Internal)?;
        assembly.received_ranges.push((meta.offset, end));
        assembly.received_ranges.sort_unstable();
        assembly.received_bytes = assembly.received_bytes.saturating_add(data.len() as u64);
        assembly.seen_sequences.insert(meta.sequence);

        let complete = relay_ranges_complete(&assembly.received_ranges, expected_total)
            && assembly.received_bytes == expected_total;
        if !complete {
            return Ok(RelayUploadAck {
                job_id: meta.job_id.clone(),
                sequence: meta.sequence,
                received_bytes: assembly.received_bytes,
                complete: false,
            });
        }

        let part_path = record.part_path.clone();
        let destination = record.destination.clone();
        let expected_duration_secs = record.expected_duration_secs;
        let upload = record.upload.take().ok_or(RelayUploadError::Internal)?;
        let mut file = upload.file;
        file.flush().map_err(|_| RelayUploadError::Internal)?;
        file.sync_all().map_err(|_| RelayUploadError::Internal)?;
        drop(file);

        if validate_relayed_audio_file(
            &part_path,
            &destination,
            expected_total,
            expected_duration_secs,
        )
        .is_err()
        {
            remove_part_file(&part_path);
            record.upload = None;
            inner.jobs.remove(&meta.job_id);
            return Err(RelayUploadError::InvalidChunk(
                "relay payload failed audio validation".to_owned(),
            ));
        }
        if destination.exists() {
            let _ = fs::remove_file(&destination);
        }
        if fs::rename(&part_path, &destination).is_err() {
            remove_part_file(&part_path);
            record.upload = None;
            inner.jobs.remove(&meta.job_id);
            return Err(RelayUploadError::Internal);
        }
        record.complete = true;
        let received_bytes = expected_total;
        let participant_owned = participant.to_owned();
        for lane in inner.devices.values_mut() {
            if lane.participant == participant_owned {
                lane.bytes_relayed = lane.bytes_relayed.saturating_add(received_bytes);
            }
        }
        Ok(RelayUploadAck {
            job_id: meta.job_id.clone(),
            sequence: meta.sequence,
            received_bytes,
            complete: true,
        })
    }
}

fn relay_ranges_complete(ranges: &[(u64, u64)], total: u64) -> bool {
    let mut cursor = 0_u64;
    for &(start, end) in ranges {
        if start != cursor || end <= start {
            return false;
        }
        cursor = end;
    }
    cursor == total
}

#[allow(dead_code)]
fn part_path_for(destination: &Path, job_id: &str) -> PathBuf {
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let base = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("relay");
    parent.join(format!(".{base}.{job_id}.part"))
}

fn remove_part_file(path: &Path) {
    let _ = fs::remove_file(path);
}

fn clear_relay_jobs(jobs: &mut BTreeMap<String, RelayJobRecord>) {
    for record in jobs.values() {
        if !record.complete {
            remove_part_file(&record.part_path);
        }
    }
    jobs.clear();
}

fn constant_time_token_eq(expected: &str, provided: &str) -> bool {
    if expected.len() != provided.len() {
        return false;
    }
    let mut difference = 0_u8;
    for (left, right) in expected.bytes().zip(provided.bytes()) {
        difference |= left ^ right;
    }
    difference == 0
}

fn validate_relayed_audio_file(
    part_path: &Path,
    destination: &Path,
    expected_total: u64,
    expected_duration_secs: Option<f64>,
) -> Result<(), &'static str> {
    if expected_total == 0 || expected_total > party_media::MAX_AUDIO_BYTES {
        return Err("relayed audio size is outside the allowed bounds");
    }
    let metadata = fs::metadata(part_path).map_err(|_| "relayed file is unavailable")?;
    if metadata.len() != expected_total {
        return Err("relayed file size does not match the job");
    }
    let mut file = File::open(part_path).map_err(|_| "relayed file is unavailable")?;
    let mut header = [0_u8; 512];
    let read = file
        .read(&mut header)
        .map_err(|_| "relayed file is unreadable")?;
    let header = &header[..read];
    let trimmed = header
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .map(|index| &header[index..])
        .unwrap_or(&[]);
    let lowered: Vec<u8> = trimmed
        .iter()
        .take(32)
        .map(u8::to_ascii_lowercase)
        .collect();
    if lowered.starts_with(b"<")
        || lowered.starts_with(b"{")
        || lowered.starts_with(b"[")
        || trimmed.starts_with(b"ELF")
        || trimmed.starts_with(b"MZ")
        || trimmed.starts_with(b"#!")
    {
        return Err("relayed payload is not audio");
    }
    let extension = destination
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let magic_ok = match extension.as_str() {
        "webm" | "mkv" => header.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]),
        "opus" | "ogg" | "oga" => header.starts_with(b"OggS"),
        "wav" => header.len() >= 12 && &header[..4] == b"RIFF" && &header[8..12] == b"WAVE",
        "flac" => header.starts_with(b"fLaC"),
        "mp3" => {
            header.starts_with(b"ID3")
                || (header.len() >= 2 && header[0] == 0xFF && (header[1] & 0xE0) == 0xE0)
        }
        "m4a" | "mp4" | "m4b" | "mov" => header.len() >= 8 && &header[4..8] == b"ftyp",
        _ => true,
    };
    if !magic_ok {
        return Err("relayed payload container does not match its destination");
    }
    let duration = party_audio::probe_audio_duration(part_path)
        .map_err(|_| "relayed payload failed audio decode validation")?
        .filter(|seconds| {
            seconds.is_finite() && *seconds > 0.0 && *seconds <= MAX_RELAY_AUDIO_SECONDS
        })
        .ok_or("relayed payload has an invalid audio duration")?;
    if let Some(expected) = expected_duration_secs
        && expected.is_finite()
        && expected > 0.0
    {
        let tolerance = (expected * 0.2).max(10.0);
        if duration + tolerance < expected {
            return Err("relayed payload looks like a preview or truncated track");
        }
    }
    Ok(())
}

fn random_job_secret() -> Vec<u8> {
    format!("{}{}", random_hex_16(), random_hex_16()).into_bytes()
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

    fn relay_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "party-player-relay-{tag}-{}-{}",
            std::process::id(),
            random_hex_16()
        ));
        fs::create_dir_all(&dir).expect("create relay test dir");
        dir
    }

    fn relay_test_wav_bytes(samples: usize) -> Vec<u8> {
        let data_len = samples * 2;
        let mut out = Vec::with_capacity(44 + data_len);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16_u32.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&8_000_u32.to_le_bytes());
        out.extend_from_slice(&16_000_u32.to_le_bytes());
        out.extend_from_slice(&2_u16.to_le_bytes());
        out.extend_from_slice(&16_u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data_len as u32).to_le_bytes());
        for index in 0..samples {
            let value = ((index as f32 * 0.05).sin() * 1_000.0) as i16;
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }

    fn relay_job_request(
        destination: PathBuf,
        provider: ProviderKind,
        url: &str,
        total_len: u64,
        expected_duration_secs: Option<f64>,
    ) -> RelayJobRequest {
        RelayJobRequest {
            relay_device_id: "guest-1".to_owned(),
            provider,
            url: url.to_owned(),
            range_start: 0,
            range_end_inclusive: Some(total_len - 1),
            max_bytes: total_len,
            destination,
            ttl_secs: Some(60),
            expected_duration_secs,
        }
    }

    fn relay_upload_meta(
        signed: &SignedRelayJob,
        sequence: u32,
        offset: u64,
        total: u64,
    ) -> RelayUploadChunkMeta {
        RelayUploadChunkMeta {
            job_id: signed.job.job_id.clone(),
            relay_device_id: signed.job.relay_device_id.clone(),
            token: signed.signature.clone(),
            sequence,
            offset,
            total_size: Some(total),
        }
    }

    #[test]
    fn relay_job_issuance_requires_enabled_and_phase0_approval() {
        let manager = RelayManager::new();
        let dir = relay_test_dir("job-gate");
        let payload = relay_test_wav_bytes(100);
        let request = relay_job_request(
            dir.join("track.wav"),
            ProviderKind::YouTube,
            "https://rr1.googlevideo.com/videoplayback?id=abc",
            payload.len() as u64,
            None,
        );
        assert_eq!(
            manager.issue_job(request.clone()).unwrap_err(),
            RelayJobIssueError::Disabled
        );
        manager.set_enabled(true);
        assert_eq!(
            manager.issue_job(request.clone()).unwrap_err(),
            RelayJobIssueError::Phase0NotApproved
        );
        manager.approve_phase0_for_test();
        let signed = manager.issue_job(request).expect("issue job");
        assert_eq!(signed.job.relay_device_id, "guest-1");
        assert_eq!(signed.signature.len(), 64);
        assert!(manager.snapshot().phase0_approved);
        let next = manager.next_job("guest-1").expect("pending job");
        assert_eq!(next.job.job_id, signed.job.job_id);
        assert!(manager.next_job("someone-else").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn relay_upload_reassembles_out_of_order_chunks_and_finalizes_atomically() {
        let manager = RelayManager::new();
        manager.set_enabled(true);
        manager.approve_phase0_for_test();
        let dir = relay_test_dir("job-upload");
        let payload = relay_test_wav_bytes(160_000);
        assert!(payload.len() > RELAY_CHUNK_SIZE as usize);
        let destination = dir.join("track.wav");
        let signed = manager
            .issue_job(relay_job_request(
                destination.clone(),
                ProviderKind::SoundCloud,
                "https://cf-hls-media.sndcdn.com/track.mp3",
                payload.len() as u64,
                Some(20.0),
            ))
            .expect("issue job");
        let total = payload.len() as u64;
        let split = RELAY_CHUNK_SIZE as usize;
        let second_meta = relay_upload_meta(&signed, 1, RELAY_CHUNK_SIZE, total);
        let ack = manager
            .accept_upload_chunk("guest-1", &second_meta, &payload[split..])
            .expect("second chunk accepted out of order");
        assert!(!ack.complete);
        assert_eq!(ack.received_bytes, total - RELAY_CHUNK_SIZE);
        assert!(!destination.exists());
        let first_meta = relay_upload_meta(&signed, 0, 0, total);
        let ack = manager
            .accept_upload_chunk("guest-1", &first_meta, &payload[..split])
            .expect("first chunk completes job");
        assert!(ack.complete);
        assert_eq!(ack.received_bytes, total);
        assert_eq!(fs::read(&destination).expect("finalized file"), payload);
        assert!(!part_path_for(&destination, &signed.job.job_id).exists());
        let duplicate = manager
            .accept_upload_chunk("guest-1", &first_meta, &payload[..split])
            .expect_err("completed job rejects duplicate upload");
        assert!(matches!(duplicate, RelayUploadError::Conflict(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn relay_upload_rejects_wrong_binding_token_offset_and_overlap() {
        let manager = RelayManager::new();
        manager.set_enabled(true);
        manager.approve_phase0_for_test();
        let dir = relay_test_dir("job-reject");
        let payload = relay_test_wav_bytes(160_000);
        let destination = dir.join("track.wav");
        let total = payload.len() as u64;
        let signed = manager
            .issue_job(relay_job_request(
                destination.clone(),
                ProviderKind::YouTube,
                "https://rr1.googlevideo.com/videoplayback?id=abc",
                total,
                None,
            ))
            .expect("issue job");
        let mut meta = relay_upload_meta(&signed, 0, 0, total);
        meta.token = "0".repeat(64);
        assert_eq!(
            manager
                .accept_upload_chunk("guest-1", &meta, &payload[..RELAY_CHUNK_SIZE as usize])
                .unwrap_err(),
            RelayUploadError::InvalidToken
        );
        let valid = relay_upload_meta(&signed, 0, 0, total);
        assert_eq!(
            manager
                .accept_upload_chunk("guest-2", &valid, &payload[..RELAY_CHUNK_SIZE as usize])
                .unwrap_err(),
            RelayUploadError::InvalidJob
        );
        let mut wrong_offset = valid.clone();
        wrong_offset.offset = 7;
        assert!(matches!(
            manager.accept_upload_chunk(
                "guest-1",
                &wrong_offset,
                &payload[..RELAY_CHUNK_SIZE as usize]
            ),
            Err(RelayUploadError::InvalidChunk(_))
        ));
        let first = manager
            .accept_upload_chunk("guest-1", &valid, &payload[..RELAY_CHUNK_SIZE as usize])
            .expect("first chunk");
        assert!(!first.complete);
        assert!(matches!(
            manager.accept_upload_chunk("guest-1", &valid, &payload[..RELAY_CHUNK_SIZE as usize]),
            Err(RelayUploadError::Conflict(_))
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn relay_upload_rejects_html_and_preview_payloads_before_finalize() {
        let manager = RelayManager::new();
        manager.set_enabled(true);
        manager.approve_phase0_for_test();
        let dir = relay_test_dir("job-invalid");

        let html = b"<html><body>not audio</body></html>".to_vec();
        let html_destination = dir.join("track.webm");
        let html_job = manager
            .issue_job(relay_job_request(
                html_destination.clone(),
                ProviderKind::YouTube,
                "https://rr1.googlevideo.com/videoplayback?id=abc",
                html.len() as u64,
                None,
            ))
            .expect("issue html job");
        let meta = relay_upload_meta(&html_job, 0, 0, html.len() as u64);
        assert!(matches!(
            manager.accept_upload_chunk("guest-1", &meta, &html),
            Err(RelayUploadError::InvalidChunk(_))
        ));
        assert!(!html_destination.exists());
        assert!(!part_path_for(&html_destination, &html_job.job.job_id).exists());

        let preview = relay_test_wav_bytes(16_000);
        let preview_destination = dir.join("preview.wav");
        let preview_job = manager
            .issue_job(relay_job_request(
                preview_destination.clone(),
                ProviderKind::SoundCloud,
                "https://cf-hls-media.sndcdn.com/track.wav",
                preview.len() as u64,
                Some(300.0),
            ))
            .expect("issue preview job");
        let meta = relay_upload_meta(&preview_job, 0, 0, preview.len() as u64);
        assert!(matches!(
            manager.accept_upload_chunk("guest-1", &meta, &preview),
            Err(RelayUploadError::InvalidChunk(_))
        ));
        assert!(!preview_destination.exists());
        assert!(!part_path_for(&preview_destination, &preview_job.job.job_id).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
