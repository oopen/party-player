//! Local analysis pipeline for party-player.
//!
//! - **Beat This!** (ONNX via rten) for beats, downbeats, tempo and grid confidence.
//! - **PANNs MobileNetV2 AudioSet** (ONNX via rten) for style probabilities and tags.
//! - **Pure-Rust DSP** fallback for energy, brightness, bass and onset-autocorrelation BPM.
//! - **ReccoBeats** optional/default enrichment (catalogue features) with cache and circuit breaker.
//! - Validated `.analysis.v1` JSON sidecar (schema v2) cached next to the audio file.

pub mod audio;
pub use audio::ReaderInput;
pub mod cache;
pub mod dsp;
mod key;
mod models;
pub mod reccobeats;
mod scheduling;
pub mod waveform;

pub use cache::{
    INFERENCE_CACHE_SCHEMA_VERSION, InferenceCache, InferenceCacheKey, InferenceCacheStats,
    InferenceStage, MEMORY_INFERENCE_CACHE_DEFAULT_BYTES, MemoryInferenceCache,
};
pub use models::{SharedModels, SharedModelsStats};
pub use scheduling::{
    ANALYSIS_PRIORITY_BACKGROUND_RANK, ANALYSIS_PRIORITY_FOREGROUND_RANK,
    ANALYSIS_PRIORITY_MANUAL_RANK, AnalysisPriority, BACKGROUND_ANALYSIS_COOLDOWN_MS,
    BACKGROUND_NICE, BackgroundAnalysisContext, BackgroundAnalysisDecision,
    BackgroundAnalysisPause, PowerState, background_analysis_cooldown,
    can_start_background_analysis, check_cancel, cooperative_yield, lower_current_thread_priority,
    should_cancel_background_analysis, spawn_low_priority,
};
pub use waveform::{
    WAVEFORM_BLOB_HEADER_BYTES, WAVEFORM_BLOB_VERSION, WAVEFORM_DEFAULT_BINS, WAVEFORM_MAX_BINS,
    WAVEFORM_MIN_BINS, WaveformBlob, decode_waveform_blob, decode_waveform_blob_for_file_size,
    encode_waveform_blob, valid_waveform_peaks,
};

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use beat_this::{Model, Tensor, calculate_bpm};
use party_core::TrackFeatures;
use serde::{Deserialize, Serialize};

use crate::models::{BeatEngine, RtenModel, shared_models_for};
use crate::reccobeats::{ReccoClient, ReccoFeatures};

/// Sidecar schema version.
pub const ANALYSIS_VERSION: u32 = 2;

/// Error message returned when cooperative local analysis cancellation is observed.
pub const ANALYSIS_CANCELLED_ERROR: &str = "analysis cancelled";

/// Model/dependency version tag stored in the sidecar; bumping it invalidates local caches.
/// Android captures fewer style windows, so its sidecars are versioned separately from desktop.
#[cfg(target_os = "android")]
pub const MODELS_VERSION: &str = "beat-this-small0+panns-mnv2-rten1+full-window-v6-android";
/// Desktop model/dependency version tag stored in the sidecar.
#[cfg(not(target_os = "android"))]
pub const MODELS_VERSION: &str = "beat-this-small0+panns-mnv2-rten1+full-window-v6";

/// Progress stages reported by [`AnalysisEngine::analyze_file_with_cache_and_progress`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisStage {
    Decoding,
    Dsp,
    Rhythm,
    Style,
    Metadata,
    Done,
}

impl AnalysisStage {
    /// Stable stage identifier for logs/telemetry.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decoding => "decoding",
            Self::Dsp => "dsp",
            Self::Rhythm => "rhythm",
            Self::Style => "style",
            Self::Metadata => "metadata",
            Self::Done => "done",
        }
    }

    /// Coarse progress fraction associated with this stage.
    #[must_use]
    pub fn progress(self) -> f32 {
        match self {
            Self::Decoding => 0.05,
            Self::Dsp => 0.25,
            Self::Rhythm => 0.60,
            Self::Style => 0.90,
            Self::Metadata => 0.96,
            Self::Done => 1.0,
        }
    }
}

/// Upper bound for reading an analysis sidecar JSON cache.
const MAX_SIDECAR_BYTES: u64 = 2 * 1024 * 1024;
/// Upper bound for cached beat/downbeat timestamps to reject corrupt sidecars.
const MAX_CACHED_GRID_POINTS: usize = 200_000;
/// Upper bound for Camelot/key strings in sidecars.
const MAX_KEY_STRING_BYTES: usize = 16;
/// Upper bound for verbose key name strings in sidecars.
const MAX_KEY_NAME_BYTES: usize = 32;
/// Tolerance used when merging beat/downbeat grids from intro and outro windows.
const GRID_DEDUP_TOLERANCE_SECS: f32 = 0.05;
/// Upper bound for intra-inference Rayon worker threads on desktop hosts.
const MAX_DESKTOP_INFERENCE_THREADS: usize = 2;

/// Number of Rayon worker threads used for local ONNX inference.
///
/// Mobile stays single-threaded; desktop uses at most two workers and leaves at least one
/// logical core free so playback and UI stay responsive under CPU pressure.
fn inference_thread_count() -> usize {
    #[cfg(target_os = "android")]
    {
        1
    }
    #[cfg(not(target_os = "android"))]
    {
        let cores = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1);
        if cores <= 2 {
            1
        } else {
            MAX_DESKTOP_INFERENCE_THREADS.min(cores - 1)
        }
    }
}

fn build_inference_pool() -> Option<rayon::ThreadPool> {
    let threads = inference_thread_count();
    match rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|index| format!("party-analysis-{index}"))
        .start_handler(|_| {
            let _ = lower_current_thread_priority();
        })
        .build()
    {
        Ok(pool) => Some(pool),
        Err(error) => {
            eprintln!("analysis inference pool unavailable ({threads} threads): {error}");
            None
        }
    }
}

static SHARED_INFERENCE_POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();

fn inference_pool() -> Option<&'static rayon::ThreadPool> {
    SHARED_INFERENCE_POOL
        .get_or_init(build_inference_pool)
        .as_ref()
}

fn run_in_inference_pool<R: Send>(task: impl FnOnce() -> R + Send) -> R {
    match inference_pool() {
        Some(pool) => pool.install(task),
        None => task(),
    }
}

static INFERENCE_GATE: OnceLock<Mutex<()>> = OnceLock::new();

/// Serializes ONNX inference across all lanes/model registries so concurrent analysis cannot
/// oversubscribe the shared bounded inference pool. Waiting observes cancellation.
fn lock_inference_gate(
    cancel: Option<&AtomicBool>,
) -> Result<MutexGuard<'static, ()>, &'static str> {
    let gate = INFERENCE_GATE.get_or_init(|| Mutex::new(()));
    loop {
        if is_cancelled(cancel) {
            return Err(ANALYSIS_CANCELLED_ERROR);
        }
        match gate.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn cancelled_error() -> String {
    ANALYSIS_CANCELLED_ERROR.to_owned()
}

const AUIDOSET_LABELS: &str = include_str!("../assets/audioset_labels.txt");

/// Runtime options for the analysis engine.
#[derive(Clone, Debug)]
pub struct AnalysisOptions {
    /// Directory where ONNX models are downloaded/cached.
    pub models_dir: PathBuf,
    /// Enable remote ReccoBeats catalogue enrichment (default in Master: true).
    pub reccobeats_enabled: bool,
    /// Enable local Beat This!/PANNs ONNX inference when model files can be obtained.
    pub local_models_enabled: bool,
    /// Reserved for explicit user consent to upload 30s clips; currently unused (catalogue-only).
    pub allow_audio_upload: bool,
}

impl AnalysisOptions {
    /// Default options rooted at `models_dir`.
    #[must_use]
    pub fn new(models_dir: impl Into<PathBuf>) -> Self {
        Self {
            models_dir: models_dir.into(),
            reccobeats_enabled: true,
            local_models_enabled: true,
            allow_audio_upload: false,
        }
    }
}

/// Serialized per-track analysis sidecar and runtime feature source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackAnalysisData {
    pub version: u32,
    pub file_size: u64,
    pub models_version: String,
    pub duration_secs: f64,
    pub bpm: Option<f64>,
    pub bpm_confidence: f32,
    pub beats: Vec<f32>,
    pub downbeats: Vec<f32>,
    pub intro_cue_secs: Option<f64>,
    pub outro_cue_secs: Option<f64>,
    pub energy: Option<f32>,
    pub low_band_energy: f32,
    pub brightness: f32,
    pub style_scores: Vec<f32>,
    pub style_vector: Vec<f32>,
    pub style_tags: Vec<String>,
    pub confidence: f32,
    pub source: String,
    /// Normalized energy of the track intro (first ~15 s).
    #[serde(default)]
    pub intro_energy: Option<f32>,
    /// Normalized energy of the track outro (last ~15 s).
    #[serde(default)]
    pub outro_energy: Option<f32>,
    /// Full-track normalized energy curve sampled at ~2 Hz (capped at 4096 points).
    #[serde(default)]
    pub energy_curve: Vec<f32>,
    /// Full-track RMS level estimate in dBFS.
    #[serde(default)]
    pub rms_dbfs: Option<f32>,
    /// Full-track sample peak in dBFS.
    #[serde(default)]
    pub peak_dbfs: Option<f32>,
    /// EBU R128 integrated loudness in LUFS when measured (schema v2 additive).
    #[serde(default)]
    pub integrated_lufs: Option<f32>,
    /// 4x oversampled true peak in dBTP when measured (schema v2 additive).
    #[serde(default)]
    pub true_peak_dbfs: Option<f32>,
    /// Loudness measurement algorithm version when measured (schema v2 additive).
    #[serde(default)]
    pub loudness_version: Option<u32>,
    /// Camelot key code (for example `8A` / `8B`) when confidently detected.
    #[serde(default)]
    pub key_camelot: Option<String>,
    /// Musical key name (for example `A minor`) when confidently detected.
    #[serde(default)]
    pub key_name: Option<String>,
    /// Key-estimation confidence in `0.0..=1.0`.
    #[serde(default)]
    pub key_confidence: Option<f32>,
    /// Vocal likelihood in `0.0..=1.0` derived from PANNs labels.
    #[serde(default)]
    pub vocal_score: Option<f32>,
    /// Raw tempo estimate before octave normalization (e.g. 75 BPM normalized to 150 BPM).
    #[serde(default)]
    pub bpm_raw: Option<f64>,
    /// Other plausible octave tempos (half/double/raw) used for transition matching.
    #[serde(default)]
    pub bpm_alternates: Vec<f64>,
    /// Deterministic fingerprint of the decoded normalized PCM feed + window config.
    #[serde(default)]
    pub audio_fingerprint: Option<String>,
}

impl Default for TrackAnalysisData {
    fn default() -> Self {
        Self {
            version: ANALYSIS_VERSION,
            file_size: 0,
            models_version: MODELS_VERSION.to_owned(),
            duration_secs: 0.0,
            bpm: None,
            bpm_confidence: 0.0,
            beats: Vec::new(),
            downbeats: Vec::new(),
            intro_cue_secs: None,
            outro_cue_secs: None,
            energy: None,
            low_band_energy: 0.0,
            brightness: 0.0,
            style_scores: Vec::new(),
            style_vector: Vec::new(),
            style_tags: Vec::new(),
            confidence: 0.0,
            source: "none".to_owned(),
            intro_energy: None,
            outro_energy: None,
            energy_curve: Vec::new(),
            rms_dbfs: None,
            peak_dbfs: None,
            integrated_lufs: None,
            true_peak_dbfs: None,
            loudness_version: None,
            key_camelot: None,
            key_name: None,
            key_confidence: None,
            vocal_score: None,
            bpm_raw: None,
            bpm_alternates: Vec::new(),
            audio_fingerprint: None,
        }
    }
}

impl TrackAnalysisData {
    /// Converts the stored analysis to scheduler ordering features.
    #[must_use]
    pub fn to_track_features(&self) -> TrackFeatures {
        TrackFeatures {
            bpm: self.bpm,
            bpm_confidence: self.bpm_confidence,
            style_vector: self.style_vector.clone(),
            style_tags: self.style_tags.clone(),
            energy: self.energy,
            intro_cut_secs: None,
            outro_cut_secs: None,
            confidence: self.confidence,
            source: self.source.clone(),
        }
    }

    /// Whether the record carries useful local analysis data.
    #[must_use]
    pub fn has_local_analysis(&self) -> bool {
        self.source.contains("local") || self.bpm.is_some() || !self.style_vector.is_empty()
    }
}

/// Builds the deterministic loudness/gain cache key for an analysis record.
///
/// The content fingerprint prefers the explicit `fingerprint` argument (for example from the
/// waveform/analysis row or decoded audio) and falls back to the record's stored audio
/// fingerprint. Returns `None` when no content fingerprint is available.
#[must_use]
pub fn gain_cache_key_for_analysis(
    record: &TrackAnalysisData,
    track_key: &str,
    fingerprint: Option<&str>,
) -> Option<party_audio::GainCacheKey> {
    let fingerprint = fingerprint
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            record
                .audio_fingerprint
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })?;
    let loudness_version = record
        .loudness_version
        .unwrap_or(party_audio::LOUDNESS_ALGORITHM_VERSION);
    Some(party_audio::GainCacheKey::new(
        track_key,
        fingerprint,
        record.file_size,
        record.version,
        record.models_version.clone(),
        loudness_version,
    ))
}

/// Derives a deterministic cached loudness/gain entry from DSP analysis outputs.
///
/// Returns the cache key (with explicit target/ceiling parameters) and computed plan; returns
/// `None` when the record has no usable content fingerprint.
#[must_use]
pub fn cached_gain_for_analysis(
    record: &TrackAnalysisData,
    track_key: &str,
    fingerprint: Option<&str>,
    params: &party_audio::GainParams,
) -> Option<(party_audio::GainCacheKey, party_audio::CachedGain)> {
    let key = gain_cache_key_for_analysis(record, track_key, fingerprint)?.with_parameters(params);
    let measurement = party_audio::LoudnessMeasurement {
        integrated_lufs: record.integrated_lufs,
        true_peak_dbfs: record.true_peak_dbfs,
        sample_peak_dbfs: record.peak_dbfs,
        algorithm_version: record
            .loudness_version
            .unwrap_or(party_audio::LOUDNESS_ALGORITHM_VERSION),
    };
    let plan = party_audio::calculate_gain_plan_with(
        &measurement,
        record.rms_dbfs,
        record.peak_dbfs,
        params,
    );
    Some((key, party_audio::CachedGain::new(measurement, plan)))
}

enum AnalysisMedia<'a> {
    Path(&'a Path),
    Reader(&'a ReaderInput),
}

/// Result of an analysis pass including the waveform produced by the same single decode.
#[derive(Clone, Debug, PartialEq)]
pub struct AnalysisOutcome {
    /// Analyzed track record (sidecar schema v2).
    pub data: TrackAnalysisData,
    /// Waveform peaks/duration captured during the same decode pass, or `None` on sidecar hit.
    pub waveform: Option<party_audio::WaveformAnalysis>,
}

/// Stateful local analysis engine (intended to live behind a single worker/Mutex).
pub struct AnalysisEngine {
    options: AnalysisOptions,
    models: Arc<SharedModels>,
    recco: ReccoClient,
    labels: Vec<String>,
    inference_cache: Option<Arc<dyn InferenceCache>>,
}

impl AnalysisEngine {
    #[must_use]
    pub fn new(options: AnalysisOptions) -> Self {
        let models = shared_models_for(&options.models_dir, MODELS_VERSION);
        Self {
            options,
            models,
            recco: ReccoClient::new(),
            labels: AUIDOSET_LABELS
                .lines()
                .map(|line| line.trim().to_owned())
                .filter(|line| !line.is_empty())
                .collect(),
            inference_cache: None,
        }
    }

    /// Number of threads available to local ONNX inference (shared process-wide pool).
    #[must_use]
    pub fn inference_thread_count(&self) -> usize {
        inference_pool().map_or(1, rayon::ThreadPool::current_num_threads)
    }

    /// Process-shared lazy model registry backing this engine.
    #[must_use]
    pub fn shared_models(&self) -> Arc<SharedModels> {
        Arc::clone(&self.models)
    }

    /// Installs or clears the fingerprint-keyed inference cache backend.
    pub fn set_inference_cache(&mut self, cache: Option<Arc<dyn InferenceCache>>) {
        self.inference_cache = cache;
    }

    /// Builder-style inference cache installation.
    #[must_use]
    pub fn with_inference_cache(mut self, cache: Arc<dyn InferenceCache>) -> Self {
        self.inference_cache = Some(cache);
        self
    }

    /// Returns the last model bootstrap error, if any.
    #[must_use]
    pub fn models_error(&self) -> Option<String> {
        self.models.error()
    }

    /// Updates the model cache directory (used once the Tauri cache path is known).
    pub fn set_models_dir(&mut self, models_dir: impl Into<PathBuf>) {
        self.options.models_dir = models_dir.into();
        self.models = shared_models_for(&self.options.models_dir, MODELS_VERSION);
        self.models.reset();
    }

    /// Enables/disables ReccoBeats lookups at runtime.
    pub fn set_reccobeats_enabled(&mut self, enabled: bool) {
        self.options.reccobeats_enabled = enabled;
    }

    /// Reloads models on the next analysis attempt.
    pub fn reset_models(&mut self) {
        self.models.reset();
    }

    /// Downloads/loads local ONNX models ahead of time so the first queued track does not pay
    /// model bootstrap latency. Safe to call from a background thread; errors remain non-fatal
    /// and are reported through [`Self::models_error`].
    pub fn warm_models(&mut self) {
        self.warm_models_cancellable(None);
    }

    /// Like [`Self::warm_models`], with cooperative cancellation between download/load stages.
    pub fn warm_models_cancellable(&mut self, cancel: Option<&AtomicBool>) {
        if self.options.local_models_enabled {
            self.models.ensure_loaded(cancel);
        }
    }

    /// Fetches ReccoBeats features for metadata (cache/circuit-breaker protected).
    pub fn recco_lookup(&mut self, title: &str, artist: Option<&str>) -> Option<ReccoFeatures> {
        if !self.options.reccobeats_enabled {
            return None;
        }
        self.recco.lookup(title, artist)
    }

    /// Metadata-only analysis (ReccoBeats or neutral defaults) when audio is not cached yet.
    #[must_use]
    pub fn metadata_only(&mut self, title: &str, artist: Option<&str>) -> TrackAnalysisData {
        self.metadata_only_cancellable(title, artist, None)
    }

    /// Like [`Self::metadata_only`], skipping network work when cancellation is requested.
    #[must_use]
    pub fn metadata_only_cancellable(
        &mut self,
        title: &str,
        artist: Option<&str>,
        cancel: Option<&AtomicBool>,
    ) -> TrackAnalysisData {
        let mut data = TrackAnalysisData::default();
        if !is_cancelled(cancel)
            && let Some(recco) = self.recco_lookup(title, artist)
        {
            apply_recco(&mut data, &recco);
            data.source = "reccobeats".to_owned();
            data.confidence = 0.5;
        }
        data
    }

    /// Analyzes an audio file (cached sidecar first), using local models + DSP + ReccoBeats.
    pub fn analyze_file(
        &mut self,
        path: &Path,
        title: &str,
        artist: Option<&str>,
    ) -> Result<TrackAnalysisData, String> {
        self.analyze_file_cancellable(path, title, artist, None)
    }

    /// Analyzes an audio file and returns the full single-decode outcome (including waveform).
    pub fn analyze_file_outcome(
        &mut self,
        path: &Path,
        title: &str,
        artist: Option<&str>,
    ) -> Result<AnalysisOutcome, String> {
        self.analyze_file_outcome_cancellable(path, title, artist, None)
    }

    /// Like [`Self::analyze_file_outcome`], with cooperative cancellation.
    pub fn analyze_file_outcome_cancellable(
        &mut self,
        path: &Path,
        title: &str,
        artist: Option<&str>,
        cancel: Option<&AtomicBool>,
    ) -> Result<AnalysisOutcome, String> {
        self.analyze_file_with_options_and_waveform(
            path, None, title, artist, cancel, None, None, false, true,
        )
    }

    /// Validates and reads a sidecar JSON record for the expected audio file size.
    #[must_use]
    pub fn read_valid_sidecar_file(
        path: &Path,
        expected_file_size: u64,
    ) -> Option<TrackAnalysisData> {
        read_valid_sidecar(path, expected_file_size)
    }

    /// Like [`Self::analyze_file`], with cooperative cancellation.
    ///
    /// Cancellation returns [`ANALYSIS_CANCELLED_ERROR`] and never finalizes or persists an
    /// incomplete sidecar. Partial progress records may still be delivered through the
    /// partial callback while decoding/DSP runs.
    pub fn analyze_file_cancellable(
        &mut self,
        path: &Path,
        title: &str,
        artist: Option<&str>,
        cancel: Option<&AtomicBool>,
    ) -> Result<TrackAnalysisData, String> {
        self.analyze_file_with_cache_and_progress(path, None, title, artist, cancel, None, None)
    }

    /// Full pipeline with optional secondary cache sidecar, stage progress callbacks and
    /// incremental partial results.
    ///
    /// Stage callbacks fire in order: `Decoding`, `Dsp`, `Rhythm`, `Style`, `Metadata`, `Done`.
    /// After the DSP stage a complete DSP-only record is handed to `partial`; further partial
    /// records are emitted after rhythm/style updates once those stages complete. Only the final
    /// record is written atomically to the primary sidecar (and to `cache_sidecar` when given).
    #[allow(clippy::too_many_arguments)]
    pub fn analyze_file_with_cache_and_progress(
        &mut self,
        path: &Path,
        cache_sidecar: Option<&Path>,
        title: &str,
        artist: Option<&str>,
        cancel: Option<&AtomicBool>,
        progress: Option<&mut dyn FnMut(AnalysisStage)>,
        partial: Option<&mut dyn FnMut(&TrackAnalysisData)>,
    ) -> Result<TrackAnalysisData, String> {
        self.analyze_file_with_options(
            path,
            cache_sidecar,
            title,
            artist,
            cancel,
            progress,
            partial,
            false,
            true,
        )
    }

    /// Like [`Self::analyze_file_with_cache_and_progress`], with explicit sidecar policy.
    ///
    /// `force` bypasses valid cached sidecars (used by collection reanalysis) and
    /// `write_primary_sidecar` can be set to `false` so local user folders are never modified;
    /// in that mode only `cache_sidecar` is written.
    #[allow(clippy::too_many_arguments)]
    pub fn analyze_file_with_options(
        &mut self,
        path: &Path,
        cache_sidecar: Option<&Path>,
        title: &str,
        artist: Option<&str>,
        cancel: Option<&AtomicBool>,
        progress: Option<&mut dyn FnMut(AnalysisStage)>,
        partial: Option<&mut dyn FnMut(&TrackAnalysisData)>,
        force: bool,
        write_primary_sidecar: bool,
    ) -> Result<TrackAnalysisData, String> {
        self.analyze_file_with_options_and_waveform(
            path,
            cache_sidecar,
            title,
            artist,
            cancel,
            progress,
            partial,
            force,
            write_primary_sidecar,
        )
        .map(|outcome| outcome.data)
    }

    /// Like [`Self::analyze_file_with_options`], returning both analysis data and waveform peaks
    /// from the same single streaming decode pass.
    #[allow(clippy::too_many_arguments)]
    pub fn analyze_file_with_options_and_waveform(
        &mut self,
        path: &Path,
        cache_sidecar: Option<&Path>,
        title: &str,
        artist: Option<&str>,
        cancel: Option<&AtomicBool>,
        progress: Option<&mut dyn FnMut(AnalysisStage)>,
        partial: Option<&mut dyn FnMut(&TrackAnalysisData)>,
        force: bool,
        write_primary_sidecar: bool,
    ) -> Result<AnalysisOutcome, String> {
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        let metadata = fs::metadata(path).map_err(|error| format!("analysis metadata: {error}"))?;
        let file_size = metadata.len();
        let sidecar = sidecar_path(path);
        self.analyze_media_with_options_and_waveform(
            AnalysisMedia::Path(path),
            file_size,
            Some(&sidecar),
            cache_sidecar,
            title,
            artist,
            cancel,
            progress,
            partial,
            force,
            write_primary_sidecar,
        )
    }

    /// Reader-backed equivalent of [`Self::analyze_file_with_options_and_waveform`] used for
    /// Android SAF documents. No primary sidecar is written next to the audio source; only the
    /// optional app-data cache sidecar and caller-owned database records are persisted.
    #[allow(clippy::too_many_arguments)]
    pub fn analyze_reader_with_options_and_waveform(
        &mut self,
        input: &ReaderInput,
        cache_sidecar: Option<&Path>,
        title: &str,
        artist: Option<&str>,
        cancel: Option<&AtomicBool>,
        progress: Option<&mut dyn FnMut(AnalysisStage)>,
        partial: Option<&mut dyn FnMut(&TrackAnalysisData)>,
        force: bool,
        write_primary_sidecar: bool,
    ) -> Result<AnalysisOutcome, String> {
        self.analyze_media_with_options_and_waveform(
            AnalysisMedia::Reader(input),
            input.byte_len,
            None,
            cache_sidecar,
            title,
            artist,
            cancel,
            progress,
            partial,
            force,
            write_primary_sidecar,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn analyze_media_with_options_and_waveform(
        &mut self,
        media: AnalysisMedia<'_>,
        file_size: u64,
        sidecar: Option<&Path>,
        cache_sidecar: Option<&Path>,
        title: &str,
        artist: Option<&str>,
        cancel: Option<&AtomicBool>,
        mut progress: Option<&mut dyn FnMut(AnalysisStage)>,
        mut partial: Option<&mut dyn FnMut(&TrackAnalysisData)>,
        force: bool,
        write_primary_sidecar: bool,
    ) -> Result<AnalysisOutcome, String> {
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        if !force {
            if let Some(sidecar_path) = sidecar
                && let Some(cached) = Self::read_valid_sidecar_file(sidecar_path, file_size)
            {
                emit_stage(&mut progress, AnalysisStage::Done);
                return Ok(AnalysisOutcome {
                    data: cached,
                    waveform: None,
                });
            }
            if let Some(cache_path) = cache_sidecar
                && let Some(cached) = Self::read_valid_sidecar_file(cache_path, file_size)
            {
                emit_stage(&mut progress, AnalysisStage::Done);
                return Ok(AnalysisOutcome {
                    data: cached,
                    waveform: None,
                });
            }
        }
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }

        let log_timings = std::env::var_os("PARTY_ANALYSIS_TIMINGS").is_some();
        let stage_started = Instant::now();
        emit_stage(&mut progress, AnalysisStage::Decoding);
        let audio = match media {
            AnalysisMedia::Path(path) => audio::load_bounded_audio_cancellable(path, cancel),
            AnalysisMedia::Reader(input) => {
                audio::load_bounded_audio_reader_cancellable(input, cancel)
            }
        };
        let audio = match audio {
            Ok(audio) => audio,
            Err(error) if error == ANALYSIS_CANCELLED_ERROR || is_cancelled(cancel) => {
                return Err(cancelled_error());
            }
            Err(error) => return Err(format!("analysis decode failed: {error}")),
        };
        if log_timings {
            eprintln!(
                "analysis timing: decode={:.2}s",
                stage_started.elapsed().as_secs_f64()
            );
        }
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        let waveform = Some(audio.waveform_analysis(usize::from(waveform::WAVEFORM_DEFAULT_BINS)));
        let fingerprint = audio.fingerprint.clone();

        let dsp_started = Instant::now();
        emit_stage(&mut progress, AnalysisStage::Dsp);
        let dsp_summary = audio.dsp.clone();
        let intro_energy =
            dsp::edge_energy(&audio.intro_32k, audio::TARGET_SAMPLE_RATE, false, 15.0);
        let outro_energy =
            dsp::edge_energy(&audio.outro_32k, audio::TARGET_SAMPLE_RATE, true, 15.0);
        let reference = dsp::reference_energy(&dsp_summary.energy_curve);
        let heuristic_cues = dsp::heuristic_cues_from_windows(
            &audio.intro_32k,
            0.0,
            &audio.outro_32k,
            audio.outro_offset_secs,
            audio::TARGET_SAMPLE_RATE,
            reference,
            cancel,
        );
        let Some(heuristic_cues) = heuristic_cues else {
            return Err(cancelled_error());
        };
        let key_estimate = key::detect_key(&audio.style_windows_32k, audio::TARGET_SAMPLE_RATE);
        if log_timings {
            eprintln!(
                "analysis timing: dsp+key={:.2}s",
                dsp_started.elapsed().as_secs_f64()
            );
        }
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        let duration_secs = if audio.duration_secs.is_finite() && audio.duration_secs > 0.0 {
            audio.duration_secs
        } else {
            audio.decoded_secs
        };
        let mut style_vector = vec![0.0_f32; 12];
        style_vector[0] = dsp_summary.energy;
        style_vector[6] = dsp_summary.brightness;
        style_vector[7] = dsp_summary.low_band_energy;
        let mut data = TrackAnalysisData {
            version: ANALYSIS_VERSION,
            file_size,
            models_version: MODELS_VERSION.to_owned(),
            duration_secs,
            bpm: dsp_summary.bpm.map(canonical_tempo),
            bpm_confidence: dsp_summary.bpm_confidence * 0.5,
            bpm_raw: dsp_summary.bpm,
            bpm_alternates: tempo_alternates(dsp_summary.bpm.map(canonical_tempo), dsp_summary.bpm),
            beats: Vec::new(),
            downbeats: Vec::new(),
            intro_cue_secs: None,
            outro_cue_secs: None,
            energy: Some(dsp_summary.energy),
            low_band_energy: dsp_summary.low_band_energy,
            brightness: dsp_summary.brightness,
            style_scores: Vec::new(),
            style_vector,
            style_tags: Vec::new(),
            confidence: 0.25,
            source: "dsp".to_owned(),
            intro_energy,
            outro_energy,
            energy_curve: dsp_summary.energy_curve,
            rms_dbfs: dsp_summary.rms_dbfs,
            peak_dbfs: dsp_summary.peak_dbfs,
            integrated_lufs: dsp_summary.integrated_lufs,
            true_peak_dbfs: dsp_summary.true_peak_dbfs,
            loudness_version: dsp_summary.loudness_version,
            key_camelot: key_estimate.as_ref().map(|key| key.camelot.clone()),
            key_name: key_estimate.as_ref().map(|key| key.key_name.clone()),
            key_confidence: key_estimate.as_ref().map(|key| key.confidence),
            vocal_score: None,
            audio_fingerprint: (!fingerprint.is_empty()).then(|| fingerprint.clone()),
        };
        emit_partial(&mut partial, &data);
        let mut pending_cache_writes: Vec<(InferenceCacheKey, Vec<u8>)> = Vec::new();

        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }

        // Rhythm stage: cache lookup first, then Beat This! on intro and outro windows.
        let rhythm_started = Instant::now();
        emit_stage(&mut progress, AnalysisStage::Rhythm);
        if self.options.local_models_enabled && !is_cancelled(cancel) {
            let key = InferenceCacheKey::new(fingerprint.clone(), InferenceStage::Rhythm);
            let mut rhythm = self.cached_rhythm(&key);
            if rhythm.is_none() {
                self.models.ensure_loaded(cancel);
                if is_cancelled(cancel) {
                    return Err(cancelled_error());
                }
                rhythm = self.run_rhythm_inference(
                    &audio.intro_22k,
                    &audio.outro_22k,
                    audio.outro_offset_secs,
                    duration_secs,
                    cancel,
                );
                if is_cancelled(cancel) {
                    return Err(cancelled_error());
                }
                if let Some(result) = rhythm.as_ref()
                    && let Some(bytes) = cache::encode_cached_output(&key, result)
                {
                    pending_cache_writes.push((key, bytes));
                }
            }
            if let Some(rhythm) = rhythm {
                apply_rhythm_result(&mut data, &rhythm);
                emit_partial(&mut partial, &data);
            }
            if is_cancelled(cancel) {
                return Err(cancelled_error());
            }
        }
        if log_timings {
            eprintln!(
                "analysis timing: rhythm={:.2}s",
                rhythm_started.elapsed().as_secs_f64()
            );
        }

        // Style stage: cache lookup first, then PANNs AudioSet averaged over distributed windows.
        let style_started = Instant::now();
        emit_stage(&mut progress, AnalysisStage::Style);
        if self.options.local_models_enabled && !is_cancelled(cancel) {
            let key = InferenceCacheKey::new(fingerprint.clone(), InferenceStage::Style);
            let mut style = self.cached_style(&key);
            if style.is_none() {
                self.models.ensure_loaded(cancel);
                if is_cancelled(cancel) {
                    return Err(cancelled_error());
                }
                style = self.run_style_inference(&audio.style_windows_32k, cancel);
                if is_cancelled(cancel) {
                    return Err(cancelled_error());
                }
                if let Some(result) = style.as_ref()
                    && let Some(bytes) = cache::encode_cached_output(&key, result)
                {
                    pending_cache_writes.push((key, bytes));
                }
            }
            if let Some(style) = style {
                apply_style_result(&mut data, style);
                emit_partial(&mut partial, &data);
            } else if !is_cancelled(cancel) {
                eprintln!("panns analysis returned no probabilities");
            }
            if is_cancelled(cancel) {
                return Err(cancelled_error());
            }
        }
        if log_timings {
            eprintln!(
                "analysis timing: style={:.2}s",
                style_started.elapsed().as_secs_f64()
            );
        }

        // Metadata stage: optional ReccoBeats enrichment after local stages.
        let metadata_started = Instant::now();
        emit_stage(&mut progress, AnalysisStage::Metadata);
        if !is_cancelled(cancel)
            && let Some(recco) = self.recco_lookup(title, artist)
        {
            apply_recco(&mut data, &recco);
            if data.source == "dsp" || data.source == "none" {
                data.source = "reccobeats".to_owned();
                data.confidence = data.confidence.max(0.5);
            } else if !data.source.contains("reccobeats") {
                data.source.push_str("+reccobeats");
            }
        }
        if log_timings {
            eprintln!(
                "analysis timing: metadata={:.2}s",
                metadata_started.elapsed().as_secs_f64()
            );
        }
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }

        // Combine full-curve refinement (which can see long intros/outros beyond the retained
        // head/tail windows) with the window heuristics, then snap cues to downbeats when a
        // beat grid is available.
        let (intro_cue, outro_cue) = dsp::refine_cue_secs(
            &data.energy_curve,
            duration_secs,
            heuristic_cues.0,
            heuristic_cues.1,
        );
        if !data.downbeats.is_empty() {
            if let Some(value) = intro_cue {
                data.intro_cue_secs = Some(dsp::snap_to_grid(value, &data.downbeats));
            }
            if let Some(value) = outro_cue {
                data.outro_cue_secs = Some(dsp::snap_to_grid(value, &data.downbeats));
            }
        } else {
            data.intro_cue_secs = None;
            data.outro_cue_secs = None;
        }

        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        if let Some(cache) = self.inference_cache.as_ref() {
            for (key, bytes) in &pending_cache_writes {
                cache.put(key, bytes);
            }
        }
        if let Ok(text) = serde_json::to_string(&data) {
            if write_primary_sidecar && let Some(sidecar_path) = sidecar {
                let _ = write_sidecar_atomic(sidecar_path, &text);
            }
            if let Some(cache_path) = cache_sidecar
                && (!write_primary_sidecar || Some(cache_path) != sidecar)
            {
                let _ = write_sidecar_atomic(cache_path, &text);
            }
        }
        emit_stage(&mut progress, AnalysisStage::Done);
        Ok(AnalysisOutcome { data, waveform })
    }

    fn cached_rhythm(&self, key: &InferenceCacheKey) -> Option<RhythmResult> {
        let bytes = self.inference_cache.as_ref()?.get(key)?;
        cache::decode_cached_output(key, &bytes, validate_rhythm_result)
    }

    fn cached_style(&self, key: &InferenceCacheKey) -> Option<StyleInference> {
        let bytes = self.inference_cache.as_ref()?.get(key)?;
        cache::decode_cached_output(key, &bytes, validate_style_result)
    }

    fn run_rhythm_inference(
        &self,
        intro: &[f32],
        outro: &[f32],
        outro_offset_secs: f64,
        duration_secs: f64,
        cancel: Option<&AtomicBool>,
    ) -> Option<RhythmResult> {
        let _gate = lock_inference_gate(cancel).ok()?;
        let result = self
            .models
            .with_loaded(cancel, |beat_engine, _panns_model| {
                run_in_inference_pool(|| {
                    run_rhythm_stage(
                        beat_engine.as_mut(),
                        intro,
                        outro,
                        outro_offset_secs,
                        duration_secs,
                        cancel,
                    )
                })
            });
        result.ok().flatten()
    }

    fn run_style_inference(
        &self,
        windows: &[Vec<f32>],
        cancel: Option<&AtomicBool>,
    ) -> Option<StyleInference> {
        let _gate = lock_inference_gate(cancel).ok()?;
        let labels = &self.labels;
        let result = self
            .models
            .with_loaded(cancel, |_beat_engine, panns_model| {
                run_in_inference_pool(|| {
                    panns_model
                        .as_mut()
                        .and_then(|model| run_panns(model, windows, labels, cancel))
                })
            });
        result.ok().flatten()
    }
}

/// Analyzes a waveform-only request through the same unified single-decode path used by analysis.
///
/// Returns normalized peaks for `bins` (clamped to `16..=512`) and the measured duration. The
/// caller can persist the result with [`encode_waveform_blob`].
pub fn analyze_waveform_file(
    path: &Path,
    bins: usize,
    cancel: Option<&AtomicBool>,
) -> Result<party_audio::WaveformAnalysis, String> {
    let audio = audio::load_bounded_audio_cancellable(path, cancel)?;
    Ok(audio.waveform_analysis(bins))
}

/// Alias for [`analyze_waveform_file`] matching the `*_cancellable` naming convention.
pub fn analyze_waveform_cancellable(
    path: &Path,
    bins: usize,
    cancel: Option<&AtomicBool>,
) -> Result<party_audio::WaveformAnalysis, String> {
    analyze_waveform_file(path, bins, cancel)
}

fn apply_rhythm_result(data: &mut TrackAnalysisData, rhythm: &RhythmResult) {
    if let Some(bpm) = rhythm.bpm {
        data.bpm = Some(bpm);
        data.bpm_confidence = rhythm.bpm_confidence;
        data.bpm_raw = rhythm.bpm_raw;
        data.bpm_alternates = rhythm.bpm_alternates.clone();
    }
    data.beats = rhythm.beats.clone();
    data.downbeats = rhythm.downbeats.clone();
    data.confidence = data.confidence.max(rhythm.confidence);
    if data.source == "dsp" || data.source == "none" {
        data.source = "local".to_owned();
    }
}

fn apply_style_result(data: &mut TrackAnalysisData, style: StyleInference) {
    data.style_scores = style.probs;
    data.style_tags = style.tags;
    for (offset, value) in style.categories.iter().enumerate() {
        if offset + 8 < data.style_vector.len() {
            data.style_vector[offset + 8] = *value;
        }
    }
    data.energy = Some(style.energy);
    data.style_vector[0] = style.energy;
    data.vocal_score = Some(style.vocal_score);
    data.confidence = data.confidence.max(0.72);
    if data.source == "dsp" || data.source == "none" {
        data.source = "local".to_owned();
    }
}

fn validate_rhythm_result(result: &RhythmResult) -> bool {
    result
        .bpm
        .is_none_or(|value| value.is_finite() && value > 0.0)
        && result
            .bpm_raw
            .is_none_or(|value| value.is_finite() && value > 0.0)
        && result.bpm_confidence.is_finite()
        && (0.0..=1.0).contains(&result.bpm_confidence)
        && result.bpm_alternates.len() <= 4
        && result
            .bpm_alternates
            .iter()
            .all(|value| value.is_finite() && *value > 0.0)
        && result.beats.len() <= MAX_CACHED_GRID_POINTS
        && result.beats.iter().all(|value| value.is_finite())
        && result.downbeats.len() <= MAX_CACHED_GRID_POINTS
        && result.downbeats.iter().all(|value| value.is_finite())
        && result.confidence.is_finite()
        && (0.0..=1.0).contains(&result.confidence)
}

fn validate_style_result(result: &StyleInference) -> bool {
    result.probs.len() <= 1024
        && result.probs.iter().all(|value| value.is_finite())
        && result.tags.len() <= 64
        && result
            .tags
            .iter()
            .all(|tag| !tag.is_empty() && tag.len() <= 256)
        && result.categories.iter().all(|value| value.is_finite())
        && result.energy.is_finite()
        && (0.0..=1.0).contains(&result.energy)
        && result.vocal_score.is_finite()
        && (0.0..=1.0).contains(&result.vocal_score)
}

fn analyze_beat_stream(
    engine: &mut BeatEngine,
    samples: &[f32],
    cancel: Option<&AtomicBool>,
) -> Result<beat_this::BeatAnalysis, String> {
    if is_cancelled(cancel) {
        return Err(cancelled_error());
    }
    let mut stream = engine
        .stream(audio::MODELS_SAMPLE_RATE)
        .map_err(|error| error.to_string())?;
    const BEAT_STREAM_CHUNK: usize = 8192;
    for chunk in samples.chunks(BEAT_STREAM_CHUNK) {
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        stream.push(chunk).map_err(|error| error.to_string())?;
    }
    if is_cancelled(cancel) {
        return Err(cancelled_error());
    }
    let analysis = stream.finish().map_err(|error| error.to_string())?;
    if is_cancelled(cancel) {
        return Err(cancelled_error());
    }
    Ok(analysis)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RhythmResult {
    bpm: Option<f64>,
    bpm_raw: Option<f64>,
    bpm_alternates: Vec<f64>,
    bpm_confidence: f32,
    beats: Vec<f32>,
    downbeats: Vec<f32>,
    confidence: f32,
}

struct WindowBeat {
    offset_secs: f32,
    beats: Vec<f32>,
    downbeats: Vec<f32>,
    bpm: Option<f64>,
    bpm_confidence: f32,
}

fn run_rhythm_stage(
    engine: Option<&mut BeatEngine>,
    intro: &[f32],
    outro: &[f32],
    outro_offset_secs: f64,
    duration_secs: f64,
    cancel: Option<&AtomicBool>,
) -> Option<RhythmResult> {
    if is_cancelled(cancel) {
        return None;
    }
    let engine = engine?;
    if intro.is_empty() && outro.is_empty() {
        return None;
    }
    let same_window =
        outro_offset_secs <= 1.0e-6 && !intro.is_empty() && outro.len() == intro.len();
    let expected_windows = if same_window || intro.is_empty() || outro.is_empty() {
        1
    } else {
        2
    };
    let mut windows = Vec::new();
    if !intro.is_empty() {
        match analyze_beat_stream(engine, intro, cancel) {
            Ok(analysis) => {
                if let Some(window) = window_beat(0.0, analysis) {
                    windows.push(window);
                }
            }
            Err(error) if error == ANALYSIS_CANCELLED_ERROR => return None,
            Err(error) => eprintln!("beat-this intro analysis failed: {error}"),
        }
    }
    if is_cancelled(cancel) {
        return None;
    }
    if !same_window && !outro.is_empty() {
        match analyze_beat_stream(engine, outro, cancel) {
            Ok(analysis) => {
                if let Some(window) = window_beat(outro_offset_secs as f32, analysis) {
                    windows.push(window);
                }
            }
            Err(error) if error == ANALYSIS_CANCELLED_ERROR => return None,
            Err(error) => eprintln!("beat-this outro analysis failed: {error}"),
        }
    }
    if is_cancelled(cancel) || windows.is_empty() {
        return None;
    }
    let beats = merge_grids(&windows, duration_secs, true);
    let downbeats = merge_grids(&windows, duration_secs, false);
    let (raw_bpm, bpm_confidence) = combine_window_bpm(&windows, expected_windows);
    let bpm = raw_bpm.map(canonical_tempo);
    let bpm_alternates = tempo_alternates(bpm, raw_bpm);
    if bpm.is_none() && beats.is_empty() && downbeats.is_empty() {
        return None;
    }
    Some(RhythmResult {
        bpm,
        bpm_raw: raw_bpm,
        bpm_alternates,
        bpm_confidence,
        beats,
        downbeats,
        confidence: 0.75,
    })
}

fn window_beat(offset_secs: f32, analysis: beat_this::BeatAnalysis) -> Option<WindowBeat> {
    let bpm = calculate_bpm(&analysis)
        .map(f64::from)
        .filter(|value| value.is_finite() && *value > 0.0);
    let bpm_confidence = if analysis.downbeats.len() >= 2 {
        0.85
    } else if analysis.beats.len() >= 2 {
        0.65
    } else {
        0.35
    };
    if bpm.is_none() && analysis.beats.is_empty() && analysis.downbeats.is_empty() {
        return None;
    }
    Some(WindowBeat {
        offset_secs,
        beats: analysis.beats,
        downbeats: analysis.downbeats,
        bpm,
        bpm_confidence,
    })
}

fn merge_grids(windows: &[WindowBeat], duration_secs: f64, beats: bool) -> Vec<f32> {
    let mut values = Vec::new();
    for window in windows {
        let points = if beats {
            &window.beats
        } else {
            &window.downbeats
        };
        for &point in points {
            if !point.is_finite() {
                continue;
            }
            let mut absolute = window.offset_secs + point;
            if !absolute.is_finite() || absolute < 0.0 {
                continue;
            }
            if duration_secs.is_finite() && duration_secs > 0.0 {
                if f64::from(absolute) > duration_secs + 0.1 {
                    continue;
                }
                if f64::from(absolute) > duration_secs {
                    absolute = duration_secs as f32;
                }
            }
            values.push(absolute);
        }
    }
    values.sort_by(f32::total_cmp);
    let mut merged: Vec<f32> = Vec::with_capacity(values.len());
    for value in values {
        if merged
            .last()
            .is_none_or(|last| (value - *last).abs() > GRID_DEDUP_TOLERANCE_SECS)
        {
            merged.push(value);
        }
    }
    merged
}

/// Canonicalizes an estimated tempo into a DJ-friendly octave range (roughly 80..=180 BPM) so
/// half-time detections (e.g. 75 BPM for a 150 BPM dub track) are displayed and compared at the
/// pulse level DJs expect, while alternate octaves remain available for matching.
fn canonical_tempo(bpm: f64) -> f64 {
    if !bpm.is_finite() || bpm <= 0.0 {
        return bpm;
    }
    let mut value = bpm;
    while value < 80.0 && value * 2.0 <= 240.0 {
        value *= 2.0;
    }
    while value > 180.0 && value / 2.0 >= 40.0 {
        value /= 2.0;
    }
    value
}

fn tempo_alternates(canonical: Option<f64>, raw: Option<f64>) -> Vec<f64> {
    let Some(canonical) = canonical.filter(|value| value.is_finite() && *value > 0.0) else {
        return Vec::new();
    };
    let mut values = Vec::new();
    for candidate in [canonical / 2.0, canonical * 2.0] {
        if candidate.is_finite() && (45.0..=220.0).contains(&candidate) {
            values.push(candidate);
        }
    }
    if let Some(raw) = raw.filter(|value| value.is_finite() && *value > 0.0)
        && (45.0..=220.0).contains(&raw)
    {
        values.push(raw);
    }
    values.sort_by(f64::total_cmp);
    values.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    values.retain(|value| (value - canonical).abs() > 0.01);
    values
}

fn combine_window_bpm(windows: &[WindowBeat], expected_windows: usize) -> (Option<f64>, f32) {
    let candidates: Vec<(f64, f32)> = windows
        .iter()
        .filter_map(|window| window.bpm.map(|bpm| (bpm, window.bpm_confidence)))
        .collect();
    match candidates.as_slice() {
        [] => (None, 0.0),
        [(bpm, confidence)] => {
            let factor = if expected_windows > 1 { 0.85 } else { 1.0 };
            (Some(*bpm), (*confidence * factor).clamp(0.0, 1.0))
        }
        [(first_bpm, first_conf), (second_bpm, second_conf), ..] => {
            let reference = first_bpm.abs().max(second_bpm.abs()).max(1.0e-9);
            let relative_difference = (first_bpm - second_bpm).abs() / reference;
            if relative_difference <= 0.03 {
                let bpm = (first_bpm + second_bpm) / 2.0;
                let confidence = ((first_conf + second_conf) / 2.0).clamp(0.0, 1.0);
                (Some(bpm), confidence)
            } else {
                // Intro and outro disagree on tempo: keep the more confident estimate but lower
                // confidence so downstream Auto-DJ gating can avoid trusting the grid.
                let (bpm, confidence) = if first_conf >= second_conf {
                    (*first_bpm, *first_conf)
                } else {
                    (*second_bpm, *second_conf)
                };
                (Some(bpm), (confidence * 0.6).clamp(0.0, 1.0))
            }
        }
    }
}

fn read_valid_sidecar(sidecar: &Path, file_size: u64) -> Option<TrackAnalysisData> {
    let metadata = fs::metadata(sidecar).ok()?;
    if metadata.len() > MAX_SIDECAR_BYTES {
        return None;
    }
    let text = fs::read_to_string(sidecar).ok()?;
    let cached = serde_json::from_str::<TrackAnalysisData>(&text).ok()?;
    is_valid_record(&cached, file_size).then_some(cached)
}

fn is_valid_record(record: &TrackAnalysisData, file_size: u64) -> bool {
    let valid_key_string = |value: &Option<String>, max_len: usize| {
        value
            .as_ref()
            .is_none_or(|text| !text.is_empty() && text.len() <= max_len)
    };
    record.version == ANALYSIS_VERSION
        && record.file_size == file_size
        && record.models_version == MODELS_VERSION
        && record.duration_secs.is_finite()
        && record.duration_secs >= 0.0
        && record.bpm.is_none_or(f64::is_finite)
        && record.bpm_confidence.is_finite()
        && record.beats.len() <= MAX_CACHED_GRID_POINTS
        && record.downbeats.len() <= MAX_CACHED_GRID_POINTS
        && record.beats.iter().all(|value| value.is_finite())
        && record.downbeats.iter().all(|value| value.is_finite())
        && record.intro_cue_secs.is_none_or(f64::is_finite)
        && record.outro_cue_secs.is_none_or(f64::is_finite)
        && record.energy.is_none_or(f32::is_finite)
        && record.low_band_energy.is_finite()
        && record.brightness.is_finite()
        && record.style_scores.len() <= 1024
        && record.style_scores.iter().all(|value| value.is_finite())
        && record.style_vector.len() <= 64
        && record.style_vector.iter().all(|value| value.is_finite())
        && record.style_tags.len() <= 64
        && record.confidence.is_finite()
        && record.intro_energy.is_none_or(f32::is_finite)
        && record.outro_energy.is_none_or(f32::is_finite)
        && record.energy_curve.len() <= dsp::MAX_ENERGY_CURVE_POINTS
        && record.energy_curve.iter().all(|value| value.is_finite())
        && record.rms_dbfs.is_none_or(f32::is_finite)
        && record.peak_dbfs.is_none_or(f32::is_finite)
        && record.integrated_lufs.is_none_or(f32::is_finite)
        && record.true_peak_dbfs.is_none_or(f32::is_finite)
        && record
            .loudness_version
            .is_none_or(|version| version > 0 && version <= 10_000)
        && valid_key_string(&record.key_camelot, MAX_KEY_STRING_BYTES)
        && valid_key_string(&record.key_name, MAX_KEY_NAME_BYTES)
        && record
            .key_confidence
            .is_none_or(|value| value.is_finite() && (0.0..=1.0).contains(&value))
        && record
            .vocal_score
            .is_none_or(|value| value.is_finite() && (0.0..=1.0).contains(&value))
        && record
            .bpm_raw
            .is_none_or(|value| value.is_finite() && value > 0.0)
        && record.bpm_alternates.len() <= 4
        && record
            .bpm_alternates
            .iter()
            .all(|value| value.is_finite() && *value > 0.0)
        && record.audio_fingerprint.as_ref().is_none_or(|fingerprint| {
            !fingerprint.is_empty()
                && fingerprint.len() <= 128
                && fingerprint
                    .chars()
                    .all(|character| character.is_ascii_hexdigit())
        })
}

fn write_sidecar_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_name = path.as_os_str().to_os_string();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    match fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, path)) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            Err(error)
        }
    }
}

fn emit_stage(progress: &mut Option<&mut dyn FnMut(AnalysisStage)>, stage: AnalysisStage) {
    if let Some(callback) = progress.as_mut() {
        callback(stage);
    }
}

fn emit_partial(
    partial: &mut Option<&mut dyn FnMut(&TrackAnalysisData)>,
    data: &TrackAnalysisData,
) {
    if let Some(callback) = partial.as_mut() {
        callback(data);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StyleInference {
    probs: Vec<f32>,
    tags: Vec<String>,
    categories: [f32; 4],
    energy: f32,
    vocal_score: f32,
}

fn run_panns(
    model: &mut RtenModel,
    windows: &[Vec<f32>],
    labels: &[String],
    cancel: Option<&AtomicBool>,
) -> Option<StyleInference> {
    // The PANNs model's fixed input is 160,000 samples (5 s at 32 kHz). Each distributed 5 s
    // analysis window is evaluated as one model input and averaged.
    const MODEL_WINDOW: usize = 160_000;
    if windows.is_empty() || is_cancelled(cancel) {
        return None;
    }
    let mut sums = vec![0.0_f32; labels.len()];
    let mut used = 0_usize;
    let mut call_index = 0_usize;
    for source in windows {
        if is_cancelled(cancel) {
            return None;
        }
        if source.is_empty() {
            continue;
        }
        for chunk in source.chunks(MODEL_WINDOW) {
            if is_cancelled(cancel) {
                return None;
            }
            if call_index > 0 {
                // Cooperative pause between inference windows so the UI and audio threads stay
                // responsive on single-core/low-power hosts.
                std::thread::sleep(Duration::from_millis(5));
            }
            call_index += 1;
            let mut window = vec![0.0_f32; MODEL_WINDOW];
            let take = chunk.len().min(MODEL_WINDOW);
            window[..take].copy_from_slice(&chunk[..take]);
            let input = Tensor {
                shape: vec![1, MODEL_WINDOW],
                data: window,
            };
            let result = match model.run(&[("wave", &input)]) {
                Ok(result) => result,
                Err(error) => {
                    if !is_cancelled(cancel) {
                        eprintln!("panns inference failed: {error}");
                    }
                    return None;
                }
            };
            if is_cancelled(cancel) {
                return None;
            }
            let Some(probs) = result.get("probs") else {
                eprintln!(
                    "panns output missing probs; keys={:?}",
                    result.keys().collect::<Vec<_>>()
                );
                return None;
            };
            if probs.data.len() < sums.len() {
                eprintln!(
                    "panns output too small: {} < {}",
                    probs.data.len(),
                    sums.len()
                );
                return None;
            }
            for (index, value) in sums.iter_mut().enumerate() {
                *value += probs.data[index].max(0.0);
            }
            used += 1;
        }
    }
    if used == 0 || is_cancelled(cancel) {
        return None;
    }
    let probs: Vec<f32> = sums.into_iter().map(|value| value / used as f32).collect();
    let (tags, categories) = classify_style(&probs, labels);
    let energy = category_energy(&categories, &probs);
    let vocal_score = vocal_score_from_probs(&probs, labels);
    Some(StyleInference {
        probs,
        tags,
        categories,
        energy,
        vocal_score,
    })
}

fn vocal_score_from_probs(probs: &[f32], labels: &[String]) -> f32 {
    let mut sum = 0.0_f32;
    for (index, label) in labels.iter().enumerate() {
        let lower = label.to_lowercase();
        let is_vocal = (lower.contains("singing") && !lower.contains("bowl"))
            || lower.contains("speech")
            || (lower.contains("vocal") && !lower.contains("vocalization"))
            || lower.contains("rapping")
            || lower.contains("choir")
            || lower.contains("humming")
            || lower.contains("whistling");
        if !is_vocal {
            continue;
        }
        let prob = probs.get(index).copied().unwrap_or(0.0);
        if prob.is_finite() && prob > 0.0 {
            sum += prob;
        }
    }
    sum.clamp(0.0, 1.0)
}

fn apply_recco(data: &mut TrackAnalysisData, recco: &ReccoFeatures) {
    if data.bpm.is_none()
        && let Some(tempo) = recco.tempo
        && tempo.is_finite()
        && (40.0..=220.0).contains(&tempo)
    {
        data.bpm = Some(tempo);
        data.bpm_confidence = data.bpm_confidence.max(0.55);
    }
    if let Some(energy) = recco.energy {
        data.energy = Some(energy.clamp(0.0, 1.0));
        if data.style_vector.len() < 12 {
            data.style_vector.resize(12, 0.0);
        }
        data.style_vector[0] = energy.clamp(0.0, 1.0);
        data.style_vector[1] = recco.valence.unwrap_or(0.5).clamp(0.0, 1.0);
        data.style_vector[2] = recco.danceability.unwrap_or(0.5).clamp(0.0, 1.0);
        data.style_vector[3] = recco.acousticness.unwrap_or(0.0).clamp(0.0, 1.0);
        data.style_vector[4] = recco.instrumentalness.unwrap_or(0.0).clamp(0.0, 1.0);
        data.style_vector[5] = recco.speechiness.unwrap_or(0.0).clamp(0.0, 1.0);
    } else if data.style_vector.len() < 12 {
        data.style_vector.resize(12, 0.0);
        data.style_vector[1] = recco.valence.unwrap_or(0.5).clamp(0.0, 1.0);
        data.style_vector[2] = recco.danceability.unwrap_or(0.5).clamp(0.0, 1.0);
        data.style_vector[3] = recco.acousticness.unwrap_or(0.0).clamp(0.0, 1.0);
        data.style_vector[4] = recco.instrumentalness.unwrap_or(0.0).clamp(0.0, 1.0);
        data.style_vector[5] = recco.speechiness.unwrap_or(0.0).clamp(0.0, 1.0);
    }
}

fn classify_style(probs: &[f32], labels: &[String]) -> (Vec<String>, [f32; 4]) {
    let mut electronic = 0.0_f32;
    let mut hiphop = 0.0_f32;
    let mut rock = 0.0_f32;
    let mut pop = 0.0_f32;
    let mut scored: Vec<(f32, String)> = Vec::new();
    for (index, label) in labels.iter().enumerate() {
        let prob = probs.get(index).copied().unwrap_or(0.0);
        if prob <= 0.0 {
            continue;
        }
        let lower = label.to_lowercase();
        let is_music = lower.contains("music")
            || lower.contains("genre")
            || lower.contains("house")
            || lower.contains("techno")
            || lower.contains("disco")
            || lower.contains("funk")
            || lower.contains("jazz")
            || lower.contains("rock")
            || lower.contains("pop")
            || lower.contains("rap")
            || lower.contains("hip hop")
            || lower.contains("ambient")
            || lower.contains("classical")
            || lower.contains("reggae")
            || lower.contains("country")
            || lower.contains("folk")
            || lower.contains("blues")
            || lower.contains("latin")
            || lower.contains("electronic");
        if !is_music || lower == "music" {
            continue;
        }
        if lower.contains("electronic")
            || lower.contains("house")
            || lower.contains("techno")
            || lower.contains("edm")
            || lower.contains("dubstep")
            || lower.contains("trance")
            || lower.contains("drum and bass")
            || lower.contains("synth")
        {
            electronic = electronic.max(prob);
        } else if lower.contains("hip hop")
            || lower.contains("rap")
            || lower.contains("grime")
            || lower.contains("trap")
        {
            hiphop = hiphop.max(prob);
        } else if lower.contains("rock")
            || lower.contains("metal")
            || lower.contains("punk")
            || lower.contains("grunge")
        {
            rock = rock.max(prob);
        } else {
            pop = pop.max(prob);
        }
        if prob >= 0.03 {
            scored.push((prob, clean_tag(label)));
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut seen = HashSet::new();
    let mut tags = Vec::new();
    for (_, tag) in scored {
        let key = tag.to_lowercase();
        if seen.insert(key) {
            tags.push(tag);
        }
        if tags.len() >= 4 {
            break;
        }
    }
    if tags.is_empty() {
        // Generic fallback if only the "Music" class was detected.
        if let Some(index) = labels.iter().position(|label| label == "Music")
            && probs.get(index).copied().unwrap_or(0.0) > 0.1
        {
            tags.push("Music".to_owned());
        }
    }
    (tags, [electronic, hiphop, rock, pop])
}

fn clean_tag(label: &str) -> String {
    let trimmed = label
        .trim()
        .trim_end_matches(" music")
        .trim_end_matches(" Music")
        .trim();
    if trimmed.is_empty() {
        label.trim().to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn category_energy(categories: &[f32; 4], probs: &[f32]) -> f32 {
    let max = categories.iter().copied().fold(0.0_f32, f32::max);
    let music = probs.iter().copied().fold(0.0_f32, f32::max);
    (max * 0.7 + music * 0.3).clamp(0.0, 1.0)
}

/// Returns the analysis sidecar path for an audio file.
#[must_use]
pub fn sidecar_path(audio_path: &Path) -> PathBuf {
    let mut name = audio_path.as_os_str().to_os_string();
    name.push(".analysis.v1");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn sidecar_path_is_next_to_audio_file() {
        let path = sidecar_path(Path::new("/tmp/audio.webm"));
        assert_eq!(path, PathBuf::from("/tmp/audio.webm.analysis.v1"));
    }

    #[test]
    fn metadata_only_applies_recco_features_shape() {
        let dir = std::env::temp_dir().join(format!("party-analysis-test-{}", std::process::id()));
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir,
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let data = engine.metadata_only("Track", Some("Artist"));
        assert_eq!(data.source, "none");
        assert_eq!(data.to_track_features().bpm, None);
    }

    #[test]
    fn analyzes_webm_opus_fixture_without_local_models() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let data = engine
            .analyze_file(&audio_path, "Tone", None)
            .expect("WebM Opus analysis should succeed");
        assert!(
            (data.duration_secs - 0.5).abs() < 0.1,
            "expected ~0.5s, got {}s",
            data.duration_secs
        );
        assert!(data.energy.is_some(), "energy should be present");
        assert!(
            data.energy.unwrap_or(0.0) > 0.0,
            "energy should be non-zero"
        );
        assert_eq!(data.source, "dsp");
    }

    #[test]
    fn reader_backed_analysis_matches_path_analysis_and_uses_cache_sidecar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let bytes = Arc::new(fs::read(&fixture).expect("read fixture"));
        let byte_len = bytes.len() as u64;
        let input = ReaderInput {
            extension: Some("webm".to_owned()),
            byte_len,
            open: Arc::new(move || {
                let bytes = Arc::clone(&bytes);
                Ok(Box::new(std::io::Cursor::new(bytes.as_ref().clone()))
                    as Box<dyn party_audio::ReadSeek>)
            }),
        };
        let options = || AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        };
        let mut path_engine = AnalysisEngine::new(options());
        let path_outcome = path_engine
            .analyze_file_with_options_and_waveform(
                &audio_path,
                None,
                "Tone",
                None,
                None,
                None,
                None,
                false,
                false,
            )
            .expect("path analysis");
        let cache_sidecar = dir.path().join("cache/local-saf.analysis.v1");
        let mut reader_engine = AnalysisEngine::new(options());
        let reader_outcome = reader_engine
            .analyze_reader_with_options_and_waveform(
                &input,
                Some(&cache_sidecar),
                "Tone",
                None,
                None,
                None,
                None,
                false,
                false,
            )
            .expect("reader analysis");
        assert_eq!(reader_outcome.data, path_outcome.data);
        assert_eq!(reader_outcome.waveform, path_outcome.waveform);
        assert!(!sidecar_path(&audio_path).exists());
        assert!(cache_sidecar.is_file());
        let cached_outcome = reader_engine
            .analyze_reader_with_options_and_waveform(
                &input,
                Some(&cache_sidecar),
                "Tone",
                None,
                None,
                None,
                None,
                false,
                false,
            )
            .expect("cached reader analysis");
        assert_eq!(cached_outcome.data, path_outcome.data);
        assert!(cached_outcome.waveform.is_none());
    }

    #[test]
    fn bounded_audio_preview_truncates_long_inputs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");

        let full = audio::load_audio(&audio_path, false).expect("full fixture");
        assert!(!full.truncated);
        let preview = audio::load_audio_bounded(&audio_path, false, 0.2).expect("bounded fixture");
        assert!(preview.truncated);
        assert!(
            preview.samples_32k.len() < full.samples_32k.len(),
            "bounded preview should be shorter than the full track"
        );
        assert!(
            preview.samples_32k.len() as f64 / f64::from(audio::TARGET_SAMPLE_RATE) <= 0.25,
            "preview must respect the duration cap"
        );
    }

    #[test]
    fn style_classification_keeps_genre_labels_and_categories() {
        let labels: Vec<String> = AUIDOSET_LABELS.lines().map(str::to_owned).collect();
        let mut probs = vec![0.0_f32; labels.len()];
        if let Some(index) = labels.iter().position(|l| l == "House music") {
            probs[index] = 0.9;
        }
        if let Some(index) = labels.iter().position(|l| l == "Electronic dance music") {
            probs[index] = 0.8;
        }
        let (tags, categories) = classify_style(&probs, &labels);
        assert!(tags.iter().any(|tag| tag.contains("House")));
        assert!(categories[0] > 0.5);
    }

    #[test]
    fn pre_cancelled_analysis_and_decode_return_cancelled_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let cancel = AtomicBool::new(true);
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let error = engine
            .analyze_file_cancellable(&audio_path, "Tone", None, Some(&cancel))
            .expect_err("pre-cancelled analysis must stop");
        assert_eq!(error, ANALYSIS_CANCELLED_ERROR);
        let error = audio::load_audio_cancellable(&audio_path, false, Some(&cancel))
            .expect_err("pre-cancelled decode must stop");
        assert_eq!(error, ANALYSIS_CANCELLED_ERROR);
        assert!(
            !sidecar_path(&audio_path).exists(),
            "cancelled analysis must not write a sidecar"
        );
    }

    #[test]
    fn cancellation_after_dsp_partial_does_not_persist_incomplete_sidecars() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let cache_sidecar = dir.path().join("store").join("local-test.analysis.v1");
        let cancel = AtomicBool::new(false);
        let mut partial = |record: &TrackAnalysisData| {
            if record.source == "dsp" {
                cancel.store(true, Ordering::SeqCst);
            }
        };
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let partial_callback: &mut dyn FnMut(&TrackAnalysisData) = &mut partial;
        let error = engine
            .analyze_file_with_options(
                &audio_path,
                Some(&cache_sidecar),
                "Tone",
                None,
                Some(&cancel),
                None,
                Some(partial_callback),
                false,
                false,
            )
            .expect_err("cancelled analysis must not return a completed record");
        assert_eq!(error, ANALYSIS_CANCELLED_ERROR);
        assert!(
            !sidecar_path(&audio_path).exists(),
            "cancelled analysis must not write the primary sidecar"
        );
        assert!(
            !cache_sidecar.exists(),
            "cancelled analysis must not write the cache sidecar"
        );
    }

    #[test]
    fn inference_pool_bounds_worker_threads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let expected = inference_thread_count();
        assert!((1..=2).contains(&expected));
        assert_eq!(engine.inference_thread_count(), expected);
        let active = inference_pool()
            .expect("inference pool should be available in tests")
            .install(rayon::current_num_threads);
        assert_eq!(active, expected);
    }

    #[test]
    fn metadata_only_cancellation_skips_network() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cancel = AtomicBool::new(true);
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: true,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let data = engine.metadata_only_cancellable("Track", Some("Artist"), Some(&cancel));
        assert_eq!(data.source, "none");
    }

    #[test]
    fn malformed_audio_fails_bounded_without_sidecar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio_path = dir.path().join("broken.webm");
        fs::write(&audio_path, vec![0x7f_u8; 4096]).expect("write malformed fixture");
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let result = engine.analyze_file(&audio_path, "Broken", None);
        assert!(result.is_err(), "malformed audio must not produce analysis");
        let error = result.expect_err("malformed audio error");
        assert!(
            error.len() < 1024,
            "error must stay bounded, got {} bytes",
            error.len()
        );
        assert!(!sidecar_path(&audio_path).exists());
    }

    #[test]
    fn bounded_decode_sanitizes_invalid_and_extreme_duration_limits() {
        assert_eq!(
            audio::bounded_max_seconds(f64::NAN),
            audio::MAX_ANALYSIS_SECONDS
        );
        assert_eq!(
            audio::bounded_max_seconds(f64::INFINITY),
            audio::MAX_ANALYSIS_SECONDS
        );
        assert_eq!(
            audio::bounded_max_seconds(-1.0),
            audio::MAX_ANALYSIS_SECONDS
        );
        assert_eq!(audio::bounded_max_seconds(0.2), 0.2);
        assert_eq!(
            audio::bounded_max_seconds(1.0e9),
            audio::MAX_ANALYSIS_SECONDS
        );
    }

    #[test]
    fn analyze_file_with_options_respects_cache_and_force_policy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let cache_sidecar = dir.path().join("store").join("local-test.analysis.v1");
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let first = engine
            .analyze_file_with_options(
                &audio_path,
                Some(&cache_sidecar),
                "Tone",
                Some("Artist"),
                None,
                None,
                None,
                false,
                false,
            )
            .expect("analysis with cache-only sidecar");
        assert!(!sidecar_path(&audio_path).exists());
        assert!(cache_sidecar.is_file());

        // A valid cached sidecar is reused unless force is requested.
        let mut payload: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&cache_sidecar).expect("read sidecar"))
                .expect("parse sidecar");
        payload["duration_secs"] = serde_json::json!(999.0);
        fs::write(&cache_sidecar, payload.to_string()).expect("write modified sidecar");
        let cached = engine
            .analyze_file_with_options(
                &audio_path,
                Some(&cache_sidecar),
                "Tone",
                None,
                None,
                None,
                None,
                false,
                false,
            )
            .expect("cached analysis");
        assert_eq!(cached.duration_secs, 999.0);
        let forced = engine
            .analyze_file_with_options(
                &audio_path,
                Some(&cache_sidecar),
                "Tone",
                None,
                None,
                None,
                None,
                true,
                false,
            )
            .expect("forced analysis");
        assert_ne!(forced.duration_secs, 999.0);
        assert!(!sidecar_path(&audio_path).exists());
        assert_eq!(forced.source, first.source);
    }

    #[test]
    fn corrupted_sidecar_is_rejected_and_regenerated() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let first = engine
            .analyze_file(&audio_path, "Tone", None)
            .expect("initial analysis");
        let sidecar = sidecar_path(&audio_path);
        let mut cached: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&sidecar).expect("read sidecar"))
                .expect("parse sidecar");
        cached["duration_secs"] = serde_json::json!(-5.0);
        fs::write(&sidecar, cached.to_string()).expect("write");
        let refreshed = engine
            .analyze_file(&audio_path, "Tone", None)
            .expect("regenerated analysis");
        assert_eq!(refreshed.source, first.source);
        assert!(refreshed.duration_secs.is_finite());
    }

    #[test]
    fn stage_names_and_progress_values_are_stable() {
        let stages = [
            AnalysisStage::Decoding,
            AnalysisStage::Dsp,
            AnalysisStage::Rhythm,
            AnalysisStage::Style,
            AnalysisStage::Metadata,
            AnalysisStage::Done,
        ];
        assert_eq!(
            stages.map(AnalysisStage::as_str),
            ["decoding", "dsp", "rhythm", "style", "metadata", "done"]
        );
        assert_eq!(AnalysisStage::Decoding.progress(), 0.05);
        assert_eq!(AnalysisStage::Done.progress(), 1.0);
    }

    #[test]
    fn dsp_partial_callback_emits_dsp_record_before_final_sidecar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let mut stages = Vec::new();
        let mut partials = Vec::new();
        let mut progress_callback = |stage: AnalysisStage| stages.push(stage);
        let mut partial_callback = |record: &TrackAnalysisData| {
            if record.source == "dsp" {
                assert!(
                    !sidecar_path(&audio_path).exists(),
                    "DSP partial must not be persisted as the final sidecar"
                );
            }
            partials.push(record.clone());
        };
        let data = {
            let progress_callback_ref: &mut dyn FnMut(AnalysisStage) = &mut progress_callback;
            let partial_callback_ref: &mut dyn FnMut(&TrackAnalysisData) = &mut partial_callback;
            engine
                .analyze_file_with_cache_and_progress(
                    &audio_path,
                    None,
                    "Tone",
                    None,
                    None,
                    Some(progress_callback_ref),
                    Some(partial_callback_ref),
                )
                .expect("analysis should succeed")
        };
        assert_eq!(
            stages,
            vec![
                AnalysisStage::Decoding,
                AnalysisStage::Dsp,
                AnalysisStage::Rhythm,
                AnalysisStage::Style,
                AnalysisStage::Metadata,
                AnalysisStage::Done,
            ]
        );
        let partial = partials.first().expect("DSP partial callback fired");
        assert_eq!(partial.source, "dsp");
        assert!(partial.energy.is_some());
        assert!(partial.intro_energy.is_some());
        assert!(partial.outro_energy.is_some());
        assert!(!partial.energy_curve.is_empty());
        assert!(partial.energy_curve.len() <= dsp::MAX_ENERGY_CURVE_POINTS);
        assert!(partial.rms_dbfs.is_some());
        assert!(partial.peak_dbfs.is_some());
        assert!(data.duration_secs > 0.4);
        assert!(sidecar_path(&audio_path).exists());
    }

    #[test]
    fn cache_sidecar_roundtrip_and_fallback_after_primary_invalid() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let cache_path = dir.path().join("nested/cache/analysis.json");
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let first = engine
            .analyze_file_with_cache_and_progress(
                &audio_path,
                Some(&cache_path),
                "Tone",
                None,
                None,
                None,
                None,
            )
            .expect("initial analysis");
        let primary = sidecar_path(&audio_path);
        assert!(primary.is_file());
        assert!(cache_path.is_file(), "cache sidecar should be written");

        let mut cached: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&primary).expect("read primary"))
                .expect("parse primary");
        cached["version"] = serde_json::json!(1);
        fs::write(&primary, cached.to_string()).expect("write invalid primary");

        // Make the audio undecodable while keeping its size unchanged; the cache sidecar must
        // still satisfy the lookup without decoding.
        let size = fs::metadata(&audio_path).expect("metadata").len() as usize;
        fs::write(&audio_path, vec![0_u8; size]).expect("overwrite audio");
        let second = engine
            .analyze_file_with_cache_and_progress(
                &audio_path,
                Some(&cache_path),
                "Tone",
                None,
                None,
                None,
                None,
            )
            .expect("cache-sidecar fallback");
        assert_eq!(second, first);
    }

    #[test]
    fn read_valid_sidecar_file_validates_new_fields_and_caps() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sidecar = dir.path().join("track.webm.analysis.v1");
        let record = TrackAnalysisData {
            file_size: 4096,
            duration_secs: 180.0,
            confidence: 0.8,
            intro_energy: Some(0.2),
            outro_energy: Some(0.4),
            energy_curve: vec![0.25; 16],
            rms_dbfs: Some(-14.0),
            peak_dbfs: Some(-1.0),
            key_camelot: Some("8A".to_owned()),
            key_name: Some("A minor".to_owned()),
            key_confidence: Some(0.8),
            vocal_score: Some(0.35),
            ..TrackAnalysisData::default()
        };
        fs::write(&sidecar, serde_json::to_string(&record).expect("serialize"))
            .expect("write sidecar");
        assert!(AnalysisEngine::read_valid_sidecar_file(&sidecar, 4096).is_some());
        assert!(AnalysisEngine::read_valid_sidecar_file(&sidecar, 4095).is_none());

        let mut too_long = record.clone();
        too_long.energy_curve = vec![0.0; dsp::MAX_ENERGY_CURVE_POINTS + 1];
        fs::write(
            &sidecar,
            serde_json::to_string(&too_long).expect("serialize"),
        )
        .expect("write sidecar");
        assert!(AnalysisEngine::read_valid_sidecar_file(&sidecar, 4096).is_none());

        let mut bad_key = record.clone();
        bad_key.key_camelot = Some("x".repeat(MAX_KEY_STRING_BYTES + 1));
        fs::write(
            &sidecar,
            serde_json::to_string(&bad_key).expect("serialize"),
        )
        .expect("write sidecar");
        assert!(AnalysisEngine::read_valid_sidecar_file(&sidecar, 4096).is_none());

        let mut non_finite = record;
        non_finite.vocal_score = Some(f32::NAN);
        assert!(!is_valid_record(&non_finite, 4096));
        non_finite.vocal_score = Some(0.2);
        non_finite.rms_dbfs = Some(f32::INFINITY);
        assert!(!is_valid_record(&non_finite, 4096));
    }

    #[test]
    fn legacy_sidecars_without_curve_refinement_fields_still_validate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sidecar = dir.path().join("legacy.analysis.v1");
        let legacy = serde_json::json!({
            "version": ANALYSIS_VERSION,
            "file_size": 1024,
            "models_version": MODELS_VERSION,
            "duration_secs": 180.0,
            "bpm": 120.0,
            "bpm_confidence": 0.8,
            "beats": [0.5, 1.0],
            "downbeats": [0.5],
            "intro_cue_secs": 2.0,
            "outro_cue_secs": 170.0,
            "energy": 0.6,
            "low_band_energy": 0.4,
            "brightness": 0.3,
            "style_scores": [],
            "style_vector": [],
            "style_tags": [],
            "confidence": 0.8,
            "source": "local"
        });
        fs::write(&sidecar, legacy.to_string()).expect("write legacy sidecar");
        let record = AnalysisEngine::read_valid_sidecar_file(&sidecar, 1024)
            .expect("legacy sidecar without newer optional fields must validate");
        assert_eq!(record.intro_cue_secs, Some(2.0));
        assert_eq!(record.outro_cue_secs, Some(170.0));
        assert!(record.energy_curve.is_empty());
        assert_eq!(
            dsp::refine_cue_secs(
                &record.energy_curve,
                record.duration_secs,
                record.intro_cue_secs,
                record.outro_cue_secs,
            ),
            (Some(2.0), Some(170.0))
        );
    }

    #[test]
    fn vocal_score_maps_vocal_labels_and_ignores_non_vocal_lookalikes() {
        let labels: Vec<String> = AUIDOSET_LABELS.lines().map(str::to_owned).collect();
        let mut probs = vec![0.0_f32; labels.len()];
        for label in ["Singing", "Speech", "Rapping"] {
            let index = labels
                .iter()
                .position(|candidate| candidate == label)
                .expect("AudioSet label present");
            probs[index] = 0.2;
        }
        for label in [
            "Singing bowl",
            "Bird vocalization, bird call, bird song",
            "Whale vocalization",
        ] {
            if let Some(index) = labels.iter().position(|candidate| candidate == label) {
                probs[index] = 0.9;
            }
        }
        let score = vocal_score_from_probs(&probs, &labels);
        assert!(
            (score - 0.6).abs() < 1.0e-5,
            "expected 0.6 from three vocal labels, got {score}"
        );
        let mut clamped = vec![0.0_f32; labels.len()];
        if let Some(index) = labels.iter().position(|label| label == "Singing") {
            clamped[index] = 0.9;
        }
        if let Some(index) = labels.iter().position(|label| label == "Speech") {
            clamped[index] = 0.8;
        }
        assert_eq!(vocal_score_from_probs(&clamped, &labels), 1.0);
    }

    #[test]
    fn streaming_dsp_builds_energy_curve_intro_outro_and_dbfs() {
        let sample_rate = 32_000_u32;
        let quiet = vec![0.01_f32; sample_rate as usize];
        let loud = vec![0.5_f32; sample_rate as usize];
        let mut accumulator = dsp::DspAccumulator::new(sample_rate);
        for chunk in [&quiet, &loud, &loud, &quiet] {
            accumulator.push(chunk);
        }
        let summary = accumulator.finish_cancellable(None).expect("summary");
        assert!((summary.duration_secs - 4.0).abs() < 0.01);
        assert!(
            summary.energy_curve.len() >= 7 && summary.energy_curve.len() <= 9,
            "expected ~2 Hz curve over 4 s, got {}",
            summary.energy_curve.len()
        );
        assert!(
            summary
                .energy_curve
                .iter()
                .all(|value| (0.0..=1.0).contains(value))
        );
        let rms = summary.rms_dbfs.expect("rms dBFS");
        let peak = summary.peak_dbfs.expect("peak dBFS");
        assert!(rms.is_finite() && peak.is_finite());
        assert!(rms < 0.0 && peak > rms);
        let intro = dsp::edge_energy(&quiet, sample_rate, false, 15.0).expect("intro energy");
        let outro = dsp::edge_energy(&loud, sample_rate, true, 15.0).expect("outro energy");
        assert!(intro < 0.1);
        assert!(outro > 0.9);
    }

    #[test]
    fn analysis_duration_ignores_short_fragmented_mp4_hint() {
        // SoundCloud fragmented M4A headers can report the init segment (~10 s) while the decoded
        // stream spans minutes; the decoded span must win.
        assert!(
            (audio::resolve_analysis_duration_secs(Some(10.0078), 251.03) - 251.03).abs() < 1e-6
        );
        assert!((audio::resolve_analysis_duration_secs(Some(251.03), 251.0) - 251.03).abs() < 1e-6);
        assert!((audio::resolve_analysis_duration_secs(None, 214.07) - 214.07).abs() < 1e-6);
        assert_eq!(audio::resolve_analysis_duration_secs(Some(0.0), 0.0), 0.0);
    }

    #[test]
    fn canonical_tempo_normalizes_half_time_and_keeps_alternates() {
        assert!((canonical_tempo(75.0) - 150.0).abs() < 1e-9);
        assert!((canonical_tempo(142.857) - 142.857).abs() < 1e-9);
        assert!((canonical_tempo(190.0) - 95.0).abs() < 1e-9);
        let alternates = tempo_alternates(Some(150.0), Some(75.0));
        assert!(alternates.contains(&75.0));
        assert!(alternates.iter().all(|value| (value - 150.0).abs() > 0.01));
        let alternates = tempo_alternates(Some(142.857), Some(142.857));
        assert!(
            alternates
                .iter()
                .any(|value| (*value - 71.4285).abs() < 0.01)
        );
        assert!(tempo_alternates(Some(150.0), None).contains(&75.0));
    }

    #[test]
    fn loudness_fields_are_additive_validated_and_backward_compatible() {
        let mut record = TrackAnalysisData {
            file_size: 4096,
            duration_secs: 180.0,
            integrated_lufs: Some(-14.5),
            true_peak_dbfs: Some(-1.0),
            loudness_version: Some(party_audio::LOUDNESS_ALGORITHM_VERSION),
            ..TrackAnalysisData::default()
        };
        assert!(is_valid_record(&record, 4096));
        let json = serde_json::to_string(&record).expect("serialize loudness sidecar");
        let parsed: TrackAnalysisData = serde_json::from_str(&json).expect("parse sidecar");
        assert_eq!(parsed, record);

        // Old sidecars without loudness fields parse with None fields.
        let legacy = r#"{
            "version": 2,
            "file_size": 4096,
            "models_version": "test",
            "duration_secs": 180.0,
            "bpm": null,
            "bpm_confidence": 0.0,
            "beats": [],
            "downbeats": [],
            "intro_cue_secs": null,
            "outro_cue_secs": null,
            "energy": null,
            "low_band_energy": 0.0,
            "brightness": 0.0,
            "style_scores": [],
            "style_vector": [],
            "style_tags": [],
            "confidence": 0.0,
            "source": "none"
        }"#;
        let legacy_parsed: TrackAnalysisData =
            serde_json::from_str(legacy).expect("legacy sidecar parses");
        assert_eq!(legacy_parsed.integrated_lufs, None);
        assert_eq!(legacy_parsed.true_peak_dbfs, None);
        assert_eq!(legacy_parsed.loudness_version, None);

        // Non-finite loudness fields are rejected by validation.
        record.integrated_lufs = Some(f32::NAN);
        assert!(!is_valid_record(&record, 4096));
        record.integrated_lufs = Some(-14.5);
        record.true_peak_dbfs = Some(f32::INFINITY);
        assert!(!is_valid_record(&record, 4096));
        record.true_peak_dbfs = Some(-1.0);
        record.loudness_version = Some(0);
        assert!(!is_valid_record(&record, 4096));
    }

    #[test]
    fn engines_share_lazy_model_registry_and_reset_per_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let options = AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        };
        let mut first = AnalysisEngine::new(options.clone());
        let second = AnalysisEngine::new(options.clone());
        assert!(Arc::ptr_eq(&first.shared_models(), &second.shared_models()));
        assert_eq!(first.shared_models().stats().load_attempts, 0);
        assert_eq!(first.models_error(), None);
        first.reset_models();
        assert_eq!(first.shared_models().stats().resets, 1);
        first.set_models_dir(dir.path().join("other-models"));
        assert!(!Arc::ptr_eq(
            &first.shared_models(),
            &second.shared_models()
        ));
        assert_eq!(first.shared_models().stats().load_attempts, 0);
        assert_eq!(first.inference_thread_count(), inference_thread_count());

        let mut warm = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("warm-models"),
            reccobeats_enabled: false,
            local_models_enabled: true,
            allow_audio_upload: false,
        });
        let cancel = AtomicBool::new(true);
        warm.warm_models_cancellable(Some(&cancel));
        assert_eq!(warm.shared_models().stats().load_attempts, 0);
        assert_eq!(warm.models_error(), None);
    }

    #[test]
    fn single_decode_outcome_contains_waveform_and_fingerprint() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let outcome = engine
            .analyze_file_with_options_and_waveform(
                &audio_path,
                None,
                "Tone",
                None,
                None,
                None,
                None,
                false,
                false,
            )
            .expect("analysis outcome");
        let waveform = outcome.waveform.expect("single decode waveform");
        assert_eq!(
            waveform.peaks.len(),
            usize::from(waveform::WAVEFORM_DEFAULT_BINS)
        );
        assert!(waveform.duration_secs > 0.4);
        assert!(waveform.peaks.iter().any(|peak| *peak > 0.0));
        let fingerprint = outcome.data.audio_fingerprint.clone().expect("fingerprint");
        assert_eq!(fingerprint.len(), 64);
        assert!(
            fingerprint
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        );
        assert!(is_valid_record(&outcome.data, outcome.data.file_size));
        let blob = encode_waveform_blob(&waveform.peaks, waveform.duration_secs)
            .expect("encode waveform blob");
        assert_eq!(blob.len(), 8 + waveform.peaks.len());
        let decoded = decode_waveform_blob(&blob).expect("decode waveform blob");
        assert_eq!(decoded.peaks.len(), waveform.peaks.len());

        // A second decode of the same bytes yields the same fingerprint.
        let again = analyze_waveform_file(&audio_path, 32, None).expect("waveform file");
        assert_eq!(again.peaks.len(), 32);
        let mut engine_two = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let outcome_two = engine_two
            .analyze_file_with_options_and_waveform(
                &audio_path,
                None,
                "Tone",
                None,
                None,
                None,
                None,
                false,
                false,
            )
            .expect("second outcome");
        assert_eq!(outcome_two.data.audio_fingerprint, Some(fingerprint));
    }

    #[test]
    fn inference_cache_hit_skips_onnx_and_reproduces_analysis() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let mut baseline = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("baseline-models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let baseline_outcome = baseline
            .analyze_file_with_options_and_waveform(
                &audio_path,
                None,
                "Tone",
                None,
                None,
                None,
                None,
                false,
                false,
            )
            .expect("baseline analysis");
        let fingerprint = baseline_outcome
            .data
            .audio_fingerprint
            .clone()
            .expect("baseline fingerprint");

        let cache = Arc::new(MemoryInferenceCache::new(64 * 1024));
        let rhythm_key = InferenceCacheKey::new(fingerprint.clone(), InferenceStage::Rhythm);
        let rhythm = RhythmResult {
            bpm: Some(128.0),
            bpm_raw: Some(128.0),
            bpm_alternates: vec![64.0],
            bpm_confidence: 0.8,
            beats: vec![0.5, 1.0, 1.5],
            downbeats: vec![0.5],
            confidence: 0.75,
        };
        let rhythm_bytes = cache::encode_cached_output(&rhythm_key, &rhythm).expect("rhythm bytes");
        cache.put(&rhythm_key, &rhythm_bytes);
        let style_key = InferenceCacheKey::new(fingerprint.clone(), InferenceStage::Style);
        let style = StyleInference {
            probs: vec![0.9, 0.1],
            tags: vec!["House".to_owned()],
            categories: [0.9, 0.0, 0.0, 0.0],
            energy: 0.8,
            vocal_score: 0.1,
        };
        let style_bytes = cache::encode_cached_output(&style_key, &style).expect("style bytes");
        cache.put(&style_key, &style_bytes);

        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("cached-models"),
            reccobeats_enabled: false,
            local_models_enabled: true,
            allow_audio_upload: false,
        });
        let cache_trait: Arc<dyn InferenceCache> = cache.clone();
        engine.set_inference_cache(Some(cache_trait));
        let outcome = engine
            .analyze_file_with_options_and_waveform(
                &audio_path,
                None,
                "Tone",
                None,
                None,
                None,
                None,
                false,
                false,
            )
            .expect("cached analysis");
        assert_eq!(outcome.data.bpm, Some(128.0));
        assert_eq!(outcome.data.beats, vec![0.5, 1.0, 1.5]);
        assert_eq!(outcome.data.style_tags, vec!["House".to_owned()]);
        assert_eq!(outcome.data.source, "local");
        assert!(outcome.data.confidence >= 0.75);
        assert!(outcome.waveform.is_some());
        assert_eq!(engine.shared_models().stats().load_attempts, 0);
        assert!(cache.stats().hits >= 2);

        // Changing model version or stage params invalidates cached payload decoding.
        let invalid_key = rhythm_key.clone().with_model_version("other-model");
        assert!(engine.cached_rhythm(&invalid_key).is_none());
    }

    #[test]
    fn cancelled_analysis_never_writes_inference_cache_entries() {
        use std::collections::HashMap;

        #[derive(Default)]
        struct SpyCache {
            puts: std::sync::atomic::AtomicUsize,
            entries: Mutex<HashMap<InferenceCacheKey, Vec<u8>>>,
        }
        impl InferenceCache for SpyCache {
            fn get(&self, key: &InferenceCacheKey) -> Option<Vec<u8>> {
                self.entries
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get(key)
                    .cloned()
            }

            fn put(&self, key: &InferenceCacheKey, output: &[u8]) {
                self.puts.fetch_add(1, Ordering::SeqCst);
                self.entries
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(key.clone(), output.to_vec());
            }
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let cache = Arc::new(SpyCache::default());
        let cache_trait: Arc<dyn InferenceCache> = cache.clone();
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: true,
            allow_audio_upload: false,
        });
        engine.set_inference_cache(Some(cache_trait));
        let cancel = AtomicBool::new(false);
        let mut partial = |record: &TrackAnalysisData| {
            if record.source == "dsp" {
                cancel.store(true, Ordering::SeqCst);
            }
        };
        let partial_callback: &mut dyn FnMut(&TrackAnalysisData) = &mut partial;
        let error = engine
            .analyze_file_with_options_and_waveform(
                &audio_path,
                None,
                "Tone",
                None,
                Some(&cancel),
                None,
                Some(partial_callback),
                false,
                false,
            )
            .expect_err("cancelled analysis");
        assert_eq!(error, ANALYSIS_CANCELLED_ERROR);
        assert_eq!(cache.puts.load(Ordering::SeqCst), 0);
        assert!(cache.entries.lock().expect("entries").is_empty());
    }

    #[test]
    fn loudness_gain_cache_helpers_derive_deterministic_entries() {
        let mut record = TrackAnalysisData {
            version: ANALYSIS_VERSION,
            file_size: 4096,
            models_version: MODELS_VERSION.to_owned(),
            duration_secs: 180.0,
            rms_dbfs: Some(-15.0),
            peak_dbfs: Some(-1.0),
            integrated_lufs: Some(-14.0),
            true_peak_dbfs: Some(-0.8),
            loudness_version: Some(party_audio::LOUDNESS_ALGORITHM_VERSION),
            audio_fingerprint: Some("a".repeat(64)),
            ..TrackAnalysisData::default()
        };
        let params = party_audio::GainParams::default();
        let (key, cached) =
            cached_gain_for_analysis(&record, "local:track-1", None, &params).expect("cached gain");
        assert_eq!(key.track_key, "local:track-1");
        assert_eq!(key.content_fingerprint, "a".repeat(64));
        assert_eq!(key.file_size, 4096);
        assert_eq!(key.analysis_version, ANALYSIS_VERSION);
        assert_eq!(key.models_version, MODELS_VERSION);
        assert_eq!(cached.plan.source, party_audio::GainSource::Loudness);
        assert!(cached.plan.gain_linear.is_finite());
        assert!(cached.plan.gain_linear > 0.0);
        let (_, cached_again) =
            cached_gain_for_analysis(&record, "local:track-1", None, &params).expect("cached gain");
        assert_eq!(cached, cached_again);

        let overridden = gain_cache_key_for_analysis(&record, "local:track-1", Some("external-fp"))
            .expect("override fingerprint");
        assert_eq!(overridden.content_fingerprint, "external-fp");
        record.audio_fingerprint = None;
        assert!(gain_cache_key_for_analysis(&record, "local:track-1", None).is_none());
    }
}
