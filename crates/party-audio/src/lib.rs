//! `party-audio` — playback primitives for party-player.
//!
//! - [`fade`] contains pure, backend-independent fade envelopes (tested offline).
//! - [`opus`] contains pure-Rust WebM/Ogg Opus decoding (Symphonia demux + `opus-decoder`).
//! - [`automation`] contains pure Auto-DJ transition scheduling and biquad DSP (offline-testable).
//! - [`effects`] contains preallocated deterministic delay/reverb/saturation/riser primitives.
//! - [`control`] contains precomputed control-rate automation curves and the bounded curve cache.
//! - [`render`] contains the shared sample-clocked dual-deck transition renderer.
//! - [`loudness`] contains streaming EBU R128/true-peak measurement, gain plans and gain cache.
//! - [`waveform`] contains the shared bounded-memory waveform accumulator and peak folding.
//! - [`limiter`] contains the deterministic master-bus true-peak limiter.
//! - [`preload`] contains bounded next-track preload handle/limits types.
//! - [`playback`] (feature `rodio`) contains the cpal/rodio output backend used by the Master.
//!
//! Keeping fade, decode and automation logic here rather than inside the backend lets the future
//! Android (AAudio) and desktop engines share identical envelopes, decoders and filters.

pub mod automation;
pub mod control;
pub mod effects;
pub mod fade;
pub mod limiter;
pub mod loudness;
pub mod opus;
pub mod preload;
pub mod render;
pub mod waveform;

#[cfg(feature = "rodio")]
pub mod playback;
#[cfg(feature = "rodio")]
mod symphonia_source;

pub use automation::{
    BassSwapSchedule, Deck, DeckProcessor, DelaySchedule, EchoOutSchedule, FilterSweepSchedule,
    HighPassInSchedule, ReverbSchedule, RiserSchedule, SaturationSchedule, TransitionAutomation,
    render_transition_pcm,
};
pub use control::{
    AUTOMATION_CACHE_DEFAULT_BYTES, AutomationCache, AutomationCacheKey, AutomationCacheStats,
    ControlCurves, control_interval_frames, decision_digest,
};
pub use effects::{DelayEffect, ReverbEffect, RiserEffect, SaturationEffect};
pub use fade::{FadeCurve, FadeEnvelope};
pub use limiter::{
    LIMITER_DEFAULT_CEILING_DBTP, LIMITER_DEFAULT_LOOKAHEAD_SECS, LIMITER_DEFAULT_RELEASE_SECS,
    LimiterDiagnostics, LimiterSettings, TruePeakLimiter, limit_pcm_in_place,
};
pub use loudness::{
    CachedGain, GAIN_CACHE_DEFAULT_CAPACITY, GAIN_CACHE_MAX_FILE_BYTES, GainCache, GainCacheFile,
    GainCacheKey, GainCacheRecord, GainCacheStats, GainParams, GainPlan, GainSource,
    LOUDNESS_GAIN_LINEAR_MAX, LOUDNESS_GAIN_LINEAR_MIN, LOUDNESS_MAX_BOOST_DB, LOUDNESS_MAX_CUT_DB,
    LOUDNESS_TARGET_LUFS, LOUDNESS_TRUE_PEAK_HEADROOM_DBTP, LoudnessMeasurement, LoudnessMeter,
    MAX_LOUDNESS_SAMPLE_RATE, TruePeakMeter, calculate_gain_plan, calculate_gain_plan_with,
    legacy_gain_linear, read_gain_cache_file, write_gain_cache_file,
};
pub use opus::{
    DecodedOpusPcm, EBML_MAGIC, OGG_MAGIC, OPUS_SAMPLE_RATE_HZ, OpusDecodeError, OpusFileDecoder,
    decode_opus_file, decode_opus_mono_ranges, has_opus_container_magic, probe_opus_duration_secs,
};
pub use party_core::autodj::{
    DIRECTOR_ALGORITHM_VERSION, DSP_ALGORITHM_VERSION, EFFECTS_VERSION, GAIN_ALGORITHM_VERSION,
    GAIN_CACHE_SCHEMA_VERSION, LOUDNESS_ALGORITHM_VERSION, PLAN_CACHE_SCHEMA_VERSION,
};
pub use party_core::{
    AutoDjMixMode, MixModeSource, TransitionDecision, TransitionEffect, TransitionStyle,
};
#[cfg(feature = "rodio")]
pub use preload::spawn_preload_for_path;
pub use preload::{
    PRELOAD_DEFAULT_MAX_BYTES, PRELOAD_DEFAULT_MAX_SECS, PRELOAD_MAX_ACTIVE, PRELOAD_MAX_BYTES,
    PRELOAD_MAX_SECS, PreloadBuffer, PreloadHandle, PreloadLimits, PreloadManager, PreloadState,
    PreloadStatus,
};
pub use render::{
    RendererConfig, RendererError, TransitionMixRenderer, render_transition_pcm_unlimited,
    render_transition_pcm_with_config,
};
pub use waveform::{
    MAX_WAVEFORM_BINS, MIN_WAVEFORM_BINS, WAVEFORM_DEFAULT_BINS, WaveformAccumulator,
    WaveformAnalysis, clamp_waveform_bins, normalize_waveform_peaks, waveform_peaks_from_blocks,
};

#[cfg(feature = "rodio")]
pub use playback::{
    AudioError, AudioPlayer, PlaybackStatus, ReadSeek, SeekOrigin, SeekOutcome, StreamReader,
    StreamingInput, TransitionPhase, TransitionStatus, analyze_waveform_from_source_with_duration,
    analyze_waveform_with_duration, analyze_waveform_with_duration_cancellable, compute_waveform,
    compute_waveform_from_source, compute_waveform_from_source_with_duration,
    compute_waveform_with_duration, probe_audio_duration,
};
