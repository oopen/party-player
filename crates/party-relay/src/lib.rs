//! Pure, network-free core for consent-based guest Audio Fetch Relay.
//!
//! This crate contains deterministic, testable logic shared by the Master,
//! guest browser/helper and tests:
//!
//! - [`hash`]: salted SHA-1 canonical IPv4/IPv6 egress hashing and `/64` prefix hashes
//! - [`model`]: per-lane consent, eligibility and provider capability state
//! - [`policy`]: provider allowlist and SSRF/DNS-pinning validation
//! - [`job`]: HMAC-signed single-use relay jobs and upload chunk envelopes
//! - [`chunk`]: deterministic byte-range planning and bounded reassembly
//! - [`scheduler`]: quotas, provider circuit breakers, scoring and fallback planning

pub mod chunk;
pub mod hash;
pub mod job;
pub mod model;
pub mod policy;
pub mod scheduler;

pub use chunk::{
    ByteRange, ChunkAssembler, ChunkError, ChunkPlanner, DEFAULT_CHUNK_SIZE, MAX_CHUNK_SIZE,
};
pub use hash::{
    DEFAULT_MIN_THROUGHPUT_KBPS, RelayFamily, canonicalize_ip, generate_party_salt_hex,
    host_egress_hash, salted_egress_hash, salted_ipv6_prefix_hash,
};
pub use job::{
    ChunkEnvelope, ChunkValidationError, JobError, JobVerifier, NonceStore, RelayJob,
    SignedRelayJob, validate_chunk, validate_job,
};
pub use model::{CapabilityMode, ConsentState, LaneRecord, ProviderCapability, ProviderKind};
pub use policy::{
    MAX_RELAY_URL_LEN, ParsedRelayUrl, RelayPolicyError, SOUNDCLOUD_MEDIA_DOMAINS,
    YOUTUBE_MEDIA_DOMAINS, is_non_public_ip, is_public_ip, provider_allowed_host,
    provider_for_host, validate_redirect, validate_relay_url, validate_resolved_host,
};
pub use scheduler::{
    BASE_BACKOFF_SECS, DeviceQuota, DeviceQuotaMap, GlobalCaps, MAX_BACKOFF_SECS, ProviderBudget,
    QuotaError, RelaySelection, RouteChoice, fallback_plan, fallback_plan_with_caps,
    rank_candidates, rank_candidates_with_caps, score_lane, select_candidate,
    select_candidate_with_caps,
};
