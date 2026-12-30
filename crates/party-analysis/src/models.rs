//! Process-wide lazy ONNX model registry shared by all analysis lanes.
//!
//! [`SharedModels`] is keyed by `(models_dir, models_version)`. Models are downloaded and
//! checksum-validated once per key, held lazily and serialized through a single inference budget
//! (a shared bounded Rayon pool plus a single execution gate in the caller) so concurrent lanes
//! cannot duplicate sessions or oversubscribe CPU. Bootstrap failures are stored and reported
//! without retrying on every track; resetting/reconfiguring clears the stored failure and loads
//! lazily on the next request.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::Duration;

use beat_this::{BeatThis, RtenRuntime, Runtime};
use sha2::{Digest, Sha256};

pub(crate) type RtenModel = <RtenRuntime as Runtime>::Model;
pub(crate) type BeatEngine = BeatThis<RtenModel>;

/// Upper bound for a downloaded or cached ONNX model file.
pub(crate) const MAX_MODEL_BYTES: u64 = 256 * 1024 * 1024;

const BEAT_MODEL_FILE: &str = "beat_this_small.onnx";
const BEAT_MODEL_URL: &str =
    "https://raw.githubusercontent.com/danigb/beat-this-rs/main/models/beat_this_small.onnx";
const BEAT_MODEL_SHA: &str = "a5f8d39d989f31859454ba27afe61c5317ca95e4d9373e6853e5361b8937172f";

const MEL_MODEL_FILE: &str = "mel_spectrogram.onnx";
const MEL_MODEL_URL: &str =
    "https://raw.githubusercontent.com/danigb/beat-this-rs/main/models/mel_spectrogram.onnx";
const MEL_MODEL_SHA: &str = "fdd59e65c515331308e4c8841edf99972deca646bdf6197744c2a5b7755e3de9";

const PANNS_MODEL_FILE: &str = "panns_mnv2.onnx";
const PANNS_MODEL_URL: &str =
    "https://huggingface.co/minhducjp/webdonhac-models/resolve/main/panns_mnv2.onnx";
const PANNS_MODEL_SHA: &str = "1e6724b3242f247d16c8e08e3706d54ee1475220c6cc291d07132a4d284671bd";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ModelRegistryKey {
    models_dir: PathBuf,
    models_version: String,
}

/// Diagnostics for a shared model entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedModelsStats {
    /// Number of bootstrap attempts (download/checksum/load).
    pub load_attempts: u64,
    /// Number of completed loads without a stored error.
    pub successful_loads: u64,
    /// Number of explicit resets.
    pub resets: u64,
    /// Whether a Beat This! engine is currently loaded.
    pub beat_engine_loaded: bool,
    /// Whether a PANNs model is currently loaded.
    pub panns_model_loaded: bool,
    /// Last bootstrap error, if any.
    pub error: Option<String>,
}

#[derive(Default)]
struct ModelLoadOutcome {
    beat_engine: Option<BeatEngine>,
    panns_model: Option<RtenModel>,
    error: Option<String>,
    cancelled: bool,
}

#[derive(Default)]
struct SharedModelsInner {
    attempted: bool,
    beat_engine: Option<BeatEngine>,
    panns_model: Option<RtenModel>,
    error: Option<String>,
    load_attempts: u64,
    successful_loads: u64,
    resets: u64,
}

/// Lazily loaded model sessions shared by every [`crate::AnalysisEngine`] using the same
/// `(models_dir, models_version)` pair.
pub struct SharedModels {
    key: ModelRegistryKey,
    inner: Mutex<SharedModelsInner>,
}

impl std::fmt::Debug for SharedModels {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SharedModels")
            .field("models_dir", &self.key.models_dir)
            .field("models_version", &self.key.models_version)
            .finish_non_exhaustive()
    }
}

static MODEL_REGISTRY: OnceLock<Mutex<HashMap<ModelRegistryKey, Arc<SharedModels>>>> =
    OnceLock::new();

fn registry() -> &'static Mutex<HashMap<ModelRegistryKey, Arc<SharedModels>>> {
    MODEL_REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn shared_models_for(models_dir: &Path, models_version: &str) -> Arc<SharedModels> {
    let key = ModelRegistryKey {
        models_dir: models_dir.to_path_buf(),
        models_version: models_version.to_owned(),
    };
    let mut registry = registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    registry
        .entry(key.clone())
        .or_insert_with(|| Arc::new(SharedModels::new(key)))
        .clone()
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn cancelled_error() -> String {
    crate::ANALYSIS_CANCELLED_ERROR.to_owned()
}

fn lock_cancellable<'a, T>(
    mutex: &'a Mutex<T>,
    cancel: Option<&AtomicBool>,
) -> Result<MutexGuard<'a, T>, &'static str> {
    loop {
        if is_cancelled(cancel) {
            return Err(crate::ANALYSIS_CANCELLED_ERROR);
        }
        match mutex.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

impl SharedModels {
    fn new(key: ModelRegistryKey) -> Self {
        Self {
            key,
            inner: Mutex::new(SharedModelsInner::default()),
        }
    }

    /// Models directory backing this registry entry.
    #[must_use]
    pub fn models_dir(&self) -> &Path {
        &self.key.models_dir
    }

    /// Models version tag backing this registry entry.
    #[must_use]
    pub fn models_version(&self) -> &str {
        &self.key.models_version
    }

    /// Last model bootstrap error, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .error
            .clone()
    }

    /// Snapshot of load/reset diagnostics.
    #[must_use]
    pub fn stats(&self) -> SharedModelsStats {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        SharedModelsStats {
            load_attempts: inner.load_attempts,
            successful_loads: inner.successful_loads,
            resets: inner.resets,
            beat_engine_loaded: inner.beat_engine.is_some(),
            panns_model_loaded: inner.panns_model.is_some(),
            error: inner.error.clone(),
        }
    }

    /// Resets this registry entry so the next request reloads models lazily.
    pub fn reset(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.attempted = false;
        inner.beat_engine = None;
        inner.panns_model = None;
        inner.error = None;
        inner.resets = inner.resets.saturating_add(1);
    }

    /// Ensures models are loaded once for this key, observing cooperative cancellation.
    pub(crate) fn ensure_loaded(&self, cancel: Option<&AtomicBool>) {
        self.ensure_with_loader(cancel, load_models_from_dir);
    }

    fn ensure_with_loader<F>(&self, cancel: Option<&AtomicBool>, loader: F)
    where
        F: FnOnce(&Path, Option<&AtomicBool>) -> ModelLoadOutcome,
    {
        if is_cancelled(cancel) {
            return;
        }
        let mut inner = match lock_cancellable(&self.inner, cancel) {
            Ok(guard) => guard,
            Err(_) => return,
        };
        if inner.attempted || is_cancelled(cancel) {
            return;
        }
        // Mark attempted once so a slow/failed bootstrap does not retry on every track. A
        // cancelled attempt clears it below so the next analysis can retry.
        inner.attempted = true;
        inner.error = None;
        inner.load_attempts = inner.load_attempts.saturating_add(1);

        let outcome = loader(&self.key.models_dir, cancel);
        if outcome.cancelled || is_cancelled(cancel) {
            inner.attempted = false;
            inner.beat_engine = None;
            inner.panns_model = None;
            inner.error = Some(cancelled_error());
            return;
        }
        if outcome.error.is_none() {
            inner.successful_loads = inner.successful_loads.saturating_add(1);
        }
        inner.beat_engine = outcome.beat_engine;
        inner.panns_model = outcome.panns_model;
        inner.error = outcome.error;
    }

    /// Runs `task` with exclusive access to the loaded model sessions (serializing inference
    /// across all lanes sharing this registry entry). Waits cooperatively for cancellation.
    pub(crate) fn with_loaded<R>(
        &self,
        cancel: Option<&AtomicBool>,
        task: impl FnOnce(&mut Option<BeatEngine>, &mut Option<RtenModel>) -> R,
    ) -> Result<R, String> {
        let mut inner = lock_cancellable(&self.inner, cancel).map_err(|_| cancelled_error())?;
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        let SharedModelsInner {
            beat_engine,
            panns_model,
            ..
        } = &mut *inner;
        Ok(task(beat_engine, panns_model))
    }

    #[cfg(test)]
    fn attempted_for_tests(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .attempted
    }
}

fn load_models_from_dir(dir: &Path, cancel: Option<&AtomicBool>) -> ModelLoadOutcome {
    let mut outcome = ModelLoadOutcome::default();
    if is_cancelled(cancel) {
        outcome.cancelled = true;
        return outcome;
    }
    let result = (|| -> Result<(PathBuf, PathBuf, PathBuf), String> {
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        fs::create_dir_all(dir).map_err(|error| format!("cannot create models dir: {error}"))?;
        let beat = ensure_model(dir, BEAT_MODEL_FILE, BEAT_MODEL_URL, BEAT_MODEL_SHA, cancel)?;
        let mel = ensure_model(dir, MEL_MODEL_FILE, MEL_MODEL_URL, MEL_MODEL_SHA, cancel)?;
        let panns = ensure_model(
            dir,
            PANNS_MODEL_FILE,
            PANNS_MODEL_URL,
            PANNS_MODEL_SHA,
            cancel,
        )?;
        Ok((beat, mel, panns))
    })();
    if is_cancelled(cancel) {
        outcome.cancelled = true;
        return outcome;
    }
    let (beat_path, mel_path, panns_path) = match result {
        Ok(paths) => paths,
        Err(error) => {
            outcome.error = Some(error);
            return outcome;
        }
    };
    match BeatThis::<RtenModel>::new(&RtenRuntime, &mel_path, &beat_path) {
        Ok(engine) => outcome.beat_engine = Some(engine),
        Err(error) => {
            outcome.error = Some(format!("beat-this model load failed: {error}"));
        }
    }
    if is_cancelled(cancel) {
        outcome.cancelled = true;
        return outcome;
    }
    match RtenRuntime.load_model(&panns_path) {
        Ok(model) => outcome.panns_model = Some(model),
        Err(error) => {
            let message = format!("panns model load failed: {error}");
            if let Some(existing) = outcome.error.as_mut() {
                existing.push_str("; ");
                existing.push_str(&message);
            } else {
                outcome.error = Some(message);
            }
        }
    }
    if is_cancelled(cancel) {
        outcome.cancelled = true;
        outcome.beat_engine = None;
        outcome.panns_model = None;
        outcome.error = None;
    }
    outcome
}

fn ensure_model(
    dir: &Path,
    name: &str,
    url: &str,
    sha256: &str,
    cancel: Option<&AtomicBool>,
) -> Result<PathBuf, String> {
    if is_cancelled(cancel) {
        return Err(cancelled_error());
    }
    let path = dir.join(name);
    if path.is_file() {
        let metadata =
            fs::metadata(&path).map_err(|error| format!("cannot read model {name}: {error}"))?;
        if metadata.len() > MAX_MODEL_BYTES {
            let _ = fs::remove_file(&path);
        } else {
            let bytes =
                fs::read(&path).map_err(|error| format!("cannot read model {name}: {error}"))?;
            if sha256_hex(&bytes) == sha256 {
                return Ok(path);
            }
            let _ = fs::remove_file(&path);
        }
    }
    if is_cancelled(cancel) {
        return Err(cancelled_error());
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| format!("model download failed ({name}): {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "model download failed ({name}): HTTP {}",
            response.status().as_u16()
        ));
    }
    if is_cancelled(cancel) {
        return Err(cancelled_error());
    }
    let mut bytes = Vec::new();
    let mut reader = response.body_mut().as_reader();
    let mut buf = [0_u8; 64 * 1024];
    loop {
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        let read = reader
            .read(&mut buf)
            .map_err(|error| format!("model download read failed ({name}): {error}"))?;
        if read == 0 {
            break;
        }
        if (bytes.len() as u64).saturating_add(read as u64) > MAX_MODEL_BYTES {
            return Err(format!("model download too large ({name})"));
        }
        bytes.extend_from_slice(&buf[..read]);
    }
    if is_cancelled(cancel) {
        return Err(cancelled_error());
    }
    if sha256_hex(&bytes) != sha256 {
        return Err(format!("model checksum mismatch ({name})"));
    }
    if is_cancelled(cancel) {
        return Err(cancelled_error());
    }
    let tmp = dir.join(format!("{name}.part"));
    fs::write(&tmp, &bytes).map_err(|error| format!("cannot write model {name}: {error}"))?;
    if let Err(error) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot install model {name}: {error}"));
    }
    Ok(path)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn isolated(dir: &Path) -> SharedModels {
        SharedModels::new(ModelRegistryKey {
            models_dir: dir.to_path_buf(),
            models_version: crate::MODELS_VERSION.to_owned(),
        })
    }

    #[test]
    fn registry_shares_entries_by_directory_and_version_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = shared_models_for(dir.path(), "v1");
        let second = shared_models_for(dir.path(), "v1");
        assert!(Arc::ptr_eq(&first, &second));
        let other_version = shared_models_for(dir.path(), "v2");
        assert!(!Arc::ptr_eq(&first, &other_version));
        let other_dir = tempfile::tempdir().expect("tempdir");
        let other_directory = shared_models_for(other_dir.path(), "v1");
        assert!(!Arc::ptr_eq(&first, &other_directory));
        assert_eq!(first.models_dir(), dir.path());
        assert_eq!(first.models_version(), "v1");
    }

    #[test]
    fn lazy_load_attempts_once_and_failed_bootstrap_is_not_retried_until_reset() {
        let dir = tempfile::tempdir().expect("tempdir");
        let models = isolated(dir.path());
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let loader_calls = Arc::clone(&calls);
        models.ensure_with_loader(None, move |_, _| {
            loader_calls.fetch_add(1, Ordering::SeqCst);
            ModelLoadOutcome {
                error: Some("bootstrap failed".to_owned()),
                ..ModelLoadOutcome::default()
            }
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let stats = models.stats();
        assert_eq!(stats.load_attempts, 1);
        assert_eq!(stats.successful_loads, 0);
        assert_eq!(stats.error.as_deref(), Some("bootstrap failed"));
        assert_eq!(models.error().as_deref(), Some("bootstrap failed"));

        // A second call reuses the stored failure instead of retrying per track.
        let loader_calls = Arc::clone(&calls);
        models.ensure_with_loader(None, move |_, _| {
            loader_calls.fetch_add(1, Ordering::SeqCst);
            ModelLoadOutcome::default()
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(models.stats().load_attempts, 1);
        assert_eq!(models.error().as_deref(), Some("bootstrap failed"));

        models.reset();
        assert_eq!(models.error(), None);
        let loader_calls = Arc::clone(&calls);
        models.ensure_with_loader(None, move |_, _| {
            loader_calls.fetch_add(1, Ordering::SeqCst);
            ModelLoadOutcome::default()
        });
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let stats = models.stats();
        assert_eq!(stats.load_attempts, 2);
        assert_eq!(stats.successful_loads, 1);
        assert_eq!(stats.resets, 1);
        assert_eq!(stats.error, None);
    }

    #[test]
    fn cancellation_clears_attempted_state_so_next_call_can_retry() {
        let dir = tempfile::tempdir().expect("tempdir");
        let models = isolated(dir.path());
        let cancel = AtomicBool::new(true);
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let loader_calls = Arc::clone(&calls);
        models.ensure_with_loader(Some(&cancel), move |_, _| {
            loader_calls.fetch_add(1, Ordering::SeqCst);
            ModelLoadOutcome::default()
        });
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(models.stats().load_attempts, 0);

        let cancel = AtomicBool::new(false);
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let loader_calls = Arc::clone(&calls);
        models.ensure_with_loader(Some(&cancel), move |_, cancel_arg| {
            loader_calls.fetch_add(1, Ordering::SeqCst);
            if let Some(flag) = cancel_arg {
                flag.store(true, Ordering::SeqCst);
            }
            ModelLoadOutcome {
                cancelled: true,
                ..ModelLoadOutcome::default()
            }
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            models.error().as_deref(),
            Some(crate::ANALYSIS_CANCELLED_ERROR)
        );

        // Cancellation leaves retry allowed; a fresh successful attempt clears the error.
        let loader_calls = Arc::clone(&calls);
        models.ensure_with_loader(None, move |_, _| {
            loader_calls.fetch_add(1, Ordering::SeqCst);
            ModelLoadOutcome::default()
        });
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(models.attempted_for_tests());
        assert_eq!(models.error(), None);
    }

    #[test]
    fn with_loaded_serializes_and_observes_cancellation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let models = isolated(dir.path());
        let empty = models
            .with_loaded(None, |beat, panns| beat.is_none() && panns.is_none())
            .expect("loaded guard");
        assert!(empty);
        let cancel = AtomicBool::new(true);
        let result = models.with_loaded(Some(&cancel), |_, _| false);
        assert_eq!(result, Err(crate::ANALYSIS_CANCELLED_ERROR.to_owned()));
    }
}
