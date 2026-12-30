//! Signed, single-use relay jobs and upload chunk envelope validation.
//!
//! Jobs are signed with HMAC-SHA256 over the deterministic compact JSON
//! encoding of [`RelayJob`] (struct field order is stable). The signature is
//! scoped to the party secret, party instance, relay device, provider, URL,
//! byte range, max bytes, expiry, nonce, sequence and creation time.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::ProviderKind;
use crate::policy::{RelayPolicyError, validate_relay_url};

/// One Master-issued audio fetch relay job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayJob {
    pub job_id: String,
    pub party_instance_id: String,
    pub relay_device_id: String,
    pub provider: ProviderKind,
    /// Allowlisted provider audio URL (including any signed query string).
    pub url: String,
    pub range_start: u64,
    pub range_end_inclusive: Option<u64>,
    pub max_bytes: u64,
    pub expires_at_secs: u64,
    pub nonce: String,
    pub sequence: u32,
    pub created_at_secs: u64,
}

impl RelayJob {
    /// Length of a bounded byte range, if `range_end_inclusive` is set.
    pub fn bounded_range_len(&self) -> Option<u64> {
        self.range_end_inclusive
            .and_then(|end| end.checked_sub(self.range_start))
            .and_then(|length| length.checked_add(1))
    }
}

/// Job plus its lowercase-hex HMAC-SHA256 signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedRelayJob {
    pub job: RelayJob,
    pub signature: String,
}

/// Relay job verification and signing errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    Serialization,
    InvalidSignature,
    WrongRelay,
    Expired,
    NonceReused,
    InvalidJob,
    Policy(RelayPolicyError),
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Serialization => f.write_str("relay job could not be serialized"),
            Self::InvalidSignature => f.write_str("relay job signature is invalid"),
            Self::WrongRelay => f.write_str("relay job is bound to another relay device"),
            Self::Expired => f.write_str("relay job has expired"),
            Self::NonceReused => f.write_str("relay job nonce was already used"),
            Self::InvalidJob => f.write_str("relay job is malformed"),
            Self::Policy(error) => write!(f, "relay job URL was rejected: {error}"),
        }
    }
}

impl std::error::Error for JobError {}

impl From<RelayPolicyError> for JobError {
    fn from(value: RelayPolicyError) -> Self {
        Self::Policy(value)
    }
}

/// Error returned when validating an uploaded chunk envelope against a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkValidationError {
    JobMismatch,
    RelayMismatch,
    EmptyData,
    TooLarge { size: usize, max: usize },
    OutsideJobRange,
    TotalSizeMismatch,
    DuplicateSequence(u32),
}

impl fmt::Display for ChunkValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::JobMismatch => f.write_str("chunk does not match the relay job"),
            Self::RelayMismatch => f.write_str("chunk relay does not match the relay job"),
            Self::EmptyData => f.write_str("chunk data is empty"),
            Self::TooLarge { size, max } => {
                write!(f, "chunk is {size} bytes, exceeding maximum {max}")
            }
            Self::OutsideJobRange => f.write_str("chunk offset is outside the relay job range"),
            Self::TotalSizeMismatch => f.write_str("chunk total size does not match the relay job"),
            Self::DuplicateSequence(sequence) => {
                write!(f, "chunk sequence {sequence} was already received")
            }
        }
    }
}

impl std::error::Error for ChunkValidationError {}

/// Bounded upload chunk envelope sent by a browser/helper relay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkEnvelope {
    pub job_id: String,
    pub relay_device_id: String,
    pub sequence: u32,
    /// Offset relative to the start of the job's requested range.
    pub offset: u64,
    pub data: Vec<u8>,
    pub total_size: Option<u64>,
}

/// Signer/verifier for relay jobs bound to a party secret.
#[derive(Clone)]
pub struct JobVerifier {
    secret: Vec<u8>,
}

impl fmt::Debug for JobVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobVerifier")
            .field("secret", &"[redacted]")
            .finish()
    }
}

impl JobVerifier {
    /// Create a verifier from raw party secret bytes.
    pub fn new(secret: &[u8]) -> Self {
        Self {
            secret: secret.to_vec(),
        }
    }

    /// Compute the signature envelope for a job.
    pub fn sign_job(&self, job: &RelayJob) -> Result<SignedRelayJob, JobError> {
        let payload = serde_json::to_vec(job).map_err(|_| JobError::Serialization)?;
        let signature = hmac_sha256(&self.secret, &payload);
        Ok(SignedRelayJob {
            job: job.clone(),
            signature: hex::encode(signature),
        })
    }

    /// Verify signature, relay binding, expiry and static job policy.
    ///
    /// This method does not consume the job nonce; use
    /// [`JobVerifier::verify_and_consume`] or [`NonceStore::use_nonce`] to
    /// reject replays.
    pub fn verify_job<'a>(
        &self,
        signed: &'a SignedRelayJob,
        expected_relay: &str,
        now_secs: u64,
    ) -> Result<&'a RelayJob, JobError> {
        let payload = serde_json::to_vec(&signed.job).map_err(|_| JobError::Serialization)?;
        let expected = hex::encode(hmac_sha256(&self.secret, &payload));
        if !constant_time_eq(expected.as_bytes(), signed.signature.as_bytes()) {
            return Err(JobError::InvalidSignature);
        }
        let job = &signed.job;
        if job.relay_device_id != expected_relay {
            return Err(JobError::WrongRelay);
        }
        if now_secs > job.expires_at_secs {
            return Err(JobError::Expired);
        }
        validate_job(job)?;
        Ok(job)
    }

    /// Verify a job and consume its single-use nonce.
    pub fn verify_and_consume<'a>(
        &self,
        signed: &'a SignedRelayJob,
        expected_relay: &str,
        now_secs: u64,
        nonces: &mut NonceStore,
    ) -> Result<&'a RelayJob, JobError> {
        let job = self.verify_job(signed, expected_relay, now_secs)?;
        nonces.use_nonce(&job.nonce)?;
        Ok(job)
    }
}

/// Validate static relay job fields, URL allowlist and byte range bounds.
pub fn validate_job(job: &RelayJob) -> Result<(), JobError> {
    if job.job_id.is_empty()
        || job.party_instance_id.is_empty()
        || job.relay_device_id.is_empty()
        || job.nonce.is_empty()
        || job.max_bytes == 0
    {
        return Err(JobError::InvalidJob);
    }
    let parsed = validate_relay_url(&job.url).map_err(JobError::Policy)?;
    if parsed.provider != job.provider {
        return Err(JobError::InvalidJob);
    }
    if let Some(end) = job.range_end_inclusive {
        if end < job.range_start {
            return Err(JobError::InvalidJob);
        }
        let length = job.bounded_range_len().ok_or(JobError::InvalidJob)?;
        if length > job.max_bytes {
            return Err(JobError::InvalidJob);
        }
    }
    Ok(())
}

/// In-memory single-use nonce store. Clear it when the party ends.
#[derive(Debug, Default, Clone)]
pub struct NonceStore {
    seen: HashSet<String>,
}

impl NonceStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record and accept a nonce once; repeated use is rejected.
    pub fn use_nonce(&mut self, nonce: &str) -> Result<(), JobError> {
        if nonce.is_empty() {
            return Err(JobError::InvalidJob);
        }
        if self.seen.insert(nonce.to_string()) {
            Ok(())
        } else {
            Err(JobError::NonceReused)
        }
    }

    pub fn contains(&self, nonce: &str) -> bool {
        self.seen.contains(nonce)
    }

    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }
}

/// Validate an upload chunk envelope against a signed job and seen sequences.
///
/// Chunk offsets are relative to the job's requested range. Sequences are
/// inserted into `seen_sequences` only after all other checks pass.
pub fn validate_chunk(
    envelope: &ChunkEnvelope,
    job: &RelayJob,
    max_chunk_bytes: usize,
    seen_sequences: &mut HashSet<u32>,
) -> Result<(), ChunkValidationError> {
    if envelope.job_id != job.job_id {
        return Err(ChunkValidationError::JobMismatch);
    }
    if envelope.relay_device_id != job.relay_device_id {
        return Err(ChunkValidationError::RelayMismatch);
    }
    if envelope.data.is_empty() {
        return Err(ChunkValidationError::EmptyData);
    }
    if envelope.data.len() > max_chunk_bytes {
        return Err(ChunkValidationError::TooLarge {
            size: envelope.data.len(),
            max: max_chunk_bytes,
        });
    }
    let data_len =
        u64::try_from(envelope.data.len()).map_err(|_| ChunkValidationError::OutsideJobRange)?;
    let end_offset = envelope
        .offset
        .checked_add(data_len)
        .ok_or(ChunkValidationError::OutsideJobRange)?;
    if end_offset > job.max_bytes {
        return Err(ChunkValidationError::OutsideJobRange);
    }
    let bounded_len = match job.range_end_inclusive {
        Some(_) => {
            let length = job
                .bounded_range_len()
                .ok_or(ChunkValidationError::OutsideJobRange)?;
            if end_offset > length {
                return Err(ChunkValidationError::OutsideJobRange);
            }
            Some(length)
        }
        None => None,
    };
    if let Some(total_size) = envelope.total_size {
        if let Some(expected) = bounded_len {
            if total_size != expected {
                return Err(ChunkValidationError::TotalSizeMismatch);
            }
        } else if total_size == 0 || total_size > job.max_bytes {
            return Err(ChunkValidationError::TotalSizeMismatch);
        }
        if end_offset > total_size {
            return Err(ChunkValidationError::OutsideJobRange);
        }
    }
    if !seen_sequences.insert(envelope.sequence) {
        return Err(ChunkValidationError::DuplicateSequence(envelope.sequence));
    }
    Ok(())
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut block_key = [0_u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let digest = Sha256::digest(key);
        block_key[..32].copy_from_slice(digest.as_slice());
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36_u8; BLOCK_SIZE];
    let mut outer_pad = [0x5c_u8; BLOCK_SIZE];
    for ((inner_byte, outer_byte), key_byte) in inner_pad
        .iter_mut()
        .zip(outer_pad.iter_mut())
        .zip(block_key.iter())
    {
        *inner_byte ^= *key_byte;
        *outer_byte ^= *key_byte;
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(message);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_digest.as_slice());
    let outer_digest = outer.finalize();
    let mut output = [0_u8; 32];
    output.copy_from_slice(outer_digest.as_slice());
    output
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0_u8;
    for (left_byte, right_byte) in left.iter().zip(right.iter()) {
        difference |= *left_byte ^ *right_byte;
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"party-secret-for-tests";

    fn sample_job() -> RelayJob {
        RelayJob {
            job_id: "job-1".to_string(),
            party_instance_id: "party-1".to_string(),
            relay_device_id: "relay-a".to_string(),
            provider: ProviderKind::YouTube,
            url: "https://rr1.googlevideo.com/videoplayback?id=abc".to_string(),
            range_start: 0,
            range_end_inclusive: Some(1023),
            max_bytes: 1024,
            expires_at_secs: 200,
            nonce: "nonce-1".to_string(),
            sequence: 0,
            created_at_secs: 100,
        }
    }

    fn sample_envelope() -> ChunkEnvelope {
        ChunkEnvelope {
            job_id: "job-1".to_string(),
            relay_device_id: "relay-a".to_string(),
            sequence: 0,
            offset: 0,
            data: vec![7_u8; 512],
            total_size: Some(1024),
        }
    }

    #[test]
    fn hmac_sha256_matches_rfc4231_vectors() {
        let key = [0x0b_u8; 20];
        assert_eq!(
            hex::encode(hmac_sha256(&key, b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        let long_key = [0xaa_u8; 131];
        assert_eq!(
            hex::encode(hmac_sha256(
                &long_key,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn sign_and_verify_roundtrip_is_deterministic() {
        let verifier = JobVerifier::new(SECRET);
        let job = sample_job();
        let first = verifier.sign_job(&job).expect("sign");
        let second = verifier.sign_job(&job).expect("sign");
        assert_eq!(first, second);
        assert_eq!(first.signature.len(), 64);
        assert!(
            first
                .signature
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
        assert_eq!(
            verifier
                .verify_job(&first, "relay-a", 150)
                .expect("valid job"),
            &job
        );
        let other_secret = JobVerifier::new(b"different-secret");
        assert!(matches!(
            other_secret.verify_job(&first, "relay-a", 150),
            Err(JobError::InvalidSignature)
        ));
        assert!(format!("{verifier:?}").contains("redacted"));
    }

    #[test]
    fn tampering_with_any_signed_field_invalidates_signature() {
        let verifier = JobVerifier::new(SECRET);
        let signed = verifier.sign_job(&sample_job()).expect("sign");

        fn assert_tampered(
            verifier: &JobVerifier,
            signed: &SignedRelayJob,
            mutate: impl FnOnce(&mut RelayJob),
        ) {
            let mut tampered = signed.clone();
            mutate(&mut tampered.job);
            assert!(matches!(
                verifier.verify_job(&tampered, "relay-a", 150),
                Err(JobError::InvalidSignature)
            ));
        }

        assert_tampered(&verifier, &signed, |job| job.job_id.push('x'));
        assert_tampered(&verifier, &signed, |job| {
            job.party_instance_id.push('x');
        });
        assert_tampered(&verifier, &signed, |job| {
            job.relay_device_id = "relay-b".to_string();
        });
        assert_tampered(&verifier, &signed, |job| {
            job.provider = ProviderKind::SoundCloud;
        });
        assert_tampered(&verifier, &signed, |job| job.url.push('x'));
        assert_tampered(&verifier, &signed, |job| job.range_start = 1);
        assert_tampered(&verifier, &signed, |job| {
            job.range_end_inclusive = Some(1024);
        });
        assert_tampered(&verifier, &signed, |job| job.max_bytes = 2048);
        assert_tampered(&verifier, &signed, |job| job.expires_at_secs = 201);
        assert_tampered(&verifier, &signed, |job| {
            job.nonce = "nonce-2".to_string();
        });
        assert_tampered(&verifier, &signed, |job| job.sequence = 1);
        assert_tampered(&verifier, &signed, |job| job.created_at_secs = 101);

        let mut bad_signature = signed.clone();
        let last = bad_signature.signature.pop().expect("signature char");
        bad_signature
            .signature
            .push(if last == '0' { '1' } else { '0' });
        assert!(matches!(
            verifier.verify_job(&bad_signature, "relay-a", 150),
            Err(JobError::InvalidSignature)
        ));

        let mut uppercase = signed.clone();
        uppercase.signature = uppercase.signature.to_uppercase();
        assert!(matches!(
            verifier.verify_job(&uppercase, "relay-a", 150),
            Err(JobError::InvalidSignature)
        ));
    }

    #[test]
    fn wrong_relay_expiry_boundary_and_static_validation() {
        let verifier = JobVerifier::new(SECRET);
        let signed = verifier.sign_job(&sample_job()).expect("sign");

        assert!(matches!(
            verifier.verify_job(&signed, "relay-b", 150),
            Err(JobError::WrongRelay)
        ));
        let mut other_relay = sample_job();
        other_relay.relay_device_id = "relay-b".to_string();
        let other_signed = verifier.sign_job(&other_relay).expect("sign");
        assert!(matches!(
            verifier.verify_job(&other_signed, "relay-a", 150),
            Err(JobError::WrongRelay)
        ));

        assert!(verifier.verify_job(&signed, "relay-a", 200).is_ok());
        assert!(matches!(
            verifier.verify_job(&signed, "relay-a", 201),
            Err(JobError::Expired)
        ));

        let mut invalid = sample_job();
        invalid.url = "https://evil.com/audio".to_string();
        let signed_invalid = verifier.sign_job(&invalid).expect("sign");
        assert!(matches!(
            verifier.verify_job(&signed_invalid, "relay-a", 150),
            Err(JobError::Policy(RelayPolicyError::HostNotAllowed))
        ));

        let mut http_url = sample_job();
        http_url.url = "http://rr1.googlevideo.com/audio".to_string();
        let signed_http = verifier.sign_job(&http_url).expect("sign");
        assert!(matches!(
            verifier.verify_job(&signed_http, "relay-a", 150),
            Err(JobError::Policy(RelayPolicyError::UnsupportedScheme))
        ));

        let mut wrong_provider = sample_job();
        wrong_provider.provider = ProviderKind::SoundCloud;
        let signed_provider = verifier.sign_job(&wrong_provider).expect("sign");
        assert!(matches!(
            verifier.verify_job(&signed_provider, "relay-a", 150),
            Err(JobError::InvalidJob)
        ));

        let mut bad_range = sample_job();
        bad_range.range_end_inclusive = Some(0);
        bad_range.range_start = 1;
        let signed_range = verifier.sign_job(&bad_range).expect("sign");
        assert!(matches!(
            verifier.verify_job(&signed_range, "relay-a", 150),
            Err(JobError::InvalidJob)
        ));

        let mut range_too_large = sample_job();
        range_too_large.max_bytes = 512;
        let signed_large = verifier.sign_job(&range_too_large).expect("sign");
        assert!(matches!(
            verifier.verify_job(&signed_large, "relay-a", 150),
            Err(JobError::InvalidJob)
        ));

        let mutators: [fn(&mut RelayJob); 4] = [
            |job| job.job_id.clear(),
            |job| job.party_instance_id.clear(),
            |job| job.nonce.clear(),
            |job| job.max_bytes = 0,
        ];
        for mutate in mutators {
            let mut invalid_job = sample_job();
            mutate(&mut invalid_job);
            let signed_job = verifier.sign_job(&invalid_job).expect("sign");
            assert!(matches!(
                verifier.verify_job(&signed_job, "relay-a", 150),
                Err(JobError::InvalidJob)
            ));
        }
    }

    #[test]
    fn nonce_store_rejects_replay_and_only_consumes_after_verification() {
        let verifier = JobVerifier::new(SECRET);
        let signed = verifier.sign_job(&sample_job()).expect("sign");
        let mut nonces = NonceStore::new();
        assert!(nonces.is_empty());

        assert!(verifier.verify_job(&signed, "relay-a", 150).is_ok());
        assert!(nonces.is_empty());

        assert!(matches!(
            verifier.verify_and_consume(&signed, "relay-a", 201, &mut nonces),
            Err(JobError::Expired)
        ));
        assert!(nonces.is_empty());

        let first = verifier
            .verify_and_consume(&signed, "relay-a", 150, &mut nonces)
            .expect("first use");
        assert_eq!(first.job_id, "job-1");
        assert!(nonces.contains("nonce-1"));
        assert_eq!(nonces.len(), 1);

        assert!(matches!(
            verifier.verify_and_consume(&signed, "relay-a", 150, &mut nonces),
            Err(JobError::NonceReused)
        ));
        assert!(matches!(
            nonces.use_nonce("nonce-1"),
            Err(JobError::NonceReused)
        ));
        assert!(matches!(nonces.use_nonce(""), Err(JobError::InvalidJob)));
        nonces.use_nonce("nonce-2").expect("new nonce");
        assert_eq!(nonces.len(), 2);
    }

    #[test]
    fn chunk_validation_checks_binding_bounds_size_and_replay() {
        let job = sample_job();
        let mut seen = HashSet::new();
        let envelope = sample_envelope();
        validate_chunk(&envelope, &job, 512, &mut seen).expect("valid chunk");
        assert!(seen.contains(&0));

        let mut replay = sample_envelope();
        replay.sequence = 0;
        assert!(matches!(
            validate_chunk(&replay, &job, 512, &mut seen),
            Err(ChunkValidationError::DuplicateSequence(0))
        ));

        let mut next = sample_envelope();
        next.sequence = 1;
        next.offset = 512;
        validate_chunk(&next, &job, 512, &mut seen).expect("second valid chunk");
        assert!(seen.contains(&1));

        let mut wrong_job = sample_envelope();
        wrong_job.job_id = "job-2".to_string();
        assert!(matches!(
            validate_chunk(&wrong_job, &job, 512, &mut HashSet::new()),
            Err(ChunkValidationError::JobMismatch)
        ));

        let mut wrong_relay = sample_envelope();
        wrong_relay.relay_device_id = "relay-b".to_string();
        assert!(matches!(
            validate_chunk(&wrong_relay, &job, 512, &mut HashSet::new()),
            Err(ChunkValidationError::RelayMismatch)
        ));

        let mut empty = sample_envelope();
        empty.data.clear();
        assert!(matches!(
            validate_chunk(&empty, &job, 512, &mut HashSet::new()),
            Err(ChunkValidationError::EmptyData)
        ));

        let mut too_large_seen = HashSet::new();
        assert!(matches!(
            validate_chunk(&sample_envelope(), &job, 256, &mut too_large_seen),
            Err(ChunkValidationError::TooLarge {
                size: 512,
                max: 256
            })
        ));
        assert!(too_large_seen.is_empty());

        let mut outside = sample_envelope();
        outside.sequence = 5;
        outside.offset = 1000;
        outside.data = vec![1_u8; 100];
        assert!(matches!(
            validate_chunk(&outside, &job, 512, &mut HashSet::new()),
            Err(ChunkValidationError::OutsideJobRange)
        ));

        let mut wrong_total = sample_envelope();
        wrong_total.sequence = 6;
        wrong_total.total_size = Some(2048);
        assert!(matches!(
            validate_chunk(&wrong_total, &job, 512, &mut HashSet::new()),
            Err(ChunkValidationError::TotalSizeMismatch)
        ));

        // Bounded job with max_bytes larger than the range: offset is still
        // bounded by the inclusive range length.
        let mut wider_job = sample_job();
        wider_job.max_bytes = 2048;
        let mut beyond_range = sample_envelope();
        beyond_range.sequence = 7;
        beyond_range.offset = 600;
        beyond_range.data = vec![1_u8; 500];
        beyond_range.total_size = Some(1024);
        assert!(matches!(
            validate_chunk(&beyond_range, &wider_job, 512, &mut HashSet::new()),
            Err(ChunkValidationError::OutsideJobRange)
        ));

        // Unbounded range job uses max_bytes as the only upper bound.
        let mut open_job = sample_job();
        open_job.range_end_inclusive = None;
        let mut open_chunk = sample_envelope();
        open_chunk.total_size = Some(1024);
        validate_chunk(&open_chunk, &open_job, 512, &mut HashSet::new()).expect("open range chunk");

        let mut open_wrong_total = sample_envelope();
        open_wrong_total.sequence = 1;
        open_wrong_total.total_size = Some(2048);
        assert!(matches!(
            validate_chunk(&open_wrong_total, &open_job, 512, &mut HashSet::new()),
            Err(ChunkValidationError::TotalSizeMismatch)
        ));

        let mut open_beyond_total = sample_envelope();
        open_beyond_total.sequence = 2;
        open_beyond_total.offset = 900;
        open_beyond_total.data = vec![1_u8; 200];
        open_beyond_total.total_size = Some(1024);
        assert!(matches!(
            validate_chunk(&open_beyond_total, &open_job, 512, &mut HashSet::new()),
            Err(ChunkValidationError::OutsideJobRange)
        ));
    }

    #[test]
    fn envelope_serde_roundtrip() {
        let envelope = sample_envelope();
        let json = serde_json::to_string(&envelope).expect("serialize");
        assert_eq!(
            serde_json::from_str::<ChunkEnvelope>(&json).expect("deserialize"),
            envelope
        );
        let signed = JobVerifier::new(SECRET)
            .sign_job(&sample_job())
            .expect("sign");
        let json = serde_json::to_string(&signed).expect("serialize");
        assert_eq!(
            serde_json::from_str::<SignedRelayJob>(&json).expect("deserialize"),
            signed
        );
    }
}
