//! `party-audio` — playback primitives for party-player.
//!
//! - [`fade`] contains pure, backend-independent fade envelopes (tested offline).
//! - [`opus`] contains pure-Rust WebM/Ogg Opus decoding (Symphonia demux + `opus-decoder`).
//! - [`automation`] contains pure Auto-DJ transition scheduling and biquad DSP (offline-testable).
//! - [`playback`] (feature `rodio`) contains the cpal/rodio output backend used by the Master.
//!
//! Keeping fade, decode and automation logic here rather than inside the backend lets the future
//! Android (AAudio) and desktop engines share identical envelopes, decoders and filters.

pub mod automation;
pub mod fade;
pub mod opus;

#[cfg(feature = "rodio")]
pub mod playback;

pub use automation::{
    BassSwapSchedule, Deck, DeckProcessor, FilterSweepSchedule, TransitionAutomation,
    render_transition_pcm,
};
pub use fade::{FadeCurve, FadeEnvelope};
pub use opus::{
    DecodedOpusPcm, EBML_MAGIC, OGG_MAGIC, OPUS_SAMPLE_RATE_HZ, OpusDecodeError, OpusFileDecoder,
    decode_opus_file, decode_opus_mono_ranges, has_opus_container_magic, probe_opus_duration_secs,
};
pub use party_core::{TransitionDecision, TransitionEffect, TransitionStyle};

#[cfg(feature = "rodio")]
pub use playback::{
    AudioError, AudioPlayer, PlaybackStatus, ReadSeek, SeekOrigin, SeekOutcome, StreamReader,
    StreamingInput, TransitionPhase, TransitionStatus, WaveformAnalysis,
    analyze_waveform_from_source_with_duration, analyze_waveform_with_duration,
    analyze_waveform_with_duration_cancellable, compute_waveform, compute_waveform_from_source,
    compute_waveform_from_source_with_duration, compute_waveform_with_duration,
    probe_audio_duration,
};
