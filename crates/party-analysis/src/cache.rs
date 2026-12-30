//! Deterministic inference cache keys, payload codecs and a bounded in-memory cache.
//!
//! The Master persists cache entries in SQLite through [`InferenceCache`]; `party-analysis`
//! never opens a database itself. Cache keys combine the decoded audio fingerprint, stage,
//! models version and stage parameter hash so changing any of them invalidates old outputs.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::audio;

/// Version of the inference cache key/payload schema.
pub const INFERENCE_CACHE_SCHEMA_VERSION: u32 = 1;
/// Hard bound for a serialized cached stage payload.
pub const INFERENCE_CACHE_MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;
/// Default in-memory cache byte budget used by tests and lightweight callers.
pub const MEMORY_INFERENCE_CACHE_DEFAULT_BYTES: usize = 16 * 1024 * 1024;

/// Analysis stage whose ONNX output can be cached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InferenceStage {
    /// Beat This! rhythm grid/tempo output.
    Rhythm,
    /// PANNs style probabilities/tags/energy output.
    Style,
}

impl InferenceStage {
    /// Stable stage identifier stored in the cache table.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rhythm => "rhythm",
            Self::Style => "style",
        }
    }

    /// Deterministic hash of the stage decoder/model window parameters.
    #[must_use]
    pub fn params_hash(self) -> String {
        let config = match self {
            Self::Rhythm => format!(
                "rhythm|v1|sr={}|chunk=8192|intro_tail_secs={:.6}|style_windows={}|style_window_secs={:.6}",
                audio::MODELS_SAMPLE_RATE,
                audio::HEAD_TAIL_WINDOW_SECONDS,
                audio::STYLE_WINDOW_COUNT,
                audio::STYLE_WINDOW_SECONDS
            ),
            Self::Style => format!(
                "style|v1|sr={}|model_window=160000|style_windows={}|style_window_secs={:.6}",
                audio::TARGET_SAMPLE_RATE,
                audio::STYLE_WINDOW_COUNT,
                audio::STYLE_WINDOW_SECONDS
            ),
        };
        sha256_hex(config.as_bytes())
    }
}

/// Per-stage cache key matching the SQLite `(fingerprint, stage, model_version, params_hash)`
/// primary key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct InferenceCacheKey {
    /// Deterministic audio fingerprint of the decoded analysis feed.
    pub fingerprint: String,
    /// Rhythm or style stage.
    pub stage: InferenceStage,
    /// Models/dependency version tag.
    pub model_version: String,
    /// Hash of stage model/window parameters.
    pub params_hash: String,
}

impl InferenceCacheKey {
    /// Builds a cache key for `fingerprint` and `stage` using the current models version and
    /// stage parameter hash.
    #[must_use]
    pub fn new(fingerprint: impl Into<String>, stage: InferenceStage) -> Self {
        Self {
            fingerprint: fingerprint.into(),
            stage,
            model_version: crate::MODELS_VERSION.to_owned(),
            params_hash: stage.params_hash(),
        }
    }

    /// Overrides the model version (used by version-invalidation tests and adapters).
    #[must_use]
    pub fn with_model_version(mut self, model_version: impl Into<String>) -> Self {
        self.model_version = model_version.into();
        self
    }

    /// Overrides the parameter hash.
    #[must_use]
    pub fn with_params_hash(mut self, params_hash: impl Into<String>) -> Self {
        self.params_hash = params_hash.into();
        self
    }
}

/// Persistent inference cache backend supplied by the Master (for example SQLite).
pub trait InferenceCache: Send + Sync {
    /// Returns the serialized cached output when present and updates LRU bookkeeping.
    fn get(&self, key: &InferenceCacheKey) -> Option<Vec<u8>>;

    /// Stores a completed serialized output. Failed/cancelled runs must never call this.
    fn put(&self, key: &InferenceCacheKey, output: &[u8]);
}

/// Diagnostics snapshot for [`MemoryInferenceCache`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InferenceCacheStats {
    /// Successful lookups.
    pub hits: u64,
    /// Failed lookups.
    pub misses: u64,
    /// Entries evicted by the LRU byte cap.
    pub evictions: u64,
    /// Current entry count.
    pub entries: usize,
    /// Current total payload bytes.
    pub total_bytes: usize,
    /// Configured byte cap.
    pub max_bytes: usize,
}

#[derive(Debug, Default)]
struct MemoryInferenceCacheInner {
    entries: HashMap<InferenceCacheKey, Vec<u8>>,
    order: VecDeque<InferenceCacheKey>,
    total_bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

/// Bounded in-memory LRU inference cache implementing [`InferenceCache`].
///
/// Used by unit tests and lightweight callers; eviction is byte-budget based and deterministic.
#[derive(Debug)]
pub struct MemoryInferenceCache {
    inner: Mutex<MemoryInferenceCacheInner>,
    max_bytes: usize,
}

impl Default for MemoryInferenceCache {
    fn default() -> Self {
        Self::new(MEMORY_INFERENCE_CACHE_DEFAULT_BYTES)
    }
}

impl MemoryInferenceCache {
    /// Creates a cache capped to `max_bytes` payload bytes (minimum 1 byte).
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(MemoryInferenceCacheInner::default()),
            max_bytes: max_bytes.max(1),
        }
    }

    /// Clears all entries.
    pub fn clear(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.entries.clear();
        inner.order.clear();
        inner.total_bytes = 0;
    }

    /// Current entry count.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entries
            .len()
    }

    /// Whether the cache is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Current total payload bytes.
    #[must_use]
    pub fn total_bytes(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .total_bytes
    }

    /// Diagnostics snapshot.
    #[must_use]
    pub fn stats(&self) -> InferenceCacheStats {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        InferenceCacheStats {
            hits: inner.hits,
            misses: inner.misses,
            evictions: inner.evictions,
            entries: inner.entries.len(),
            total_bytes: inner.total_bytes,
            max_bytes: self.max_bytes,
        }
    }

    fn remove_entry(inner: &mut MemoryInferenceCacheInner, key: &InferenceCacheKey) {
        if let Some(value) = inner.entries.remove(key) {
            inner.total_bytes = inner.total_bytes.saturating_sub(value.len());
            if let Some(index) = inner.order.iter().position(|entry| entry == key) {
                inner.order.remove(index);
            }
        }
    }
}

impl InferenceCache for MemoryInferenceCache {
    fn get(&self, key: &InferenceCacheKey) -> Option<Vec<u8>> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let value = inner.entries.get(key).cloned();
        match value {
            Some(value) => {
                inner.hits = inner.hits.saturating_add(1);
                if let Some(index) = inner.order.iter().position(|entry| entry == key) {
                    inner.order.remove(index);
                }
                inner.order.push_back(key.clone());
                Some(value)
            }
            None => {
                inner.misses = inner.misses.saturating_add(1);
                None
            }
        }
    }

    fn put(&self, key: &InferenceCacheKey, output: &[u8]) {
        if output.len() > self.max_bytes {
            return;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::remove_entry(&mut inner, key);
        while inner.total_bytes.saturating_add(output.len()) > self.max_bytes {
            let Some(oldest) = inner.order.pop_front() else {
                break;
            };
            if let Some(value) = inner.entries.remove(&oldest) {
                inner.total_bytes = inner.total_bytes.saturating_sub(value.len());
                inner.evictions = inner.evictions.saturating_add(1);
            }
        }
        if inner.total_bytes.saturating_add(output.len()) > self.max_bytes {
            return;
        }
        inner.total_bytes = inner.total_bytes.saturating_add(output.len());
        inner.entries.insert(key.clone(), output.to_vec());
        inner.order.push_back(key.clone());
    }
}

#[derive(Serialize, Deserialize)]
struct CachedInferenceEnvelope<T> {
    schema_version: u32,
    fingerprint: String,
    model_version: String,
    params_hash: String,
    output: T,
}

/// Serializes a completed stage output with version/key metadata into a bounded JSON payload.
pub(crate) fn encode_cached_output<T: Serialize>(
    key: &InferenceCacheKey,
    output: &T,
) -> Option<Vec<u8>> {
    let envelope: CachedInferenceEnvelope<&T> = CachedInferenceEnvelope {
        schema_version: INFERENCE_CACHE_SCHEMA_VERSION,
        fingerprint: key.fingerprint.clone(),
        model_version: key.model_version.clone(),
        params_hash: key.params_hash.clone(),
        output,
    };
    let bytes = serde_json::to_vec(&envelope).ok()?;
    (bytes.len() <= INFERENCE_CACHE_MAX_ENTRY_BYTES).then_some(bytes)
}

/// Decodes and validates a cached stage output against its key and caller validation closure.
pub(crate) fn decode_cached_output<T: DeserializeOwned>(
    key: &InferenceCacheKey,
    bytes: &[u8],
    validate: impl FnOnce(&T) -> bool,
) -> Option<T> {
    if bytes.is_empty() || bytes.len() > INFERENCE_CACHE_MAX_ENTRY_BYTES {
        return None;
    }
    let envelope: CachedInferenceEnvelope<T> = serde_json::from_slice(bytes).ok()?;
    if envelope.schema_version != INFERENCE_CACHE_SCHEMA_VERSION
        || envelope.fingerprint != key.fingerprint
        || envelope.model_version != key.model_version
        || envelope.params_hash != key.params_hash
    {
        return None;
    }
    validate(&envelope.output).then_some(envelope.output)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(fingerprint: &str, stage: InferenceStage) -> InferenceCacheKey {
        InferenceCacheKey::new(fingerprint, stage)
    }

    #[test]
    fn cache_keys_include_stage_model_version_and_params() {
        let rhythm = key("abc", InferenceStage::Rhythm);
        let style = key("abc", InferenceStage::Style);
        assert_eq!(rhythm.stage, InferenceStage::Rhythm);
        assert_eq!(rhythm.model_version, crate::MODELS_VERSION);
        assert_eq!(rhythm.params_hash, InferenceStage::Rhythm.params_hash());
        assert_ne!(rhythm, style);
        assert_ne!(rhythm.params_hash, style.params_hash);
        assert_ne!(rhythm, key("def", InferenceStage::Rhythm));
        assert_ne!(
            rhythm.clone(),
            rhythm.clone().with_model_version("other-model")
        );
        assert_ne!(
            rhythm.clone(),
            rhythm.clone().with_params_hash("other-params")
        );
        assert_eq!(
            serde_json::to_string(&InferenceStage::Rhythm).expect("serialize"),
            "\"rhythm\""
        );
    }

    #[test]
    fn cached_payload_roundtrips_and_rejects_version_mismatch() {
        let cache_key = key("fingerprint-1", InferenceStage::Rhythm);
        let output = serde_json::json!({"bpm": 128.0, "beats": [0.5, 1.0]});
        let bytes = encode_cached_output(&cache_key, &output).expect("encode");
        let decoded: serde_json::Value =
            decode_cached_output(&cache_key, &bytes, |_| true).expect("decode");
        assert_eq!(decoded, output);
        assert!(decode_cached_output::<serde_json::Value>(&cache_key, &bytes, |_| false).is_none());

        let other_model = cache_key.clone().with_model_version("other-model");
        assert!(
            decode_cached_output::<serde_json::Value>(&other_model, &bytes, |_| true).is_none()
        );
        let other_params = cache_key.clone().with_params_hash("other-params");
        assert!(
            decode_cached_output::<serde_json::Value>(&other_params, &bytes, |_| true).is_none()
        );
        let other_fingerprint = key("fingerprint-2", InferenceStage::Rhythm);
        assert!(
            decode_cached_output::<serde_json::Value>(&other_fingerprint, &bytes, |_| true)
                .is_none()
        );
        assert!(decode_cached_output::<serde_json::Value>(&cache_key, &[], |_| true).is_none());
        assert!(
            decode_cached_output::<serde_json::Value>(&cache_key, b"not-json", |_| true).is_none()
        );
    }

    #[test]
    fn memory_cache_hits_misses_and_lru_eviction_respect_byte_cap() {
        let cache = MemoryInferenceCache::new(10);
        let first = key("one", InferenceStage::Rhythm);
        let second = key("two", InferenceStage::Style);
        assert!(cache.get(&first).is_none());
        cache.put(&first, b"12345");
        cache.put(&second, b"67890");
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 10);
        // Touch `first` so `second` becomes the least recently used entry.
        assert_eq!(cache.get(&first).as_deref(), Some(&b"12345"[..]));
        let third = key("three", InferenceStage::Rhythm);
        cache.put(&third, b"abcde");
        assert_eq!(cache.len(), 2);
        assert!(cache.total_bytes() <= 10);
        assert!(cache.get(&second).is_none());
        assert_eq!(cache.get(&first).as_deref(), Some(&b"12345"[..]));
        assert_eq!(cache.get(&third).as_deref(), Some(&b"abcde"[..]));

        let stats = cache.stats();
        assert_eq!(stats.hits, 3);
        assert_eq!(stats.entries, 2);
        assert_eq!(stats.max_bytes, 10);
        assert!(stats.evictions >= 1);

        // Oversized entries are ignored without evicting everything.
        let huge = key("huge", InferenceStage::Style);
        cache.put(&huge, b"01234567890");
        assert!(cache.get(&huge).is_none());
        assert_eq!(cache.len(), 2);

        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
    }
}
