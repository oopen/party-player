//! Real audio output backend using `rodio` 0.23 (cpal).
//!
//! This module is compiled only when the `rodio` feature is enabled. [`AudioPlayer`] owns one
//! lazily-opened persistent output sink/mixer shared by all tracks and transitions, and supports:
//!
//! - single-track playback of any file rodio decodes (AAC/M4A, MP3, FLAC, WAV, Ogg Vorbis) plus
//!   WebM/Matroska and Ogg Opus through the pure-Rust decoder in [`crate::opus`];
//! - producer-thread decoding into a bounded PCM channel with prebuffering and producer-side
//!   fade/gain DSP, so the cpal callback never decodes or blocks;
//! - real seeking, duration reporting and XRUN diagnostics on [`PlaybackStatus`];
//! - Auto-DJ transition playback between two local files driven by a
//!   `party_core::autodj::TransitionDecision` (two rodio [`Player`]s on the same shared mixer, with
//!   sample-clock gain envelopes and biquad automation supplied by [`crate::automation`]);
//! - streaming waveform peak extraction through [`compute_waveform`].
//!
//! ## Transition timing model and limits
//!
//! Each deck is wrapped in a custom [`rodio::Source`] that applies the pure
//! [`crate::automation::DeckProcessor`] per frame, so gain envelopes, bass-swap/low-pass/high-pass
//! filtering and outgoing echo are sample-accurate on that deck's own rendered sample clock. Two
//! decks run on two rodio players on the same mixer. A lightweight scheduler thread starts the
//! incoming deck when the outgoing player's rendered position reaches `incoming_play_at_secs`;
//! rodio updates that
//! position every 5 ms via its periodic access hook, so cross-deck start alignment has
//! millisecond-scale jitter (typically within one rodio control period plus output buffer
//! latency) rather than sample accuracy. `incoming_start_secs` is applied as an accurate seek of
//! the incoming source before it is queued. Opus seeks scan container packets by TOC duration and
//! decode only a short pre-roll window before the target (fast regardless of the cue position);
//! other formats use rodio's built-in seeking. A future shared render core can schedule both decks
//! from one sample clock without changing the automation model.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rodio::cpal::traits::HostTrait;
use rodio::mixer::Mixer;
use rodio::source::SeekError;
use rodio::{
    ChannelCount, Decoder, DeviceSinkBuilder, DeviceTrait, MixerDeviceSink, Player, SampleRate,
    Source,
};
use thiserror::Error;

use crate::automation::{DEFAULT_OUTGOING_FADE_IN_SECS, Deck, DeckProcessor, TransitionAutomation};
use crate::opus::{self, OPUS_SAMPLE_RATE_HZ, OpusDecodeError, OpusFileDecoder};

/// Errors returned by the audio playback backend.
#[derive(Debug, Error)]
pub enum AudioError {
    /// No output device could be opened.
    #[error("audio output unavailable: {0}")]
    OutputUnavailable(String),

    /// The audio file could not be decoded (unsupported codec/container or corrupt file).
    #[error("failed to decode {path}: {message}")]
    Decode {
        /// File that failed to decode.
        path: String,
        /// Decoder error message.
        message: String,
    },

    /// The requested seek could not be performed (nothing playing, the track is still
    /// downloading, the position is invalid, the decoder does not support seeking or a newer
    /// action cancelled it).
    #[error("seek failed: {0}")]
    SeekFailed(String),

    /// Filesystem error opening the file.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Internal state lock was poisoned.
    #[error("playback state is unavailable")]
    StatePoisoned,

    /// No compatible Auto-DJ transition can be attached or promoted right now.
    #[error("transition failed: {0}")]
    Transition(String),
}

impl AudioError {
    fn decode(path: &Path, message: impl std::fmt::Display) -> Self {
        Self::Decode {
            path: path.display().to_string(),
            message: message.to_string(),
        }
    }
}

/// Readable, seekable, thread-safe reader trait used for streaming audio sources.
pub trait ReadSeek: Read + Seek + Send + Sync {}
impl<T: Read + Seek + Send + Sync> ReadSeek for T {}

/// Boxed reader used to open a streaming audio source (reopened when seeking).
pub type StreamReader = Box<dyn ReadSeek + 'static>;

/// Reopenable streaming input for a track that is still being downloaded into a growing file.
///
/// `open` is called once per decoder open (initial playback and seeks) and must return a fresh
/// independent reader positioned at byte 0. The optional extension is used as a container hint
/// (`webm`, `m4a`, `mp3`, ...) and `byte_len` is forwarded when the total size is known.
#[derive(Clone)]
pub struct StreamingInput {
    path: PathBuf,
    extension: Option<String>,
    byte_len: Option<u64>,
    open: Arc<dyn Fn() -> StreamReader + Send + Sync>,
}

impl std::fmt::Debug for StreamingInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StreamingInput")
            .field("path", &self.path)
            .field("extension", &self.extension)
            .field("byte_len", &self.byte_len)
            .finish_non_exhaustive()
    }
}

impl StreamingInput {
    /// Creates a streaming input backed by `open`.
    #[must_use]
    pub fn new(
        path: impl Into<PathBuf>,
        extension: Option<String>,
        byte_len: Option<u64>,
        open: impl Fn() -> StreamReader + Send + Sync + 'static,
    ) -> Self {
        Self {
            path: path.into(),
            extension,
            byte_len,
            open: Arc::new(open),
        }
    }

    /// Display/temporary path associated with this stream.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Optional container hint extension (for example `webm` or `m4a`).
    #[must_use]
    pub fn extension(&self) -> Option<&str> {
        self.extension.as_deref()
    }

    /// Optional total byte length when known.
    #[must_use]
    pub fn byte_len(&self) -> Option<u64> {
        self.byte_len
    }

    /// Opens a fresh reader at byte 0.
    #[must_use]
    pub fn open_reader(&self) -> StreamReader {
        (self.open)()
    }
}

#[derive(Clone)]
struct RawSourceSpec {
    path: PathBuf,
    extension: Option<String>,
    byte_len: Option<u64>,
    stream: Option<StreamingInput>,
}

impl RawSourceSpec {
    fn from_path(path: &Path) -> Self {
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase);
        Self {
            path: path.to_path_buf(),
            extension,
            byte_len: None,
            stream: None,
        }
    }

    fn from_stream(stream: &StreamingInput) -> Self {
        Self {
            path: stream.path().to_path_buf(),
            extension: stream
                .extension()
                .map(|value| value.trim_start_matches('.').to_ascii_lowercase()),
            byte_len: stream.byte_len(),
            stream: Some(stream.clone()),
        }
    }
}

fn open_opus_decoder(spec: &RawSourceSpec) -> Result<OpusFileDecoder, OpusDecodeError> {
    match &spec.stream {
        Some(stream) => OpusFileDecoder::open_reader(
            stream.open_reader(),
            spec.extension.as_deref(),
            spec.byte_len,
        ),
        None => OpusFileDecoder::open(&spec.path),
    }
}

/// Serializable-ish status snapshot for the UI.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackStatus {
    /// Whether a track is loaded and not yet finished.
    pub playing: bool,
    /// Whether playback is paused.
    pub paused: bool,
    /// Path of the active file, if any.
    pub path: Option<String>,
    /// Playback position in seconds, if available.
    pub position_secs: Option<f64>,
    /// Total duration of the active track in seconds, when known from the decoder or a hint.
    pub duration_secs: Option<f64>,
    /// Current output volume (`0.0..=1.0`).
    pub volume: f32,
    /// Number of cpal XRUN (buffer underrun/overrun) errors reported by the shared stream.
    pub xruns: u64,
    /// Whether the active track can be seeked right now.
    ///
    /// Streaming sources that are still downloading are intentionally non-seekable until the
    /// complete file is relinked. Active Auto-DJ transitions remain seekable: the seek interrupts
    /// the mix and promotes the relevant deck to normal single-track playback.
    pub seekable: bool,
}

/// Which deck a successful seek operated on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekOrigin {
    /// Normal single-track playback.
    Single,
    /// Outgoing track of an Auto-DJ transition (outgoing-only or overlapping).
    TransitionOutgoing,
    /// Incoming track of an Auto-DJ transition after the outgoing deck ended.
    TransitionIncoming,
}

/// Result of [`AudioPlayer::seek_detailed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeekOutcome {
    /// The seek committed on the given deck/path.
    Applied {
        /// Which deck was seeked.
        origin: SeekOrigin,
        /// File path of the track now playing as single-track playback.
        path: PathBuf,
    },
    /// The seek was superseded by another playback mutation and did not commit.
    Cancelled,
}

/// Current phase of a playing Auto-DJ transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionPhase {
    /// Outgoing deck playing before the incoming deck is scheduled to start.
    OutgoingOnly,
    /// Both decks are active simultaneously (crossfade styles).
    Overlapping,
    /// Outgoing deck has stopped; incoming deck continues to the end of its file.
    IncomingOnly,
    /// Transition playback reached the end of the incoming file or was stopped.
    Finished,
}

/// Detailed status snapshot of an active or just-finished transition.
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionStatus {
    /// Whether audio is still playing.
    pub active: bool,
    /// Current transition phase.
    pub phase: TransitionPhase,
    /// Whether the transition was paused by the host.
    pub paused: bool,
    /// Outgoing file path.
    pub outgoing_path: String,
    /// Incoming file path.
    pub incoming_path: String,
    /// Estimated position on the outgoing track timeline in seconds.
    pub timeline_secs: f64,
    /// Outgoing player position in seconds.
    pub outgoing_position_secs: f64,
    /// Incoming file position in seconds once the incoming deck has started.
    pub incoming_position_secs: Option<f64>,
    /// Whether the outgoing player still has audio queued.
    pub outgoing_active: bool,
    /// Whether the incoming player has started and still has audio queued.
    pub incoming_active: bool,
    /// Current master output volume (`0.0..=1.0`).
    pub volume: f32,
}

/// Pure-Rust Opus source adapter implementing [`rodio::Source`].
///
/// Decodes WebM/Ogg Opus packets on demand at 48 kHz (mono or stereo). Rodio's mixer converts the
/// sample rate and channel count to the output device. Seeking reopens the file, demuxes packets
/// without decoding until the pre-roll window and decodes only from there to the exact target
/// frame, keeping seeks fast even deep into long files.
struct OpusSource {
    spec: RawSourceSpec,
    decoder: OpusFileDecoder,
    channels: ChannelCount,
    sample_rate: SampleRate,
    total_duration: Option<Duration>,
    chunk_pos: usize,
    chunk_len: usize,
    exhausted: bool,
    seek_cancel: Option<Arc<AtomicBool>>,
}

impl OpusSource {
    #[cfg(test)]
    fn open(spec: &RawSourceSpec) -> Result<Self, OpusDecodeError> {
        Self::open_with_cancel(spec, None)
    }

    fn open_with_cancel(
        spec: &RawSourceSpec,
        seek_cancel: Option<Arc<AtomicBool>>,
    ) -> Result<Self, OpusDecodeError> {
        let decoder = open_opus_decoder(spec)?;
        let channels = ChannelCount::new(decoder.channels())
            .ok_or_else(|| OpusDecodeError::Corrupt("Opus stream has zero channels".to_owned()))?;
        let sample_rate = SampleRate::new(OPUS_SAMPLE_RATE_HZ).ok_or_else(|| {
            OpusDecodeError::Unsupported("invalid Opus output sample rate".to_owned())
        })?;
        let total_duration = decoder.total_duration();
        let mut source = Self {
            spec: spec.clone(),
            decoder,
            channels,
            sample_rate,
            total_duration,
            chunk_pos: 0,
            chunk_len: 0,
            exhausted: false,
            seek_cancel,
        };
        // Decode the first packet eagerly so corrupt/empty streams fail at playback request time.
        if !source.load_next_chunk()? {
            return Err(OpusDecodeError::Corrupt(
                "Opus stream contains no decodable audio packets".to_owned(),
            ));
        }
        Ok(source)
    }

    fn load_next_chunk(&mut self) -> Result<bool, OpusDecodeError> {
        self.chunk_pos = 0;
        match self.decoder.next_chunk()? {
            Some(chunk) => {
                self.chunk_len = chunk.len();
                Ok(true)
            }
            None => {
                self.chunk_len = 0;
                self.exhausted = true;
                Ok(false)
            }
        }
    }

    fn seek_to(&mut self, pos: Duration) -> Result<(), SeekError> {
        if self
            .seek_cancel
            .as_deref()
            .is_some_and(|cancel| cancel.load(Ordering::SeqCst))
        {
            return Err(SeekError::Other(Arc::new(OpusDecodeError::Cancelled)));
        }
        let target_secs = pos.as_secs_f64();
        let mut fresh =
            open_opus_decoder(&self.spec).map_err(|error| SeekError::Other(Arc::new(error)))?;
        if target_secs > 0.0 {
            fresh
                .seek_to_secs_cancellable(target_secs, self.seek_cancel.as_deref())
                .map_err(|error| SeekError::Other(Arc::new(error)))?;
        }
        let next_chunk_len = match fresh.next_chunk() {
            Ok(Some(chunk)) => chunk.len(),
            Ok(None) => 0,
            Err(error) => return Err(SeekError::Other(Arc::new(error))),
        };
        self.decoder = fresh;
        self.chunk_pos = 0;
        self.chunk_len = next_chunk_len;
        self.exhausted = next_chunk_len == 0;
        Ok(())
    }
}

impl Iterator for OpusSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.exhausted {
            return None;
        }
        if self.chunk_pos >= self.chunk_len {
            match self.load_next_chunk() {
                Ok(true) => {}
                Ok(false) | Err(_) => {
                    self.exhausted = true;
                    return None;
                }
            }
        }
        let sample = self.decoder.current_chunk().get(self.chunk_pos).copied()?;
        self.chunk_pos += 1;
        Some(sample)
    }
}

impl Source for OpusSource {
    fn current_span_len(&self) -> Option<usize> {
        if self.exhausted || self.chunk_len == 0 {
            Some(0)
        } else {
            Some(self.chunk_len)
        }
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.seek_to(pos)
    }
}

/// Wraps a source and applies a linear fade-in at the start and a linear fade-out over the
/// last `fade_out_secs` of its known duration.
///
/// `start_secs` offsets the envelope clock when playback restarts at a seek position: the
/// tail fade stays aligned to the real track end and a seek inside the fade-in window resumes
/// partway through the ramp instead of fading in from silence again.
struct TailFadeSource {
    inner: Box<dyn Source<Item = f32> + Send>,
    channels: usize,
    sample_rate: u32,
    total_frames: Option<u64>,
    fade_in_frames: u64,
    fade_out_frames: u64,
    elapsed_frames: u64,
    sample_in_frame: usize,
    current_gain: f32,
}

impl TailFadeSource {
    #[cfg(test)]
    fn new(
        inner: Box<dyn Source<Item = f32> + Send>,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
    ) -> Self {
        Self::with_fades(inner, 0.0, fade_out_secs, duration_hint_secs, 0.0)
    }

    fn with_fades(
        inner: Box<dyn Source<Item = f32> + Send>,
        fade_in_secs: f64,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
        start_secs: f64,
    ) -> Self {
        let channels = usize::from(inner.channels().get()).max(1);
        let sample_rate = inner.sample_rate().get();
        let fade_in = sanitized_fade_secs(fade_in_secs).unwrap_or(0.0);
        let fade_out = sanitized_fade_secs(fade_out_secs).unwrap_or(0.0);
        let duration_secs = effective_duration_secs(inner.total_duration(), duration_hint_secs);
        let total_frames =
            duration_secs.map(|seconds| (seconds * f64::from(sample_rate)).round() as u64);
        let fade_in_frames = (fade_in * f64::from(sample_rate)).round() as u64;
        let fade_out_frames = (fade_out * f64::from(sample_rate)).round() as u64;
        let start_frame = if start_secs.is_finite() && start_secs > 0.0 {
            (start_secs * f64::from(sample_rate)).round() as u64
        } else {
            0
        };
        Self {
            inner,
            channels,
            sample_rate,
            total_frames,
            fade_in_frames,
            fade_out_frames,
            elapsed_frames: start_frame,
            sample_in_frame: 0,
            current_gain: 1.0,
        }
    }

    fn gain_at_frame(&self, frame: u64) -> f32 {
        let mut gain = 1.0_f32;
        if self.fade_in_frames > 0 && frame < self.fade_in_frames {
            gain *= (frame as f32 / self.fade_in_frames as f32).clamp(0.0, 1.0);
        }
        if self.fade_out_frames > 0
            && let Some(total) = self.total_frames
        {
            let fade_start = total.saturating_sub(self.fade_out_frames);
            if frame >= fade_start {
                let remaining = total.saturating_sub(frame);
                gain *= (remaining as f32 / self.fade_out_frames as f32).clamp(0.0, 1.0);
            }
        }
        gain.clamp(0.0, 1.0)
    }
}

impl Iterator for TailFadeSource {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let sample = self.inner.next()?;
        if self.sample_in_frame == 0 {
            self.current_gain = self.gain_at_frame(self.elapsed_frames);
        }
        self.sample_in_frame += 1;
        if self.sample_in_frame >= self.channels {
            self.sample_in_frame = 0;
            self.elapsed_frames = self.elapsed_frames.saturating_add(1);
        }
        Some(sample * self.current_gain)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl Source for TailFadeSource {
    fn current_span_len(&self) -> Option<usize> {
        Some(self.channels)
    }

    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.inner.try_seek(pos)?;
        self.elapsed_frames = (pos.as_secs_f64() * f64::from(self.sample_rate)).round() as u64;
        self.sample_in_frame = 0;
        self.current_gain = 1.0;
        Ok(())
    }
}

/// Probes a local audio file without opening an output device and returns its duration.
///
/// Uses the same pure-Rust Opus or rodio/Symphonia decoder path as [`AudioPlayer::play_file`],
/// so it also serves as a decode preflight (corrupt/unsupported files return [`AudioError`]).
pub fn probe_audio_duration(path: &Path) -> Result<Option<f64>, AudioError> {
    let source = open_raw_source(path)?;
    Ok(source
        .total_duration()
        .map(|duration| duration.as_secs_f64()))
}

fn effective_duration_secs(total: Option<Duration>, hint: Option<f64>) -> Option<f64> {
    let total = total
        .map(|duration| duration.as_secs_f64())
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
    let hint = hint.filter(|seconds| seconds.is_finite() && *seconds > 0.0);
    match (total, hint) {
        (Some(total), Some(hint)) => Some(total.min(hint)),
        (Some(total), None) => Some(total),
        (None, Some(hint)) => Some(hint),
        (None, None) => None,
    }
}

fn seek_failure_message(path: &Path, target_secs: f64, error: &SeekError) -> String {
    let reason = match error {
        SeekError::NotSupported { .. } => "seeking is not supported for this audio file",
        _ => "the audio data ends before that position or is damaged",
    };
    format!(
        "cannot seek {} to {target_secs:.3}s: {reason}",
        path.display()
    )
}

/// Minimum static per-track linear gain accepted by the gain-aware playback APIs.
const MIN_TRACK_GAIN: f32 = 0.1;
/// Maximum static per-track linear gain accepted by the gain-aware playback APIs.
const MAX_TRACK_GAIN: f32 = 4.0;

fn sanitize_track_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(MIN_TRACK_GAIN, MAX_TRACK_GAIN)
    } else {
        1.0
    }
}

/// Minimum number of waveform buckets accepted by [`compute_waveform`].
const MIN_WAVEFORM_BINS: usize = 16;
/// Maximum number of waveform buckets accepted by [`compute_waveform`].
const MAX_WAVEFORM_BINS: usize = 512;

/// Waveform peaks plus the duration measured from the decoded stream.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveformAnalysis {
    /// Normalized peaks (`0.0..=1.0`) across the requested bucket count.
    pub peaks: Vec<f32>,
    /// Duration in seconds measured from decoded frames (or the optional hint for empty
    /// streams). This is a reliable fallback when the container exposes no duration (long live
    /// WebM sessions, SoundCloud fragmented MP4).
    pub duration_secs: f64,
}

/// Computes normalized waveform peaks (`0.0..=1.0`) for `path` across `bins` buckets.
///
/// Decodes through the same pure-Rust Opus or rodio/Symphonia path as playback, streaming
/// frames without loading the whole file into memory. `bins` is clamped to `16..=512`; the
/// returned vector always has that clamped length and is normalized so its loudest bucket is
/// `1.0` (all zeros for silence or an empty file).
pub fn compute_waveform(path: &Path, bins: usize) -> Result<Vec<f32>, AudioError> {
    compute_waveform_with_duration(path, bins, None)
}

/// Like [`compute_waveform`], with an optional duration hint (for example from SoundCloud's
/// metadata sidecar) for containers whose decoder does not expose a duration.
///
/// The waveform layout is always based on the actual decoded stream, so an approximate or
/// missing hint never shifts buckets or mixes time scales.
pub fn compute_waveform_with_duration(
    path: &Path,
    bins: usize,
    duration_hint_secs: Option<f64>,
) -> Result<Vec<f32>, AudioError> {
    Ok(analyze_waveform_with_duration(path, bins, duration_hint_secs)?.peaks)
}

/// Analyzes `path` and returns both normalized peaks and the decoded duration fallback.
pub fn analyze_waveform_with_duration(
    path: &Path,
    bins: usize,
    duration_hint_secs: Option<f64>,
) -> Result<WaveformAnalysis, AudioError> {
    analyze_waveform_with_duration_cancellable(path, bins, duration_hint_secs, None)
}

/// Like [`analyze_waveform_with_duration`], with cooperative cancellation.
///
/// Long WebM/Ogg Opus tracks use bounded time-range sampling instead of decoding every packet:
/// only a fixed number of short windows spread across the track are decoded and interpolated to
/// the requested bins. This keeps waveform extraction to a few seconds even for multi-minute
/// tracks. Other containers keep the full streaming decode (fast via Symphonia) with periodic
/// cancellation checks.
pub fn analyze_waveform_with_duration_cancellable(
    path: &Path,
    bins: usize,
    duration_hint_secs: Option<f64>,
    cancel: Option<&AtomicBool>,
) -> Result<WaveformAnalysis, AudioError> {
    if is_cancelled(cancel) {
        return Err(AudioError::decode(path, "waveform analysis cancelled"));
    }
    let bins = bins.clamp(MIN_WAVEFORM_BINS, MAX_WAVEFORM_BINS);
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let opus_container = matches!(extension.as_str(), "webm" | "mkv" | "opus")
        && opus::has_opus_container_magic(path);
    if opus_container
        && let Ok(Some(duration)) = opus::probe_opus_duration_secs(path)
        && duration.is_finite()
        && duration > SAMPLED_OPUS_THRESHOLD_SECS
    {
        return analyze_waveform_sampled_opus(path, bins, duration, cancel);
    }
    let mut source = open_raw_source(path)?;
    let Some(analysis) =
        analyze_waveform_from_source_internal(&mut *source, bins, duration_hint_secs, cancel)
    else {
        return Err(AudioError::decode(path, "waveform analysis cancelled"));
    };
    Ok(analysis)
}

/// Tracks longer than this (in seconds) use bounded sampled Opus waveform extraction.
const SAMPLED_OPUS_THRESHOLD_SECS: f64 = 30.0;
/// Length of each sampled Opus window.
const SAMPLED_OPUS_WINDOW_SECS: f64 = 0.15;
/// Number of sampled windows for long Opus tracks (lower on Android for CPU/battery).
#[cfg(target_os = "android")]
const SAMPLED_OPUS_WINDOWS: usize = 24;
/// Number of sampled windows for long Opus tracks.
#[cfg(not(target_os = "android"))]
const SAMPLED_OPUS_WINDOWS: usize = 48;

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn analyze_waveform_sampled_opus(
    path: &Path,
    bins: usize,
    duration_secs: f64,
    cancel: Option<&AtomicBool>,
) -> Result<WaveformAnalysis, AudioError> {
    if is_cancelled(cancel) {
        return Err(AudioError::decode(path, "waveform analysis cancelled"));
    }
    let window_secs = SAMPLED_OPUS_WINDOW_SECS.min(duration_secs.max(0.05));
    let window_count = SAMPLED_OPUS_WINDOWS.max(MIN_WAVEFORM_BINS.min(16));
    let mut ranges = Vec::with_capacity(window_count);
    for index in 0..window_count {
        let start = if window_count <= 1 || duration_secs <= window_secs {
            0.0
        } else {
            index as f64 * (duration_secs - window_secs) / (window_count - 1) as f64
        };
        ranges.push((start, (start + window_secs).min(duration_secs)));
    }
    let mut energies = vec![0.0_f64; window_count];
    let mut sample_counts = vec![0_u64; window_count];
    let opus_rate = f64::from(OPUS_SAMPLE_RATE_HZ);
    let result = opus::decode_opus_mono_ranges(path, &ranges, |start_secs, mono| {
        if is_cancelled(cancel) {
            return false;
        }
        let end_secs = start_secs + mono.len() as f64 / opus_rate;
        if let Some(index) = ranges
            .iter()
            .position(|(start, end)| start_secs < *end + 0.001 && end_secs > *start)
        {
            let energy: f64 = mono
                .iter()
                .filter(|sample| sample.is_finite())
                .map(|sample| {
                    let value = f64::from(*sample);
                    value * value
                })
                .sum();
            energies[index] += energy;
            sample_counts[index] += mono.len() as u64;
        }
        true
    });
    if is_cancelled(cancel) {
        return Err(AudioError::decode(path, "waveform analysis cancelled"));
    }
    result.map_err(|error| AudioError::decode(path, error))?;
    let mut points: Vec<f32> = energies
        .iter()
        .zip(sample_counts.iter())
        .map(|(energy, count)| {
            if *count > 0 {
                (energy / *count as f64).sqrt() as f32
            } else {
                0.0
            }
        })
        .collect();
    if points
        .iter()
        .all(|value| !value.is_finite() || *value <= 0.0)
    {
        return Ok(WaveformAnalysis {
            peaks: vec![0.0_f32; bins],
            duration_secs,
        });
    }
    normalize_waveform_peaks(&mut points);
    let mut peaks = vec![0.0_f32; bins];
    if points.len() == 1 {
        peaks.fill(points[0]);
    } else {
        let last = points.len() - 1;
        for (index, slot) in peaks.iter_mut().enumerate() {
            let position = index as f64 * last as f64 / (bins.saturating_sub(1).max(1)) as f64;
            let low = position.floor() as usize;
            let high = (low + 1).min(last);
            let fraction = (position - low as f64) as f32;
            *slot = points[low] + (points[high] - points[low]) * fraction;
        }
    }
    Ok(WaveformAnalysis {
        peaks,
        duration_secs,
    })
}

/// Streaming waveform helper over any rodio [`Source`] (useful for tests and future decoders).
///
/// Returns `bins` normalized peak buckets clamped to `16..=512`.
pub fn compute_waveform_from_source<S>(source: &mut S, bins: usize) -> Vec<f32>
where
    S: Source<Item = f32> + ?Sized,
{
    compute_waveform_from_source_with_duration(source, bins, None)
}

/// Streaming waveform helper accepting an optional duration hint.
///
/// The stream is aggregated into fixed ~20 ms RMS blocks first, then folded uniformly into the
/// requested number of bins. This avoids mixing buckets of different durations when the decoder
/// does not know the track length (fragmented MP4/AAC) and keeps memory bounded for long tracks.
///
/// Returns peaks only; use [`analyze_waveform_from_source_with_duration`] when the decoded
/// duration fallback is also needed.
pub fn compute_waveform_from_source_with_duration<S>(
    source: &mut S,
    bins: usize,
    duration_hint_secs: Option<f64>,
) -> Vec<f32>
where
    S: Source<Item = f32> + ?Sized,
{
    analyze_waveform_from_source_with_duration(source, bins, duration_hint_secs).peaks
}

/// Streaming waveform + decoded-duration helper.
#[allow(clippy::while_let_on_iterator)]
pub fn analyze_waveform_from_source_with_duration<S>(
    source: &mut S,
    bins: usize,
    duration_hint_secs: Option<f64>,
) -> WaveformAnalysis
where
    S: Source<Item = f32> + ?Sized,
{
    let bins = bins.clamp(MIN_WAVEFORM_BINS, MAX_WAVEFORM_BINS);
    analyze_waveform_from_source_internal(source, bins, duration_hint_secs, None).unwrap_or_else(
        || WaveformAnalysis {
            peaks: vec![0.0_f32; bins],
            duration_secs: duration_hint_secs
                .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                .unwrap_or(0.0),
        },
    )
}

#[allow(clippy::while_let_on_iterator)]
fn analyze_waveform_from_source_internal<S>(
    source: &mut S,
    bins: usize,
    duration_hint_secs: Option<f64>,
    cancel: Option<&AtomicBool>,
) -> Option<WaveformAnalysis>
where
    S: Source<Item = f32> + ?Sized,
{
    let bins = bins.clamp(MIN_WAVEFORM_BINS, MAX_WAVEFORM_BINS);
    let channels = usize::from(source.channels().get()).max(1);
    let sample_rate = source.sample_rate().get().max(1);
    let block_frames = ((u64::from(sample_rate) * 20) / 1000).max(1) as usize;

    let mut blocks: Vec<f32> = Vec::new();
    let mut block_energy = 0.0_f64;
    let mut block_samples = 0_u64;
    let mut block_frames_done = 0_usize;
    let mut frame_channels = 0_usize;
    let mut total_samples = 0_u64;
    let mut cancel_check_countdown = 4096_u32;

    while let Some(sample) = source.next() {
        cancel_check_countdown = cancel_check_countdown.saturating_sub(1);
        if cancel_check_countdown == 0 {
            cancel_check_countdown = 4096;
            if is_cancelled(cancel) {
                return None;
            }
        }
        total_samples = total_samples.saturating_add(1);
        if sample.is_finite() {
            block_energy += f64::from(sample) * f64::from(sample);
        }
        block_samples = block_samples.saturating_add(1);
        frame_channels += 1;
        if frame_channels >= channels {
            frame_channels = 0;
            block_frames_done += 1;
            if block_frames_done >= block_frames {
                let rms = if block_samples > 0 {
                    (block_energy / block_samples as f64).sqrt() as f32
                } else {
                    0.0
                };
                blocks.push(rms);
                block_energy = 0.0;
                block_samples = 0;
                block_frames_done = 0;
            }
        }
    }
    if is_cancelled(cancel) {
        return None;
    }
    if block_samples > 0 {
        let rms = (block_energy / block_samples as f64).sqrt() as f32;
        blocks.push(rms);
    }
    let decoded_frames = total_samples / channels as u64;
    let measured_duration = decoded_frames as f64 / f64::from(sample_rate);
    let hint_duration = duration_hint_secs
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .unwrap_or(0.0);
    let duration_secs = if measured_duration.is_finite() && measured_duration > 0.0 {
        measured_duration
    } else {
        hint_duration
    };
    if blocks.is_empty() {
        return Some(WaveformAnalysis {
            peaks: vec![0.0_f32; bins],
            duration_secs,
        });
    }

    let block_len = blocks.len();
    let mut peaks = vec![0.0_f32; bins];
    if block_len >= bins {
        for (index, slot) in peaks.iter_mut().enumerate() {
            let start = index * block_len / bins;
            let end = ((index + 1) * block_len / bins).min(block_len);
            let end = end.max(start + 1).min(block_len);
            let sum: f32 = blocks[start..end].iter().copied().sum();
            *slot = sum / (end - start) as f32;
        }
    } else {
        for (index, slot) in peaks.iter_mut().enumerate() {
            let block_index = (index * block_len / bins).min(block_len - 1);
            *slot = blocks[block_index];
        }
    }
    normalize_waveform_peaks(&mut peaks);
    Some(WaveformAnalysis {
        peaks,
        duration_secs,
    })
}

fn normalize_waveform_peaks(peaks: &mut [f32]) {
    let mut sorted: Vec<f32> = peaks
        .iter()
        .copied()
        .filter(|peak| peak.is_finite() && *peak > 0.0)
        .collect();
    if sorted.is_empty() {
        peaks.fill(0.0);
        return;
    }
    sorted.sort_by(|a, b| a.total_cmp(b));
    let percentile_index = ((sorted.len() as f32) * 0.95).floor() as usize;
    let reference = sorted[percentile_index.min(sorted.len() - 1)];
    if !reference.is_finite() || reference <= 0.0 {
        peaks.fill(0.0);
        return;
    }
    for peak in peaks.iter_mut() {
        if !peak.is_finite() || *peak <= 0.0 {
            *peak = 0.0;
            continue;
        }
        let ratio = (*peak / reference).clamp(0.0, 1.0);
        // Square-root compression lifts quiet passages; the visual floor keeps bars readable.
        *peak = ratio.sqrt().clamp(0.08, 1.0);
    }
}

/// Opens a local file as a rodio-compatible PCM f32 source.
///
/// WebM/Matroska/Ogg Opus streams are decoded by the pure-Rust Opus pipeline; everything else
/// (AAC/M4A, MP3, FLAC, WAV, Ogg Vorbis) falls back to rodio's built-in decoder. Non-Opus Ogg
/// files transparently fall back so existing Vorbis playback keeps working.
fn open_raw_source(path: &Path) -> Result<Box<dyn Source<Item = f32> + Send>, AudioError> {
    open_source_spec(&RawSourceSpec::from_path(path))
}

/// Bounded preload decode helper: opens/seeks the incoming source to `incoming_start_secs`,
/// decodes at most `limits.max_frames(...)` frames, applies the static deck gain and returns the
/// preallocated PCM window for adoption by the live transition path.
pub(crate) fn preload_transition_frames(
    path: &Path,
    incoming_start_secs: f64,
    gain: f32,
    limits: crate::preload::PreloadLimits,
    cancel: &AtomicBool,
) -> Result<crate::preload::PreloadBuffer, AudioError> {
    let limits = limits.sanitized();
    let mut source = open_raw_source(path)?;
    let sample_rate = source.sample_rate().get();
    let channel_count = source.channels().get();
    let channels = usize::from(channel_count.max(1));
    let start_secs = if incoming_start_secs.is_finite() && incoming_start_secs > 0.0 {
        incoming_start_secs
    } else {
        0.0
    };
    if start_secs > 0.0 {
        let cue = Duration::try_from_secs_f64(start_secs)
            .map_err(|error| AudioError::decode(path, format!("invalid preload cue: {error}")))?;
        source.try_seek(cue).map_err(|error| {
            AudioError::decode(
                path,
                format!("cannot seek preload source to {start_secs:.3}s: {error}"),
            )
        })?;
    }
    let max_frames = limits.max_frames(sample_rate, channel_count);
    let max_samples = max_frames.saturating_mul(channels);
    let mut samples = Vec::with_capacity(max_samples.min(256 * 1024));
    let gain = sanitize_track_gain(gain);
    for frame in 0..max_frames {
        if frame.is_multiple_of(64) && cancel.load(Ordering::Relaxed) {
            return Err(AudioError::decode(path, "preload cancelled"));
        }
        for _ in 0..channels {
            match source.next() {
                Some(sample) => samples.push(sample * gain),
                None => {
                    return Ok(crate::preload::PreloadBuffer::new(
                        sample_rate,
                        channel_count,
                        start_secs,
                        limits,
                        samples,
                    ));
                }
            }
        }
    }
    Ok(crate::preload::PreloadBuffer::new(
        sample_rate,
        channel_count,
        start_secs,
        limits,
        samples,
    ))
}

fn open_source_spec(
    spec: &RawSourceSpec,
) -> Result<Box<dyn Source<Item = f32> + Send>, AudioError> {
    open_source_spec_cancellable(spec, None)
}

fn open_source_spec_cancellable(
    spec: &RawSourceSpec,
    seek_cancel: Option<Arc<AtomicBool>>,
) -> Result<Box<dyn Source<Item = f32> + Send>, AudioError> {
    let path = spec.path.as_path();
    let extension = spec.extension.clone().unwrap_or_default();
    let opus_extension = matches!(extension.as_str(), "webm" | "mkv" | "opus");

    if let Some(stream) = &spec.stream {
        if opus_extension {
            match OpusSource::open_with_cancel(spec, seek_cancel.clone()) {
                Ok(source) => return Ok(Box::new(source)),
                Err(error) if error.is_not_opus() => {
                    // Non-Opus stream with an Opus-looking extension: fall back to rodio below.
                }
                Err(error) => return Err(AudioError::decode(path, error)),
            }
        }
        let reader = stream.open_reader();
        // Streaming non-Opus sources must stay non-seekable: Symphonia's MP4 reader would
        // otherwise require a known byte length and scan every top-level atom (blocking until
        // download completion) before playback. The non-seekable path reads fragmented MP4
        // segments and MP3 frames incrementally, waiting on the growing-file reader as needed.
        let mut builder = rodio::decoder::DecoderBuilder::new()
            .with_data(reader)
            .with_seekable(false);
        if let Some(hint) = spec.extension.as_deref() {
            builder = builder.with_hint(hint);
        }
        let decoder = builder
            .build()
            .map_err(|error| AudioError::decode(path, error))?;
        return Ok(Box::new(decoder));
    }

    // Preserve `AudioError::Io` for missing/unreadable files before dispatching by container.
    std::fs::metadata(path)?;
    let has_magic = opus::has_opus_container_magic(path);

    if has_magic || opus_extension {
        match OpusSource::open_with_cancel(spec, seek_cancel.clone()) {
            Ok(source) => return Ok(Box::new(source)),
            Err(error) if error.is_not_opus() && !opus_extension => {
                // For example an Ogg Vorbis file: let rodio handle it.
            }
            Err(error) => return Err(AudioError::decode(path, error)),
        }
    }

    // `TryFrom<File>` records the byte length and marks the stream seekable, which enables
    // rodio/Symphonia `try_seek` and reliable duration reporting for non-Opus formats.
    let file = File::open(path)?;
    let decoder = Decoder::try_from(file).map_err(|error| AudioError::decode(path, error))?;
    Ok(Box::new(decoder))
}

/// Frames decoded per chunk by the producer thread (~85 ms at 48 kHz).
const DECODE_CHUNK_FRAMES: usize = 4096;
/// Chunks pre-decoded before playback starts (~1 s at 48 kHz).
const DECODE_PREBUFFER_CHUNKS: usize = 12;
/// Bounded decode-ahead window (~3 s at 48 kHz). The producer keeps filling this cushion while
/// playback runs, protecting against scheduler jitter and disk/network stalls even when the
/// CPU is otherwise lightly loaded.
const DECODE_BUFFER_CHUNKS: usize = 36;
/// Initial chunks waited for before committing a seek (~340 ms at 48 kHz). The producer keeps
/// filling the bounded decode-ahead channel in the background, so seeks return quickly while
/// still starting with a safe cushion.
const DECODE_SEEK_PREBUFFER_CHUNKS: usize = 4;

/// Shared playback counters updated by a [`BufferedSource`] on the output callback thread.
///
/// Frame counting is done inside the source (one relaxed store per frame) so the reported
/// position stays accurate even when playback restarts at a seek offset where
/// `Player::get_pos()` would restart from zero.
#[derive(Clone, Default)]
struct PlaybackTracker {
    frames_played: Arc<AtomicU64>,
    starved_frames: Arc<AtomicU64>,
}

impl PlaybackTracker {
    fn new() -> Self {
        Self::default()
    }

    fn position_secs(&self, base_secs: f64, sample_rate: u32) -> f64 {
        if sample_rate == 0 {
            return base_secs;
        }
        let frames = self.frames_played.load(Ordering::Relaxed);
        base_secs + frames as f64 / f64::from(sample_rate)
    }

    fn starved_frames(&self) -> u64 {
        self.starved_frames.load(Ordering::Relaxed)
    }
}

/// Streaming PCM source whose decoding runs on a dedicated producer thread.
///
/// The producer decodes chunks of [`DECODE_CHUNK_FRAMES`] frames (applying fades or transition
/// automation upstream of the buffer), prebuffers [`DECODE_PREBUFFER_CHUNKS`] chunks before the
/// source is handed to rodio, and then streams through a bounded `sync_channel`. The audio
/// callback only calls `try_recv()` and indexes into the current chunk: it never blocks and
/// never allocates. If the channel is temporarily empty, silence is emitted and the internal
/// starved-frame counter is incremented. Dropping the source disconnects the channel and the
/// producer exits on its next send.
struct BufferedSource {
    rx: mpsc::Receiver<Vec<f32>>,
    recycle_tx: SyncSender<Vec<f32>>,
    current: Vec<f32>,
    pos: usize,
    channels: ChannelCount,
    sample_rate: SampleRate,
    total_duration: Option<Duration>,
    finished: bool,
    sample_in_frame: usize,
    tracker: PlaybackTracker,
}

impl BufferedSource {
    fn spawn(
        source: Box<dyn Source<Item = f32> + Send>,
    ) -> Result<(Self, PlaybackTracker), AudioError> {
        Self::spawn_cancellable_with_prebuffer(source, None, DECODE_PREBUFFER_CHUNKS)
    }

    #[cfg(test)]
    fn spawn_cancellable(
        source: Box<dyn Source<Item = f32> + Send>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<(Self, PlaybackTracker), AudioError> {
        Self::spawn_cancellable_with_prebuffer(source, cancel, DECODE_PREBUFFER_CHUNKS)
    }

    fn spawn_cancellable_with_prebuffer(
        source: Box<dyn Source<Item = f32> + Send>,
        cancel: Option<Arc<AtomicBool>>,
        prebuffer_chunks: usize,
    ) -> Result<(Self, PlaybackTracker), AudioError> {
        let prebuffer_chunks = prebuffer_chunks.clamp(1, DECODE_BUFFER_CHUNKS);
        let channels = source.channels();
        let sample_rate = source.sample_rate();
        let total_duration = source.total_duration();
        let channel_count = usize::from(channels.get()).max(1);
        let chunk_samples = DECODE_CHUNK_FRAMES
            .saturating_mul(channel_count)
            .max(channel_count);
        // The channel can hold a deeper decode-ahead cushion than the amount we wait for at
        // startup/seek; the producer keeps filling it while the track plays.
        let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(DECODE_BUFFER_CHUNKS);
        let (recycle_tx, recycle_rx) = mpsc::sync_channel::<Vec<f32>>(2);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<()>(1);
        let tracker = PlaybackTracker::new();
        thread::Builder::new()
            .name("party-audio-decode".to_owned())
            .spawn(move || {
                run_decode_producer(
                    source,
                    channel_count,
                    chunk_samples,
                    tx,
                    ready_tx,
                    recycle_rx,
                    prebuffer_chunks,
                    cancel,
                );
            })
            .map_err(AudioError::Io)?;
        // Wait until the producer has prebuffered its initial window (or hit EOF) so the
        // output starts with audio ready instead of immediate callback starvation.
        let _ = ready_rx.recv();
        let buffered = Self {
            rx,
            recycle_tx,
            current: Vec::new(),
            pos: 0,
            channels,
            sample_rate,
            total_duration,
            finished: false,
            sample_in_frame: 0,
            tracker: tracker.clone(),
        };
        Ok((buffered, tracker))
    }

    fn record_sample(&mut self, sample: f32, starved: bool) -> f32 {
        let channels = usize::from(self.channels.get()).max(1);
        self.sample_in_frame += 1;
        if self.sample_in_frame >= channels {
            self.sample_in_frame = 0;
            self.tracker.frames_played.fetch_add(1, Ordering::Relaxed);
            if starved {
                self.tracker.starved_frames.fetch_add(1, Ordering::Relaxed);
            }
        }
        sample
    }
}

#[allow(clippy::too_many_arguments)]
fn run_decode_producer(
    mut source: Box<dyn Source<Item = f32> + Send>,
    channels: usize,
    chunk_samples: usize,
    tx: SyncSender<Vec<f32>>,
    ready_tx: SyncSender<()>,
    recycle_rx: mpsc::Receiver<Vec<f32>>,
    prebuffer_chunks: usize,
    cancel: Option<Arc<AtomicBool>>,
) {
    let channels = channels.max(1);
    let chunk_samples = chunk_samples.max(channels);
    let mut chunks_sent = 0_usize;
    let mut ready_sent = false;
    let is_cancelled = || {
        cancel
            .as_deref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    loop {
        if is_cancelled() {
            let _ = ready_tx.try_send(());
            return;
        }
        let mut buffer = recycle_rx.try_recv().unwrap_or_default();
        buffer.clear();
        if buffer.capacity() < chunk_samples {
            buffer.reserve(chunk_samples);
        }
        let mut eof = false;
        let mut samples_in_chunk = 0_usize;
        while buffer.len() < chunk_samples {
            if samples_in_chunk >= 256 {
                samples_in_chunk = 0;
                if is_cancelled() {
                    let _ = ready_tx.try_send(());
                    return;
                }
            }
            samples_in_chunk += 1;
            match source.next() {
                Some(sample) => buffer.push(sample),
                None => {
                    eof = true;
                    break;
                }
            }
        }
        if eof {
            let aligned = buffer.len() - (buffer.len() % channels);
            buffer.truncate(aligned);
        }
        if buffer.is_empty() {
            if !ready_sent {
                let _ = ready_tx.try_send(());
            }
            return;
        }
        if tx.send(buffer).is_err() {
            // Receiver (player/source) was dropped: exit cleanly.
            return;
        }
        chunks_sent = chunks_sent.saturating_add(1);
        if !ready_sent && chunks_sent >= prebuffer_chunks {
            let _ = ready_tx.try_send(());
            ready_sent = true;
        }
        if eof {
            if !ready_sent {
                let _ = ready_tx.try_send(());
            }
            return;
        }
    }
}

impl Iterator for BufferedSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.finished {
            return None;
        }
        loop {
            if let Some(sample) = self.current.get(self.pos).copied() {
                self.pos += 1;
                return Some(self.record_sample(sample, false));
            }
            match self.rx.try_recv() {
                Ok(next) => {
                    if next.is_empty() {
                        continue;
                    }
                    let old = std::mem::replace(&mut self.current, next);
                    if old.capacity() > 0 {
                        let _ = self.recycle_tx.try_send(old);
                    }
                    self.pos = 0;
                }
                Err(TryRecvError::Empty) => {
                    return Some(self.record_sample(0.0, true));
                }
                Err(TryRecvError::Disconnected) => {
                    self.finished = true;
                    return None;
                }
            }
        }
    }
}

impl Source for BufferedSource {
    fn current_span_len(&self) -> Option<usize> {
        if self.finished { Some(0) } else { None }
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }

    fn try_seek(&mut self, _pos: Duration) -> Result<(), SeekError> {
        Err(SeekError::NotSupported {
            underlying_source: std::any::type_name::<Self>(),
        })
    }
}

fn spawn_buffered_faded_source_with_hook(
    raw: Box<dyn Source<Item = f32> + Send>,
    fade_in_secs: f64,
    fade_out_secs: f64,
    duration_hint_secs: Option<f64>,
    start_secs: f64,
    gain: f32,
    hook: AutomationHook,
) -> Result<(BufferedSource, PlaybackTracker), AudioError> {
    spawn_buffered_faded_source_with_hook_cancellable(
        raw,
        fade_in_secs,
        fade_out_secs,
        duration_hint_secs,
        start_secs,
        gain,
        hook,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_buffered_faded_source_with_hook_cancellable(
    raw: Box<dyn Source<Item = f32> + Send>,
    fade_in_secs: f64,
    fade_out_secs: f64,
    duration_hint_secs: Option<f64>,
    start_secs: f64,
    gain: f32,
    hook: AutomationHook,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<(BufferedSource, PlaybackTracker), AudioError> {
    spawn_buffered_faded_source_with_hook_prebuffer(
        raw,
        fade_in_secs,
        fade_out_secs,
        duration_hint_secs,
        start_secs,
        gain,
        hook,
        cancel,
        DECODE_PREBUFFER_CHUNKS,
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_buffered_faded_source_with_hook_prebuffer(
    raw: Box<dyn Source<Item = f32> + Send>,
    fade_in_secs: f64,
    fade_out_secs: f64,
    duration_hint_secs: Option<f64>,
    start_secs: f64,
    gain: f32,
    hook: AutomationHook,
    cancel: Option<Arc<AtomicBool>>,
    prebuffer_chunks: usize,
) -> Result<(BufferedSource, PlaybackTracker), AudioError> {
    let automated = AutomationDeckSource::new(raw, start_secs, None, 0.0, hook, gain);
    let faded = TailFadeSource::with_fades(
        Box::new(automated),
        fade_in_secs,
        fade_out_secs,
        duration_hint_secs,
        start_secs,
    );
    BufferedSource::spawn_cancellable_with_prebuffer(Box::new(faded), cancel, prebuffer_chunks)
}

#[cfg(test)]
fn spawn_buffered_faded_source(
    raw: Box<dyn Source<Item = f32> + Send>,
    fade_in_secs: f64,
    fade_out_secs: f64,
    duration_hint_secs: Option<f64>,
    start_secs: f64,
) -> Result<(BufferedSource, PlaybackTracker), AudioError> {
    spawn_buffered_faded_source_with_hook(
        raw,
        fade_in_secs,
        fade_out_secs,
        duration_hint_secs,
        start_secs,
        1.0,
        new_automation_hook(),
    )
}

/// Opens/seeks/prebuffers an incoming Auto-DJ deck with its fade-in/bass-swap automation already
/// attached and a fresh outgoing-automation hook reserved for its own future transition.
fn prepare_incoming_transition_source(
    path: &Path,
    automation: &TransitionAutomation,
    incoming_gain: f32,
    hook: AutomationHook,
) -> Result<(BufferedSource, PlaybackTracker, u32, Option<f64>), AudioError> {
    let mut raw = open_raw_source(path)?;
    let duration_secs = effective_duration_secs(raw.total_duration(), None);
    let sample_rate = raw.sample_rate().get();
    let channel_count = raw.channels();
    let incoming_start = automation.incoming_start_secs();
    if incoming_start > 0.0 {
        let cue = Duration::try_from_secs_f64(incoming_start)
            .map_err(|error| AudioError::decode(path, format!("invalid incoming cue: {error}")))?;
        raw.try_seek(cue).map_err(|error| {
            AudioError::decode(
                path,
                format!("cannot seek incoming deck to {incoming_start:.3}s: {error}"),
            )
        })?;
    }
    let incoming_end_timeline_secs = automation.incoming_play_at_secs()
        + automation.fade_in_secs().max(automation.overlap_secs())
        + 0.05;
    let processor =
        DeckProcessor::new(automation, Deck::Incoming, sample_rate, channel_count.get());
    let automated = AutomationDeckSource::new(
        raw,
        incoming_start,
        Some(processor),
        incoming_end_timeline_secs,
        hook,
        incoming_gain,
    );
    let faded = TailFadeSource::with_fades(Box::new(automated), 0.0, 2.0, None, incoming_start);
    let (buffered, tracker) = BufferedSource::spawn(Box::new(faded))?;
    Ok((buffered, tracker, sample_rate, duration_secs))
}

/// Builds the cpal stream error callback: XRUN errors are counted atomically and logged only
/// on the first and every 100th occurrence so a glitching device cannot flood stderr.
fn make_error_callback(
    xruns: Arc<AtomicU64>,
) -> impl FnMut(rodio::cpal::Error) + Send + Clone + 'static {
    move |error: rodio::cpal::Error| {
        if error.kind() == rodio::cpal::ErrorKind::Xrun {
            let count = xruns.fetch_add(1, Ordering::Relaxed).saturating_add(1);
            if count == 1 || count % 100 == 0 {
                eprintln!("audio stream XRUN (underrun/overrun) #{count}: {error}");
            }
        } else {
            eprintln!("audio stream error: {error}");
        }
    }
}

fn open_configured_sink(xruns: &Arc<AtomicU64>) -> Result<MixerDeviceSink, String> {
    let device = rodio::cpal::default_host()
        .default_output_device()
        .ok_or_else(|| "no default output device".to_owned())?;
    let supported = device
        .default_output_config()
        .map_err(|error| format!("default output config: {error}"))?;
    let sample_rate = supported.sample_rate();
    // Target ~100 ms of buffering, bounded to 1024 frames at low rates and 9600 at high rates.
    let buffer_frames = ((u64::from(sample_rate) * 100) / 1000).clamp(1024, 9600) as u32;
    let builder = DeviceSinkBuilder::from_device(device)
        .map_err(|error| format!("default sink config: {error}"))?
        .with_buffer_size(rodio::cpal::BufferSize::Fixed(buffer_frames))
        .with_error_callback(make_error_callback(Arc::clone(xruns)));
    let mut sink = builder
        .open_stream()
        .map_err(|error| format!("configured sink ({buffer_frames} frames): {error}"))?;
    sink.log_on_drop(false);
    Ok(sink)
}

fn open_output_sink(xruns: Arc<AtomicU64>) -> Result<MixerDeviceSink, AudioError> {
    let primary_error = match open_configured_sink(&xruns) {
        Ok(sink) => return Ok(sink),
        Err(error) => error,
    };
    // Fall back to rodio's default device configuration (50 ms fixed buffer, then alternative
    // supported configs) while keeping the custom error callback so XRUNs stay counted.
    if let Ok(builder) = DeviceSinkBuilder::from_default_device()
        .map(|builder| builder.with_error_callback(make_error_callback(Arc::clone(&xruns))))
        && let Ok(mut sink) = builder.open_sink_or_fallback()
    {
        sink.log_on_drop(false);
        return Ok(sink);
    }
    // Last resort: rodio's own multi-device fallback path.
    match DeviceSinkBuilder::open_default_sink() {
        Ok(mut sink) => {
            sink.log_on_drop(false);
            Ok(sink)
        }
        Err(error) => Err(AudioError::OutputUnavailable(format!(
            "{primary_error}; fallback: {error}"
        ))),
    }
}

/// Applies [`DeckProcessor`] automation to a decoded source, one frame at a time.
struct TransitionDeckSource {
    inner: Box<dyn Source<Item = f32> + Send>,
    processor: DeckProcessor,
    channels: usize,
    channel_count: ChannelCount,
    sample_rate: SampleRate,
    gain: f32,
    frame: Vec<f32>,
    sample_in_frame: usize,
    finished: bool,
}

impl TransitionDeckSource {
    fn new(
        inner: Box<dyn Source<Item = f32> + Send>,
        deck: Deck,
        automation: &TransitionAutomation,
        gain: f32,
    ) -> Self {
        let channel_count = inner.channels();
        let sample_rate = inner.sample_rate();
        let channels = usize::from(channel_count.get());
        let processor =
            DeckProcessor::new(automation, deck, sample_rate.get(), channel_count.get());
        Self {
            inner,
            processor,
            channels,
            channel_count,
            sample_rate,
            gain: sanitize_track_gain(gain),
            frame: vec![0.0; channels],
            sample_in_frame: channels,
            finished: false,
        }
    }

    fn fill_frame(&mut self) -> bool {
        if self.finished {
            return false;
        }
        if self.processor.is_finished() {
            self.finished = true;
            return false;
        }
        for slot in &mut self.frame {
            match self.inner.next() {
                Some(sample) => *slot = sample * self.gain,
                None => {
                    self.finished = true;
                    return false;
                }
            }
        }
        if !self.processor.process_frame(&mut self.frame) {
            self.finished = true;
            return false;
        }
        self.sample_in_frame = 0;
        true
    }
}

impl Iterator for TransitionDeckSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.sample_in_frame >= self.channels && !self.fill_frame() {
            return None;
        }
        let sample = self.frame.get(self.sample_in_frame).copied()?;
        self.sample_in_frame += 1;
        Some(sample)
    }
}

impl Source for TransitionDeckSource {
    fn current_span_len(&self) -> Option<usize> {
        if self.finished || self.processor.is_finished() {
            Some(0)
        } else {
            self.inner.current_span_len()
        }
    }

    fn channels(&self) -> ChannelCount {
        self.channel_count
    }

    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, _pos: Duration) -> Result<(), SeekError> {
        Err(SeekError::NotSupported {
            underlying_source: std::any::type_name::<Self>(),
        })
    }
}

/// Shared automation hook allowing outgoing transition automation to be attached to (or removed
/// from) an already playing track source without restarting it.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
enum AutomationHookValue {
    None,
    Active(TransitionAutomation),
    Disabled,
}

type AutomationHook = Arc<Mutex<AutomationHookValue>>;

fn new_automation_hook() -> AutomationHook {
    Arc::new(Mutex::new(AutomationHookValue::None))
}

/// Decoded track source that can start with an incoming-transition fade/effect schedule and later
/// receive outgoing-transition automation at its current absolute track position. Every frame is
/// processed on the producer thread, never on the audio callback.
struct AutomationDeckSource {
    inner: Box<dyn Source<Item = f32> + Send>,
    channels: usize,
    channel_count: ChannelCount,
    sample_rate: SampleRate,
    /// Absolute file position corresponding to source frame 0 (seek/cue start).
    base_secs: f64,
    /// Static per-track linear gain applied to decoded PCM before fades/automation.
    gain: f32,
    frames_emitted: u64,
    frame: Vec<f32>,
    sample_in_frame: usize,
    finished: bool,
    incoming_processor: Option<DeckProcessor>,
    incoming_end_timeline_secs: f64,
    outgoing_hook: AutomationHook,
    outgoing_processor: Option<DeckProcessor>,
    hook_check_countdown: u32,
}

impl AutomationDeckSource {
    fn new(
        inner: Box<dyn Source<Item = f32> + Send>,
        base_secs: f64,
        incoming_processor: Option<DeckProcessor>,
        incoming_end_timeline_secs: f64,
        outgoing_hook: AutomationHook,
        gain: f32,
    ) -> Self {
        let channel_count = inner.channels();
        let channels = usize::from(channel_count.get()).max(1);
        let sample_rate = inner.sample_rate();
        Self {
            inner,
            channels,
            channel_count,
            sample_rate,
            base_secs: if base_secs.is_finite() && base_secs > 0.0 {
                base_secs
            } else {
                0.0
            },
            gain: sanitize_track_gain(gain),
            frames_emitted: 0,
            frame: vec![0.0; channels],
            sample_in_frame: channels,
            finished: false,
            incoming_processor,
            incoming_end_timeline_secs,
            outgoing_hook,
            outgoing_processor: None,
            hook_check_countdown: 1,
        }
    }

    fn absolute_position_secs(&self) -> f64 {
        let rate = f64::from(self.sample_rate.get()).max(1.0);
        self.base_secs + self.frames_emitted as f64 / rate
    }

    fn refresh_outgoing_hook(&mut self) {
        self.hook_check_countdown = self.hook_check_countdown.saturating_sub(1);
        if self.hook_check_countdown > 0 {
            return;
        }
        self.hook_check_countdown = 8;
        let state = self.outgoing_hook.lock().ok().map(|guard| guard.clone());
        match state {
            Some(AutomationHookValue::Active(automation)) if self.outgoing_processor.is_none() => {
                let origin = self.absolute_position_secs();
                self.outgoing_processor = Some(DeckProcessor::new_at_timeline(
                    &automation,
                    Deck::Outgoing,
                    self.sample_rate.get(),
                    self.channel_count.get(),
                    origin,
                ));
            }
            Some(AutomationHookValue::Disabled) => {
                self.outgoing_processor = None;
            }
            _ => {}
        }
    }

    fn fill_frame(&mut self) -> bool {
        if self.finished {
            return false;
        }
        if self
            .incoming_processor
            .as_ref()
            .is_some_and(|processor| processor.timeline_secs() >= self.incoming_end_timeline_secs)
        {
            self.incoming_processor = None;
        }
        let mut frame = std::mem::take(&mut self.frame);
        for slot in &mut frame {
            match self.inner.next() {
                Some(sample) => *slot = sample * self.gain,
                None => {
                    self.finished = true;
                    self.frame = frame;
                    return false;
                }
            }
        }
        if let Some(processor) = self.incoming_processor.as_mut()
            && !processor.process_frame(&mut frame)
        {
            self.incoming_processor = None;
        }
        self.refresh_outgoing_hook();
        if let Some(processor) = self.outgoing_processor.as_mut()
            && !processor.process_frame(&mut frame)
        {
            self.finished = true;
            self.frame = frame;
            return false;
        }
        self.frames_emitted = self.frames_emitted.saturating_add(1);
        self.frame = frame;
        self.sample_in_frame = 0;
        true
    }
}

impl Iterator for AutomationDeckSource {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.sample_in_frame >= self.channels && !self.fill_frame() {
            return None;
        }
        let sample = self.frame.get(self.sample_in_frame).copied()?;
        self.sample_in_frame += 1;
        Some(sample)
    }
}

impl Source for AutomationDeckSource {
    fn current_span_len(&self) -> Option<usize> {
        if self.finished {
            Some(0)
        } else {
            self.inner.current_span_len()
        }
    }

    fn channels(&self) -> ChannelCount {
        self.channel_count
    }

    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, _pos: Duration) -> Result<(), SeekError> {
        Err(SeekError::NotSupported {
            underlying_source: std::any::type_name::<Self>(),
        })
    }
}

struct SingleActive {
    player: Arc<Player>,
    /// Mixer handle of the shared persistent sink, reused when seeking.
    mixer: Mixer,
    spec: RawSourceSpec,
    tracker: PlaybackTracker,
    sample_rate: u32,
    base_secs: f64,
    duration_secs: Option<f64>,
    /// Actual duration measured from decoded frames (waveform/analysis), overriding conflicting
    /// container or metadata durations for status and seek clamping.
    measured_duration_secs: Option<f64>,
    fade_in_secs: f64,
    fade_out_secs: f64,
    duration_hint_secs: Option<f64>,
    /// Static per-track linear gain applied at the decoded-source level.
    gain: f32,
    generation: u64,
    outgoing_hook: AutomationHook,
}

#[derive(Clone)]
struct TransitionFlags {
    incoming_started: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

impl TransitionFlags {
    fn new() -> Self {
        Self {
            incoming_started: Arc::new(AtomicBool::new(false)),
            finished: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }
}

struct TransitionActive {
    outgoing_player: Arc<Player>,
    incoming_player: Arc<Player>,
    /// Mixer handle used to create the incoming player and later promote it to single playback.
    mixer: Mixer,
    outgoing_path: PathBuf,
    incoming_path: PathBuf,
    outgoing_duration_secs: Option<f64>,
    incoming_duration_secs: Option<f64>,
    outgoing_tracker: PlaybackTracker,
    incoming_tracker: PlaybackTracker,
    outgoing_base_secs: f64,
    incoming_base_secs: f64,
    outgoing_sample_rate: u32,
    incoming_sample_rate: u32,
    /// Static linear gain applied to the outgoing deck source.
    outgoing_gain: f32,
    /// Static linear gain applied to the incoming deck source.
    incoming_gain: f32,
    outgoing_hook: Option<AutomationHook>,
    incoming_hook: Option<AutomationHook>,
    automation: TransitionAutomation,
    flags: TransitionFlags,
    cancel_tx: Sender<()>,
    _scheduler: thread::JoinHandle<()>,
}

impl TransitionActive {
    fn cancel(&self) {
        self.flags.cancelled.store(true, Ordering::SeqCst);
        let _ = self.cancel_tx.send(());
    }
}

fn disable_transition_hooks(active: &TransitionActive) {
    for hook in [active.outgoing_hook.as_ref(), active.incoming_hook.as_ref()]
        .into_iter()
        .flatten()
    {
        if let Ok(mut value) = hook.lock() {
            *value = AutomationHookValue::Disabled;
        }
    }
}

/// Cancels a pending transition and restores single-track playback of its outgoing deck.
///
/// The caller must have verified that the incoming deck has not started and that the outgoing
/// player still has audio queued.
fn cancel_transition_to_single(active: TransitionActive, generation: u64) -> SingleActive {
    active.cancel();
    active.incoming_player.stop();
    if let Some(hook) = &active.outgoing_hook
        && let Ok(mut value) = hook.lock()
    {
        *value = AutomationHookValue::Disabled;
    }
    let TransitionActive {
        outgoing_player,
        mixer,
        outgoing_path,
        outgoing_duration_secs,
        outgoing_tracker,
        outgoing_base_secs,
        outgoing_sample_rate,
        outgoing_gain,
        outgoing_hook,
        ..
    } = active;
    SingleActive {
        player: outgoing_player,
        mixer,
        spec: RawSourceSpec::from_path(&outgoing_path),
        tracker: outgoing_tracker,
        sample_rate: outgoing_sample_rate,
        base_secs: outgoing_base_secs,
        duration_secs: outgoing_duration_secs,
        measured_duration_secs: None,
        fade_in_secs: 0.0,
        fade_out_secs: 2.0,
        duration_hint_secs: None,
        gain: outgoing_gain,
        generation,
        outgoing_hook: outgoing_hook.unwrap_or_else(new_automation_hook),
    }
}

#[allow(clippy::large_enum_variant)]
enum Active {
    Single(SingleActive),
    Transition(TransitionActive),
}

impl Active {
    fn stop_immediate(&self) {
        match self {
            Self::Single(active) => active.player.stop(),
            Self::Transition(active) => {
                active.cancel();
                active.outgoing_player.stop();
                active.incoming_player.stop();
            }
        }
    }
}

/// Single-deck/multi-deck audio player with fades, Opus/WebM decoding, Auto-DJ transitions,
/// real seeking and pause/resume.
///
/// All playback shares one lazily-opened persistent output sink/mixer owned by this handle (and
/// any clones of it), so starting or stopping tracks never reopens the hardware stream. Decoding
/// and per-sample gain/automation DSP run on producer threads feeding bounded PCM channels;
/// the cpal callback only mixes already-decoded chunks.
#[derive(Clone)]
pub struct AudioPlayer {
    active: Arc<Mutex<Option<Active>>>,
    volume: Arc<Mutex<f32>>,
    sink: Arc<Mutex<Option<MixerDeviceSink>>>,
    xruns: Arc<AtomicU64>,
    /// Monotonic mutation token used to discard stale seeks that finished preparing after a
    /// newer play/stop/seek operation.
    generation: Arc<AtomicU64>,
    /// Cancellation flag of the latest in-flight seek (new seeks/timeouts flip it so expensive
    /// preparation stops and can never commit late).
    seek_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    #[cfg(test)]
    seek_prepare_delay_ms: Arc<AtomicU64>,
    #[cfg(test)]
    seek_prepare_started: Arc<AtomicBool>,
}

struct SeekCancelRegistration {
    slot: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for SeekCancelRegistration {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.lock()
            && guard
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &self.cancel))
        {
            *guard = None;
        }
    }
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioPlayer {
    /// Creates a player with no active output device; the device is opened lazily on playback.
    #[must_use]
    pub fn new() -> Self {
        Self {
            active: Arc::new(Mutex::new(None)),
            volume: Arc::new(Mutex::new(1.0)),
            sink: Arc::new(Mutex::new(None)),
            xruns: Arc::new(AtomicU64::new(0)),
            generation: Arc::new(AtomicU64::new(0)),
            seek_cancel: Arc::new(Mutex::new(None)),
            #[cfg(test)]
            seek_prepare_delay_ms: Arc::new(AtomicU64::new(0)),
            #[cfg(test)]
            seek_prepare_started: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns the shared persistent mixer, opening the output sink on first use.
    fn shared_mixer(&self) -> Result<Mixer, AudioError> {
        let mut guard = self.sink.lock().map_err(|_| AudioError::StatePoisoned)?;
        if guard.is_none() {
            let sink = open_output_sink(Arc::clone(&self.xruns))?;
            *guard = Some(sink);
        }
        guard
            .as_ref()
            .map(|sink| sink.mixer().clone())
            .ok_or_else(|| AudioError::OutputUnavailable("output sink unavailable".to_owned()))
    }

    /// Number of cpal XRUN (buffer underrun/overrun) errors reported by the shared output
    /// stream's error callback since the sink was opened.
    #[must_use]
    pub fn xrun_count(&self) -> u64 {
        self.xruns.load(Ordering::Relaxed)
    }

    /// Number of frames of silence emitted because a decode producer had not delivered PCM in
    /// time for the active track or transition (internal starvation counter).
    #[must_use]
    pub fn starved_frame_count(&self) -> u64 {
        let Ok(guard) = self.active.lock() else {
            return 0;
        };
        match guard.as_ref() {
            Some(Active::Single(active)) => active.tracker.starved_frames(),
            Some(Active::Transition(active)) => active
                .outgoing_tracker
                .starved_frames()
                .saturating_add(active.incoming_tracker.starved_frames()),
            None => 0,
        }
    }

    /// Plays `path` from the start with a fade-in (seconds; 0 disables the fade).
    ///
    /// WebM/Ogg Opus files are decoded in pure Rust; AAC/M4A, MP3, FLAC, WAV and Ogg Vorbis use
    /// rodio's decoder. Any currently active track or transition is stopped immediately. The
    /// device is opened lazily, so decode errors and missing audio hardware are reported when
    /// playback is requested, not at application startup.
    pub fn play_file(&self, path: &Path, fade_in_secs: f64) -> Result<(), AudioError> {
        self.play_file_with_fades(path, fade_in_secs, 0.0)
    }

    /// Plays `path` with a fade-in and a tail fade-out lasting the last `fade_out_secs` when the
    /// track duration is known (0 disables either fade).
    pub fn play_file_with_fades(
        &self,
        path: &Path,
        fade_in_secs: f64,
        fade_out_secs: f64,
    ) -> Result<(), AudioError> {
        self.play_file_with_fades_and_duration(path, fade_in_secs, fade_out_secs, None)
    }

    /// Like [`Self::play_file_with_fades`], with an optional duration hint used when the decoder
    /// cannot report total duration (for example SoundCloud fragmented MP4/AAC streams).
    pub fn play_file_with_fades_and_duration(
        &self,
        path: &Path,
        fade_in_secs: f64,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
    ) -> Result<(), AudioError> {
        self.play_file_with_fades_and_duration_gain(
            path,
            fade_in_secs,
            fade_out_secs,
            duration_hint_secs,
            1.0,
        )
    }

    /// Like [`Self::play_file_with_fades_and_duration`], with a static linear track `gain`
    /// clamped to `0.1..=4.0` and applied to decoded PCM before fades and automation.
    pub fn play_file_with_fades_and_duration_gain(
        &self,
        path: &Path,
        fade_in_secs: f64,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
        gain: f32,
    ) -> Result<(), AudioError> {
        self.play_spec_with_fades_and_duration(
            RawSourceSpec::from_path(path),
            fade_in_secs,
            fade_out_secs,
            duration_hint_secs,
            sanitize_track_gain(gain),
        )
    }

    /// Plays a reader-backed streaming source (for example a growing download file) with the
    /// same fades, duration handling and shared output sink as [`Self::play_file_with_fades`].
    ///
    /// The reader is reopened through [`StreamingInput`] when seeking. Because opening the
    /// source may block until enough bytes are available, call this from a blocking worker
    /// thread rather than the UI thread.
    pub fn play_stream_with_fades_and_duration(
        &self,
        stream: StreamingInput,
        fade_in_secs: f64,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
    ) -> Result<(), AudioError> {
        self.play_stream_with_fades_and_duration_gain(
            stream,
            fade_in_secs,
            fade_out_secs,
            duration_hint_secs,
            1.0,
        )
    }

    /// Like [`Self::play_stream_with_fades_and_duration`], with a static linear track `gain`
    /// clamped to `0.1..=4.0` and applied to decoded PCM before fades and automation.
    pub fn play_stream_with_fades_and_duration_gain(
        &self,
        stream: StreamingInput,
        fade_in_secs: f64,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
        gain: f32,
    ) -> Result<(), AudioError> {
        let spec = RawSourceSpec::from_stream(&stream);
        self.play_spec_with_fades_and_duration(
            spec,
            fade_in_secs,
            fade_out_secs,
            duration_hint_secs,
            sanitize_track_gain(gain),
        )
    }

    /// Like [`Self::play_file_with_fades_and_duration`], starting at `start_secs` (used by
    /// Auto-DJ to skip a long intro without altering the displayed total duration).
    pub fn play_file_with_fades_duration_from(
        &self,
        path: &Path,
        start_secs: f64,
        fade_in_secs: f64,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
    ) -> Result<(), AudioError> {
        self.play_file_with_fades_duration_from_gain(
            path,
            start_secs,
            fade_in_secs,
            fade_out_secs,
            duration_hint_secs,
            1.0,
        )
    }

    /// Like [`Self::play_file_with_fades_duration_from`], with a static linear track `gain`
    /// clamped to `0.1..=4.0` and applied to decoded PCM before fades and automation.
    pub fn play_file_with_fades_duration_from_gain(
        &self,
        path: &Path,
        start_secs: f64,
        fade_in_secs: f64,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
        gain: f32,
    ) -> Result<(), AudioError> {
        self.play_spec_with_fades_and_duration_from(
            RawSourceSpec::from_path(path),
            start_secs.max(0.0),
            fade_in_secs,
            fade_out_secs,
            duration_hint_secs,
            sanitize_track_gain(gain),
        )
    }

    fn play_spec_with_fades_and_duration(
        &self,
        spec: RawSourceSpec,
        fade_in_secs: f64,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
        gain: f32,
    ) -> Result<(), AudioError> {
        self.play_spec_with_fades_and_duration_from(
            spec,
            0.0,
            fade_in_secs,
            fade_out_secs,
            duration_hint_secs,
            gain,
        )
    }

    fn play_spec_with_fades_and_duration_from(
        &self,
        spec: RawSourceSpec,
        start_secs: f64,
        fade_in_secs: f64,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
        gain: f32,
    ) -> Result<(), AudioError> {
        let gain = sanitize_track_gain(gain);
        let volume = *self.volume.lock().map_err(|_| AudioError::StatePoisoned)?;
        let mut guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;

        // Open/decode before touching the shared sink or current playback so corrupt files and
        // missing files fail with the existing error taxonomy without opening an output stream.
        let mut raw = open_source_spec(&spec)?;
        let duration_secs = effective_duration_secs(raw.total_duration(), duration_hint_secs);
        let start_secs = start_secs
            .max(0.0)
            .min((duration_secs.unwrap_or(start_secs) - 0.25).max(0.0));
        if start_secs > 0.0 {
            let cue = Duration::try_from_secs_f64(start_secs).map_err(|error| {
                AudioError::decode(spec.path.as_path(), format!("invalid start cue: {error}"))
            })?;
            raw.try_seek(cue).map_err(|error| {
                AudioError::decode(
                    spec.path.as_path(),
                    format!("cannot seek to start cue {start_secs:.3}s: {error}"),
                )
            })?;
        }
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(previous) = guard.take() {
            previous.stop_immediate();
        }
        let mixer = self.shared_mixer()?;
        let hook = new_automation_hook();
        let (buffered, tracker) = spawn_buffered_faded_source_with_hook(
            raw,
            fade_in_secs,
            fade_out_secs,
            duration_hint_secs,
            start_secs,
            gain,
            Arc::clone(&hook),
        )?;
        let sample_rate = buffered.sample_rate().get();
        let player = Arc::new(Player::connect_new(&mixer));
        player.set_volume(volume);
        player.append(buffered);

        *guard = Some(Active::Single(SingleActive {
            player,
            mixer,
            spec,
            tracker,
            sample_rate,
            base_secs: start_secs,
            duration_secs,
            measured_duration_secs: None,
            fade_in_secs,
            fade_out_secs,
            duration_hint_secs,
            gain,
            generation,
            outgoing_hook: hook,
        }));
        Ok(())
    }

    /// Updates the active single-track source from a temporary streaming path to its final
    /// completed file path, so status and future seeks use the stable cache file.
    pub fn relink_stream_path(&self, old_path: &Path, new_path: &Path) {
        if let Ok(mut guard) = self.active.lock()
            && let Some(Active::Single(active)) = guard.as_mut()
            && active.spec.path == old_path
        {
            active.spec = RawSourceSpec::from_path(new_path);
        }
    }

    /// Fills in a missing active duration once waveform analysis measured the decoded length
    /// (for containers that expose no duration, such as long live WebM sessions or fragmented
    /// MP4 streams).
    pub fn set_duration_hint_if_missing(&self, path: &Path, duration_secs: f64) {
        if !duration_secs.is_finite() || duration_secs <= 0.0 {
            return;
        }
        if let Ok(mut guard) = self.active.lock()
            && let Some(Active::Single(active)) = guard.as_mut()
            && active.spec.path == path
            && active
                .duration_secs
                .is_none_or(|current| !current.is_finite() || current <= 0.0)
        {
            active.duration_secs = Some(duration_secs);
            // Keep the hint in sync so a later seek (which reopens the source without container
            // duration) preserves the measured duration for clamping, tail fade and status.
            active.duration_hint_secs = Some(duration_secs);
            active.measured_duration_secs = Some(duration_secs);
        }
    }

    /// Replaces the active track duration with the actual decoded duration measured by waveform
    /// or analysis, overriding stale container headers (for example a truncated MP3 whose
    /// Xing/Info header still claims the full track length).
    pub fn set_measured_duration(&self, path: &Path, duration_secs: f64) {
        if !duration_secs.is_finite() || duration_secs <= 0.0 {
            return;
        }
        if let Ok(mut guard) = self.active.lock()
            && let Some(Active::Single(active)) = guard.as_mut()
            && active.spec.path == path
        {
            active.duration_secs = Some(duration_secs);
            active.duration_hint_secs = Some(duration_secs);
            active.measured_duration_secs = Some(duration_secs);
        }
    }

    /// Starts an Auto-DJ transition between two local files using the Director's decision.
    ///
    /// The outgoing deck starts at the beginning of `outgoing_path` with a
    /// [`DEFAULT_OUTGOING_FADE_IN_SECS`] fade-in; the incoming deck is queued paused, seeked to
    /// `decision.incoming_start_secs`, and started when the outgoing deck's rendered position
    /// reaches `incoming_play_at_secs`. Gain envelopes, equal-power crossfade, bass swap,
    /// low-pass/high-pass filters and echo run per frame on each deck's sample clock. The
    /// outgoing deck stops at
    /// `outgoing_end_secs`; the incoming deck continues to the end of its file. Any currently
    /// active track or transition is stopped immediately first.
    ///
    /// Returns an error without starting if either file cannot be decoded, if the incoming cue
    /// cannot be seeked, or if no output device can be opened.
    pub fn play_transition(
        &self,
        outgoing_path: &Path,
        incoming_path: &Path,
        decision: &party_core::TransitionDecision,
    ) -> Result<(), AudioError> {
        self.play_transition_with_gains(outgoing_path, incoming_path, decision, 1.0, 1.0)
    }

    /// Like [`Self::play_transition`], with static linear gains for each deck clamped to
    /// `0.1..=4.0` and applied to decoded PCM before fades and automation.
    pub fn play_transition_with_gains(
        &self,
        outgoing_path: &Path,
        incoming_path: &Path,
        decision: &party_core::TransitionDecision,
        outgoing_gain: f32,
        incoming_gain: f32,
    ) -> Result<(), AudioError> {
        let outgoing_gain = sanitize_track_gain(outgoing_gain);
        let incoming_gain = sanitize_track_gain(incoming_gain);
        let volume = *self.volume.lock().map_err(|_| AudioError::StatePoisoned)?;
        let mut guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;

        let automation = TransitionAutomation::new(decision)
            .with_outgoing_fade_in(DEFAULT_OUTGOING_FADE_IN_SECS);

        // Validate/decode both decks and apply the incoming cue before touching the sink or the
        // current playback.
        let outgoing_raw = open_raw_source(outgoing_path)?;
        let outgoing_duration_secs = effective_duration_secs(outgoing_raw.total_duration(), None);
        let mut incoming_raw = open_raw_source(incoming_path)?;
        let incoming_duration_secs = effective_duration_secs(incoming_raw.total_duration(), None);
        let incoming_start = automation.incoming_start_secs();
        if incoming_start > 0.0 {
            let cue = Duration::try_from_secs_f64(incoming_start).map_err(|error| {
                AudioError::decode(incoming_path, format!("invalid incoming cue: {error}"))
            })?;
            incoming_raw.try_seek(cue).map_err(|error| {
                AudioError::decode(
                    incoming_path,
                    format!("cannot seek incoming deck to {incoming_start:.3}s: {error}"),
                )
            })?;
        }

        // Wrap both decks with automation (static gain, gain envelopes, crossfade, bass swap,
        // filter sweep, high-pass sweep and echo) and move decoding/DSP onto producer threads
        // feeding bounded PCM channels.
        let outgoing_source =
            TransitionDeckSource::new(outgoing_raw, Deck::Outgoing, &automation, outgoing_gain);
        let incoming_source =
            TransitionDeckSource::new(incoming_raw, Deck::Incoming, &automation, incoming_gain);
        let outgoing_sample_rate = outgoing_source.sample_rate().get();
        let incoming_sample_rate = incoming_source.sample_rate().get();
        let (outgoing_buffered, outgoing_tracker) =
            BufferedSource::spawn(Box::new(outgoing_source))?;
        let (incoming_buffered, incoming_tracker) =
            BufferedSource::spawn(Box::new(incoming_source))?;

        let _transition_generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(previous) = guard.take() {
            previous.stop_immediate();
        }
        let mixer = self.shared_mixer()?;
        let outgoing_player = Arc::new(Player::connect_new(&mixer));
        let incoming_player = Arc::new(Player::connect_new(&mixer));
        outgoing_player.set_volume(volume);
        incoming_player.set_volume(volume);

        // Queue the incoming source paused so it is decoded/ready before its scheduled start.
        incoming_player.pause();
        incoming_player.append(incoming_buffered);
        // Appending the outgoing source starts the transition on the output callback thread.
        outgoing_player.append(outgoing_buffered);

        let flags = TransitionFlags::new();
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let scheduler_outgoing = Arc::clone(&outgoing_player);
        let scheduler_incoming = Arc::clone(&incoming_player);
        let scheduler_flags = flags.clone();
        let scheduler_outgoing_tracker = outgoing_tracker.clone();
        let incoming_play_at = automation.incoming_play_at_secs();
        let scheduler = thread::spawn(move || {
            run_transition_scheduler(
                &scheduler_outgoing,
                &scheduler_incoming,
                &scheduler_outgoing_tracker,
                0.0,
                outgoing_sample_rate,
                incoming_play_at,
                &scheduler_flags,
                &cancel_rx,
            );
        });

        *guard = Some(Active::Transition(TransitionActive {
            outgoing_player,
            incoming_player,
            mixer,
            outgoing_path: outgoing_path.to_path_buf(),
            incoming_path: incoming_path.to_path_buf(),
            outgoing_duration_secs,
            incoming_duration_secs,
            outgoing_tracker,
            incoming_tracker,
            outgoing_base_secs: 0.0,
            incoming_base_secs: automation.incoming_start_secs(),
            outgoing_sample_rate,
            incoming_sample_rate,
            outgoing_gain,
            incoming_gain,
            outgoing_hook: None,
            incoming_hook: None,
            automation,
            flags,
            cancel_tx,
            _scheduler: scheduler,
        }));
        Ok(())
    }

    /// Attaches an Auto-DJ transition (incoming deck + outgoing automation) to the currently
    /// playing single track without restarting it.
    ///
    /// The decision timeline is relative to the outgoing file start; outgoing automation is
    /// installed on the live source at its current absolute position, and the incoming deck is
    /// seeked to `incoming_start_secs` and started at `incoming_play_at_secs`. The outgoing deck
    /// stops itself at `outgoing_end_secs`; the incoming deck continues and can be promoted to a
    /// normal single track with [`Self::promote_incoming_to_single`] to chain further transitions.
    pub fn start_tail_transition(
        &self,
        incoming_path: &Path,
        decision: &party_core::TransitionDecision,
    ) -> Result<(), AudioError> {
        self.start_tail_transition_with_gain(incoming_path, decision, 1.0)
    }

    /// Like [`Self::start_tail_transition`], with a static linear gain for the incoming deck
    /// clamped to `0.1..=4.0` and applied to decoded PCM before fades and automation. The
    /// outgoing deck keeps the static gain stored on the active single-track playback.
    pub fn start_tail_transition_with_gain(
        &self,
        incoming_path: &Path,
        decision: &party_core::TransitionDecision,
        incoming_gain: f32,
    ) -> Result<(), AudioError> {
        let incoming_gain = sanitize_track_gain(incoming_gain);
        let automation = TransitionAutomation::new(decision);
        let volume = *self.volume.lock().map_err(|_| AudioError::StatePoisoned)?;
        let expected_generation = {
            let guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;
            match guard.as_ref() {
                Some(Active::Single(active)) => {
                    if active.player.empty() {
                        return Err(AudioError::Transition(
                            "outgoing playback already finished".to_owned(),
                        ));
                    }
                    let position = active
                        .tracker
                        .position_secs(active.base_secs, active.sample_rate);
                    if position >= (automation.outgoing_end_secs() - 0.02).max(0.0) {
                        return Err(AudioError::Transition(format!(
                            "transition window already passed ({position:.2}s >= {:.2}s)",
                            automation.outgoing_end_secs()
                        )));
                    }
                    active.generation
                }
                Some(Active::Transition(_)) => {
                    return Err(AudioError::Transition(
                        "a transition is already active".to_owned(),
                    ));
                }
                None => {
                    return Err(AudioError::Transition(
                        "no active track to transition from".to_owned(),
                    ));
                }
            }
        };
        let incoming_hook = new_automation_hook();
        let (incoming_buffered, incoming_tracker, incoming_sample_rate, incoming_duration_secs) =
            prepare_incoming_transition_source(
                incoming_path,
                &automation,
                incoming_gain,
                Arc::clone(&incoming_hook),
            )?;

        let mut guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;
        let taken = guard.take();
        let single = match taken {
            Some(Active::Single(active)) if active.generation == expected_generation => active,
            Some(other) => {
                *guard = Some(other);
                return Err(AudioError::Transition(
                    "active playback changed while preparing transition".to_owned(),
                ));
            }
            None => {
                return Err(AudioError::Transition(
                    "active playback disappeared while preparing transition".to_owned(),
                ));
            }
        };
        let position = single
            .tracker
            .position_secs(single.base_secs, single.sample_rate);
        if position >= (automation.outgoing_end_secs() - 0.02).max(0.0) {
            *guard = Some(Active::Single(single));
            return Err(AudioError::Transition(format!(
                "transition window already passed ({position:.2}s >= {:.2}s)",
                automation.outgoing_end_secs()
            )));
        }
        if let Ok(mut hook) = single.outgoing_hook.lock() {
            *hook = AutomationHookValue::Active(automation.clone());
        }

        let mixer = single.mixer.clone();
        let incoming_player = Arc::new(Player::connect_new(&mixer));
        incoming_player.set_volume(volume);
        incoming_player.pause();
        incoming_player.append(incoming_buffered);

        let flags = TransitionFlags::new();
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let scheduler_outgoing = Arc::clone(&single.player);
        let scheduler_incoming = Arc::clone(&incoming_player);
        let scheduler_tracker = single.tracker.clone();
        let scheduler_flags = flags.clone();
        let outgoing_base_secs = single.base_secs;
        let outgoing_sample_rate = single.sample_rate;
        let incoming_play_at = automation.incoming_play_at_secs();
        let scheduler = thread::spawn(move || {
            run_transition_scheduler(
                &scheduler_outgoing,
                &scheduler_incoming,
                &scheduler_tracker,
                outgoing_base_secs,
                outgoing_sample_rate,
                incoming_play_at,
                &scheduler_flags,
                &cancel_rx,
            );
        });

        let transition = TransitionActive {
            outgoing_player: single.player,
            incoming_player,
            mixer,
            outgoing_path: single.spec.path,
            incoming_path: incoming_path.to_path_buf(),
            outgoing_duration_secs: single.duration_secs,
            incoming_duration_secs,
            outgoing_tracker: single.tracker,
            incoming_tracker,
            outgoing_base_secs: single.base_secs,
            incoming_base_secs: automation.incoming_start_secs(),
            outgoing_sample_rate: single.sample_rate,
            incoming_sample_rate,
            outgoing_gain: single.gain,
            incoming_gain,
            outgoing_hook: Some(single.outgoing_hook),
            incoming_hook: Some(incoming_hook),
            automation,
            flags,
            cancel_tx,
            _scheduler: scheduler,
        };
        *guard = Some(Active::Transition(transition));
        Ok(())
    }

    /// Converts an active transition (after the outgoing deck reached silence) back into a normal
    /// single-track playback of the already playing incoming deck, so further tail transitions
    /// can be attached seamlessly.
    pub fn promote_incoming_to_single(&self) -> Result<(), AudioError> {
        let mut guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;
        let Some(Active::Transition(active)) = guard.take() else {
            return Err(AudioError::Transition(
                "no active transition to promote".to_owned(),
            ));
        };
        if !active.outgoing_player.empty() {
            *guard = Some(Active::Transition(active));
            return Err(AudioError::Transition(
                "outgoing deck is still active".to_owned(),
            ));
        }
        if !active.flags.incoming_started.load(Ordering::SeqCst) || active.incoming_player.empty() {
            *guard = Some(Active::Transition(active));
            return Err(AudioError::Transition(
                "incoming deck is not playing".to_owned(),
            ));
        }
        active.flags.cancelled.store(true, Ordering::SeqCst);
        let _ = active.cancel_tx.send(());
        active.outgoing_player.stop();
        let TransitionActive {
            incoming_player,
            mixer,
            incoming_path,
            incoming_duration_secs,
            incoming_tracker,
            incoming_base_secs,
            incoming_sample_rate,
            incoming_gain,
            incoming_hook,
            ..
        } = active;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *guard = Some(Active::Single(SingleActive {
            player: incoming_player,
            mixer,
            spec: RawSourceSpec::from_path(&incoming_path),
            tracker: incoming_tracker,
            sample_rate: incoming_sample_rate,
            base_secs: incoming_base_secs,
            duration_secs: incoming_duration_secs,
            measured_duration_secs: None,
            fade_in_secs: 0.0,
            fade_out_secs: 2.0,
            duration_hint_secs: None,
            gain: incoming_gain,
            generation,
            outgoing_hook: incoming_hook.unwrap_or_else(new_automation_hook),
        }));
        Ok(())
    }

    /// Cancels an attached transition whose incoming deck has not started yet, restoring normal
    /// single-track playback of the outgoing track.
    pub fn cancel_pending_transition(&self) -> Result<(), AudioError> {
        let mut guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;
        if !matches!(guard.as_ref(), Some(Active::Transition(_))) {
            return Err(AudioError::Transition(
                "no active transition to cancel".to_owned(),
            ));
        }
        let Some(Active::Transition(active)) = guard.take() else {
            unreachable!("transition presence checked above");
        };
        if active.flags.incoming_started.load(Ordering::SeqCst) || active.outgoing_player.empty() {
            *guard = Some(Active::Transition(active));
            return Err(AudioError::Transition(
                "transition already started".to_owned(),
            ));
        }
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *guard = Some(Active::Single(cancel_transition_to_single(
            active, generation,
        )));
        Ok(())
    }

    /// Cancels the latest in-flight seek preparation (if any) and invalidates it so it can never
    /// commit later. The active playback is left untouched.
    pub fn cancel_seek(&self) {
        let cancel = self
            .seek_cancel
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        if let Some(cancel) = cancel {
            cancel.store(true, Ordering::SeqCst);
            let _ = self.generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn check_seek_abort(
        &self,
        token: u64,
        cancel: &AtomicBool,
    ) -> Option<Result<SeekOutcome, AudioError>> {
        if cancel.load(Ordering::SeqCst) {
            return Some(Err(AudioError::SeekFailed("seek cancelled".to_owned())));
        }
        if self.generation.load(Ordering::SeqCst) != token {
            return Some(Ok(SeekOutcome::Cancelled));
        }
        None
    }

    /// Seeks the active track (or the relevant deck of an Auto-DJ transition) to
    /// `position_secs` (clamped to the track duration when known).
    ///
    /// Preparation (opening, seeking and prebuffering the new source) happens **without holding
    /// the active mutex**, so status polling, pause, stop and volume changes stay responsive even
    /// on slow/long tracks. A new seek cancels any previous in-flight seek and bumps the
    /// monotonic generation token so stale preparations exit early and can never commit late.
    /// Paused state, current volume and per-track gain are preserved at commit time.
    ///
    /// Streaming tracks that are still downloading reject seeks until
    /// [`Self::relink_stream_path`] swaps in the complete file. During an Auto-DJ transition the
    /// seek interrupts the mix cleanly: an overlapping/outgoing-only transition is cancelled and
    /// the outgoing track becomes normal single playback; an incoming-only transition promotes
    /// the incoming track and seeks on its absolute timeline.
    pub fn seek(&self, position_secs: f64) -> Result<(), AudioError> {
        self.seek_detailed(position_secs).map(|_| ())
    }

    /// Like [`Self::seek`], returning which deck/track was seeked so the shell can keep party
    /// state in sync (notably when an incoming-only Auto-DJ deck is promoted by a seek).
    pub fn seek_detailed(&self, position_secs: f64) -> Result<SeekOutcome, AudioError> {
        if !position_secs.is_finite() {
            return Err(AudioError::SeekFailed(format!(
                "invalid seek position: {position_secs}"
            )));
        }
        let requested_secs = position_secs.max(0.0);
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut guard = self
                .seek_cancel
                .lock()
                .map_err(|_| AudioError::StatePoisoned)?;
            if let Some(previous) = guard.replace(Arc::clone(&cancel)) {
                previous.store(true, Ordering::SeqCst);
            }
        }
        let _registration = SeekCancelRegistration {
            slot: Arc::clone(&self.seek_cancel),
            cancel: Arc::clone(&cancel),
        };
        let token = self.generation.fetch_add(1, Ordering::SeqCst) + 1;

        struct SeekPreparation {
            origin: SeekOrigin,
            single_generation: Option<u64>,
            mixer: Mixer,
            spec: RawSourceSpec,
            path: PathBuf,
            fade_in_secs: f64,
            fade_out_secs: f64,
            duration_hint_secs: Option<f64>,
            measured_duration_secs: Option<f64>,
            previous_duration_secs: Option<f64>,
            gain: f32,
        }

        let target = {
            let guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;
            match guard.as_ref() {
                Some(Active::Single(active)) => {
                    if active.spec.stream.is_some() {
                        return Err(AudioError::SeekFailed(
                            "seek is unavailable while the track is still downloading".to_owned(),
                        ));
                    }
                    SeekPreparation {
                        origin: SeekOrigin::Single,
                        single_generation: Some(active.generation),
                        mixer: active.mixer.clone(),
                        path: active.spec.path.clone(),
                        spec: active.spec.clone(),
                        fade_in_secs: active.fade_in_secs,
                        fade_out_secs: active.fade_out_secs,
                        duration_hint_secs: active.duration_hint_secs,
                        measured_duration_secs: active.measured_duration_secs,
                        previous_duration_secs: active.duration_secs,
                        gain: active.gain,
                    }
                }
                Some(Active::Transition(active)) => {
                    if active.flags.finished.load(Ordering::SeqCst) {
                        return Err(AudioError::SeekFailed("no active track to seek".to_owned()));
                    }
                    let outgoing_active = !active.outgoing_player.empty();
                    let incoming_started = active.flags.incoming_started.load(Ordering::SeqCst);
                    if outgoing_active {
                        let path = active.outgoing_path.clone();
                        let duration = active.outgoing_duration_secs;
                        SeekPreparation {
                            origin: SeekOrigin::TransitionOutgoing,
                            single_generation: None,
                            mixer: active.mixer.clone(),
                            spec: RawSourceSpec::from_path(&path),
                            path,
                            fade_in_secs: 0.0,
                            fade_out_secs: 2.0,
                            duration_hint_secs: duration,
                            measured_duration_secs: None,
                            previous_duration_secs: duration,
                            gain: active.outgoing_gain,
                        }
                    } else if incoming_started && !active.incoming_player.empty() {
                        let path = active.incoming_path.clone();
                        let duration = active.incoming_duration_secs;
                        SeekPreparation {
                            origin: SeekOrigin::TransitionIncoming,
                            single_generation: None,
                            mixer: active.mixer.clone(),
                            spec: RawSourceSpec::from_path(&path),
                            path,
                            fade_in_secs: 0.0,
                            fade_out_secs: 2.0,
                            duration_hint_secs: duration,
                            measured_duration_secs: None,
                            previous_duration_secs: duration,
                            gain: active.incoming_gain,
                        }
                    } else {
                        return Err(AudioError::SeekFailed("no active track to seek".to_owned()));
                    }
                }
                None => {
                    return Err(AudioError::SeekFailed("no active track to seek".to_owned()));
                }
            }
        };

        // Preparation happens entirely outside the active lock.
        #[cfg(test)]
        {
            self.seek_prepare_started.store(true, Ordering::SeqCst);
            let mut remaining_ms = self.seek_prepare_delay_ms.load(Ordering::Relaxed);
            while remaining_ms > 0 {
                if cancel.load(Ordering::SeqCst) {
                    return Err(AudioError::SeekFailed("seek cancelled".to_owned()));
                }
                let step = remaining_ms.min(10);
                thread::sleep(Duration::from_millis(step));
                remaining_ms -= step;
            }
        }
        if let Some(result) = self.check_seek_abort(token, &cancel) {
            return result;
        }
        let mut raw = match open_source_spec_cancellable(&target.spec, Some(Arc::clone(&cancel))) {
            Ok(raw) => raw,
            Err(error) => {
                if let Some(result) = self.check_seek_abort(token, &cancel) {
                    return result;
                }
                return Err(error);
            }
        };
        let duration_secs = target
            .measured_duration_secs
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .or_else(|| effective_duration_secs(raw.total_duration(), target.duration_hint_secs))
            .or_else(|| {
                target
                    .previous_duration_secs
                    .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            });
        let mut target_secs =
            duration_secs.map_or(requested_secs, |duration| requested_secs.min(duration));
        if target_secs > 0.0 {
            let target_pos = Duration::try_from_secs_f64(target_secs).map_err(|error| {
                AudioError::SeekFailed(format!("invalid seek position {target_secs:.3}s: {error}"))
            })?;
            if let Err(error) = raw.try_seek(target_pos) {
                if let Some(result) = self.check_seek_abort(token, &cancel) {
                    return result;
                }
                let retried = duration_secs
                    .filter(|duration| target_secs >= duration - 0.05 && *duration > 0.5)
                    .and_then(|duration| {
                        let retry_secs = (duration - 0.25).max(0.0);
                        let retry_pos = Duration::try_from_secs_f64(retry_secs).ok()?;
                        let mut fresh =
                            open_source_spec_cancellable(&target.spec, Some(Arc::clone(&cancel)))
                                .ok()?;
                        fresh.try_seek(retry_pos).ok()?;
                        Some((fresh, retry_secs))
                    });
                if let Some((fresh, retry_secs)) = retried {
                    raw = fresh;
                    target_secs = retry_secs;
                } else {
                    if let Some(result) = self.check_seek_abort(token, &cancel) {
                        return result;
                    }
                    return Err(AudioError::SeekFailed(seek_failure_message(
                        &target.path,
                        target_secs,
                        &error,
                    )));
                }
            }
        }
        if let Some(result) = self.check_seek_abort(token, &cancel) {
            return result;
        }
        let hook = new_automation_hook();
        let (buffered, tracker) = spawn_buffered_faded_source_with_hook_prebuffer(
            raw,
            target.fade_in_secs,
            target.fade_out_secs,
            target.duration_hint_secs,
            target_secs,
            target.gain,
            Arc::clone(&hook),
            Some(Arc::clone(&cancel)),
            DECODE_SEEK_PREBUFFER_CHUNKS,
        )?;
        if let Some(result) = self.check_seek_abort(token, &cancel) {
            return result;
        }
        let sample_rate = buffered.sample_rate().get();
        let volume = *self.volume.lock().map_err(|_| AudioError::StatePoisoned)?;

        // Commit only if no newer seek/play/stop/cancel happened while we were preparing.
        let mut guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;
        if let Some(result) = self.check_seek_abort(token, &cancel) {
            return result;
        }
        let was_paused = match (target.origin, guard.as_ref()) {
            (SeekOrigin::Single, Some(Active::Single(active)))
                if Some(active.generation) == target.single_generation =>
            {
                Some(active.player.is_paused())
            }
            (SeekOrigin::TransitionOutgoing, Some(Active::Transition(active))) => Some(
                active.flags.paused.load(Ordering::SeqCst) || active.outgoing_player.is_paused(),
            ),
            (SeekOrigin::TransitionIncoming, Some(Active::Transition(active))) => Some(
                active.flags.paused.load(Ordering::SeqCst) || active.incoming_player.is_paused(),
            ),
            _ => None,
        };
        let Some(was_paused) = was_paused else {
            return Ok(SeekOutcome::Cancelled);
        };
        if let Some(previous) = guard.take() {
            if let Active::Transition(active) = &previous {
                disable_transition_hooks(active);
            }
            previous.stop_immediate();
        }
        let player = Arc::new(Player::connect_new(&target.mixer));
        player.set_volume(volume);
        if was_paused {
            player.pause();
        }
        player.append(buffered);
        *guard = Some(Active::Single(SingleActive {
            player,
            mixer: target.mixer,
            spec: target.spec,
            tracker,
            sample_rate,
            base_secs: target_secs,
            duration_secs,
            measured_duration_secs: target.measured_duration_secs,
            fade_in_secs: target.fade_in_secs,
            fade_out_secs: target.fade_out_secs,
            duration_hint_secs: target.duration_hint_secs,
            gain: target.gain,
            generation: token,
            outgoing_hook: hook,
        }));
        Ok(SeekOutcome::Applied {
            origin: target.origin,
            path: target.path,
        })
    }

    /// Stops the current track or transition with a fade-out; returns immediately while the fade
    /// runs on a background thread.
    pub fn stop_with_fade(&self, fade_out_secs: f64) {
        let _ = self.generation.fetch_add(1, Ordering::SeqCst);
        let Ok(mut guard) = self.active.lock() else {
            return;
        };
        let Some(active) = guard.take() else {
            return;
        };
        drop(guard);

        match active {
            Active::Single(active) => stop_single_with_fade(active, fade_out_secs),
            Active::Transition(active) => stop_transition_with_fade(active, fade_out_secs),
        }
    }

    /// Stops playback immediately (no fade; used for emergency cleanup).
    pub fn stop_immediate(&self) {
        let _ = self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.active.lock()
            && let Some(active) = guard.take()
        {
            active.stop_immediate();
        }
    }

    /// Pauses the active track or transition, if any.
    pub fn pause(&self) {
        if let Ok(guard) = self.active.lock()
            && let Some(active) = guard.as_ref()
        {
            match active {
                Active::Single(active) => active.player.pause(),
                Active::Transition(active) => {
                    active.flags.paused.store(true, Ordering::SeqCst);
                    active.outgoing_player.pause();
                    active.incoming_player.pause();
                }
            }
        }
    }

    /// Resumes the active track or transition, if any.
    pub fn resume(&self) {
        if let Ok(guard) = self.active.lock()
            && let Some(active) = guard.as_ref()
        {
            match active {
                Active::Single(active) => active.player.play(),
                Active::Transition(active) => {
                    active.flags.paused.store(false, Ordering::SeqCst);
                    active.outgoing_player.play();
                    if active.flags.incoming_started.load(Ordering::SeqCst) {
                        active.incoming_player.play();
                    }
                }
            }
        }
    }

    /// Sets the output volume (`0.0..=1.0`) for the active and future tracks/transitions.
    pub fn set_volume(&self, volume: f32) -> Result<(), AudioError> {
        let clamped = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let mut stored = self.volume.lock().map_err(|_| AudioError::StatePoisoned)?;
        *stored = clamped;
        if let Ok(guard) = self.active.lock()
            && let Some(active) = guard.as_ref()
        {
            match active {
                Active::Single(active) => active.player.set_volume(clamped),
                Active::Transition(active) => {
                    active.outgoing_player.set_volume(clamped);
                    active.incoming_player.set_volume(clamped);
                }
            }
        }
        Ok(())
    }

    /// Returns the current playback status.
    #[must_use]
    pub fn status(&self) -> PlaybackStatus {
        let volume = self.volume.lock().map(|value| *value).unwrap_or(1.0);
        let xruns = self.xrun_count();
        let Ok(guard) = self.active.lock() else {
            return PlaybackStatus {
                playing: false,
                paused: false,
                path: None,
                position_secs: None,
                duration_secs: None,
                volume,
                xruns,
                seekable: false,
            };
        };
        match guard.as_ref() {
            Some(Active::Single(active)) => {
                let finished = active.player.empty();
                let position_secs = active
                    .tracker
                    .position_secs(active.base_secs, active.sample_rate);
                let position_secs = active
                    .duration_secs
                    .map_or(position_secs, |duration| position_secs.min(duration));
                PlaybackStatus {
                    playing: !finished,
                    paused: active.player.is_paused(),
                    path: Some(active.spec.path.display().to_string()),
                    position_secs: Some(position_secs.max(0.0)),
                    duration_secs: active.duration_secs,
                    volume,
                    xruns,
                    seekable: active.spec.stream.is_none() && !finished,
                }
            }
            Some(Active::Transition(active)) => {
                let finished = active.flags.finished.load(Ordering::SeqCst);
                let paused = active.flags.paused.load(Ordering::SeqCst);
                let outgoing_active = !active.outgoing_player.empty();
                let incoming_started = active.flags.incoming_started.load(Ordering::SeqCst);
                let incoming_active = incoming_started && !active.incoming_player.empty();
                let playing = !finished && (outgoing_active || incoming_active);
                let seekable = !finished && (outgoing_active || incoming_active);
                let outgoing_position = active
                    .outgoing_tracker
                    .position_secs(active.outgoing_base_secs, active.outgoing_sample_rate);
                let incoming_position = active
                    .incoming_tracker
                    .position_secs(active.incoming_base_secs, active.incoming_sample_rate);
                let (path, position_secs, duration_secs) = if outgoing_active {
                    (
                        Some(active.outgoing_path.display().to_string()),
                        Some(outgoing_position),
                        active.outgoing_duration_secs,
                    )
                } else if incoming_started {
                    (
                        Some(active.incoming_path.display().to_string()),
                        Some(incoming_position),
                        active.incoming_duration_secs,
                    )
                } else {
                    (
                        Some(active.outgoing_path.display().to_string()),
                        None,
                        active.outgoing_duration_secs,
                    )
                };
                PlaybackStatus {
                    playing,
                    paused,
                    path,
                    position_secs,
                    duration_secs,
                    volume,
                    xruns,
                    seekable,
                }
            }
            None => PlaybackStatus {
                playing: false,
                paused: false,
                path: None,
                position_secs: None,
                duration_secs: None,
                volume,
                xruns,
                seekable: false,
            },
        }
    }

    /// Returns detailed status for the active (or just-finished) transition, if the current active
    /// playback item is a transition.
    #[must_use]
    pub fn transition_status(&self) -> Option<TransitionStatus> {
        let volume = self.volume.lock().map(|value| *value).unwrap_or(1.0);
        let guard = self.active.lock().ok()?;
        let Some(Active::Transition(active)) = guard.as_ref() else {
            return None;
        };
        let outgoing_active = !active.outgoing_player.empty();
        let incoming_started = active.flags.incoming_started.load(Ordering::SeqCst);
        let incoming_active = incoming_started && !active.incoming_player.empty();
        let finished = active.flags.finished.load(Ordering::SeqCst)
            || (incoming_started && !outgoing_active && !incoming_active);
        let paused = active.flags.paused.load(Ordering::SeqCst);
        let phase = if finished {
            TransitionPhase::Finished
        } else if !incoming_started && outgoing_active {
            TransitionPhase::OutgoingOnly
        } else if outgoing_active && incoming_active {
            TransitionPhase::Overlapping
        } else if incoming_active {
            TransitionPhase::IncomingOnly
        } else {
            TransitionPhase::OutgoingOnly
        };
        let outgoing_position_secs = active
            .outgoing_tracker
            .position_secs(active.outgoing_base_secs, active.outgoing_sample_rate);
        let incoming_absolute_position = active
            .incoming_tracker
            .position_secs(active.incoming_base_secs, active.incoming_sample_rate);
        let incoming_position_secs = incoming_started.then_some(incoming_absolute_position);
        let timeline_secs = if outgoing_active {
            outgoing_position_secs
        } else if incoming_started {
            active.automation.incoming_play_at_secs()
                + (incoming_absolute_position - active.incoming_base_secs).max(0.0)
        } else {
            outgoing_position_secs
        };
        Some(TransitionStatus {
            active: !finished,
            phase,
            paused,
            outgoing_path: active.outgoing_path.display().to_string(),
            incoming_path: active.incoming_path.display().to_string(),
            timeline_secs,
            outgoing_position_secs,
            incoming_position_secs,
            outgoing_active,
            incoming_active,
            volume,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn run_transition_scheduler(
    outgoing_player: &Player,
    incoming_player: &Player,
    outgoing_tracker: &PlaybackTracker,
    outgoing_base_secs: f64,
    outgoing_sample_rate: u32,
    incoming_play_at_secs: f64,
    flags: &TransitionFlags,
    cancel_rx: &mpsc::Receiver<()>,
) {
    let wait_timeout = Duration::from_millis(2);
    // Wait on the outgoing deck's rendered frame clock so pausing/stalls keep both decks
    // synchronized without relying on wall-clock sleeps.
    loop {
        if flags.cancelled.load(Ordering::SeqCst) {
            return;
        }
        let outgoing_position =
            outgoing_tracker.position_secs(outgoing_base_secs, outgoing_sample_rate);
        let outgoing_empty = outgoing_player.empty();
        if incoming_play_at_secs <= 0.0
            || outgoing_empty
            || outgoing_position + 0.000_5 >= incoming_play_at_secs
        {
            break;
        }
        match cancel_rx.recv_timeout(wait_timeout) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    if flags.cancelled.load(Ordering::SeqCst) {
        return;
    }
    flags.incoming_started.store(true, Ordering::SeqCst);
    if !flags.paused.load(Ordering::SeqCst) {
        incoming_player.play();
    }

    // Outgoing stops itself at outgoing_end_secs; incoming continues until its source ends.
    let poll_timeout = Duration::from_millis(20);
    loop {
        if flags.cancelled.load(Ordering::SeqCst) {
            flags.finished.store(true, Ordering::SeqCst);
            return;
        }
        if outgoing_player.empty() && incoming_player.empty() {
            flags.finished.store(true, Ordering::SeqCst);
            return;
        }
        match cancel_rx.recv_timeout(poll_timeout) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                flags.finished.store(true, Ordering::SeqCst);
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn sanitized_fade_secs(fade_out_secs: f64) -> Option<f64> {
    if fade_out_secs.is_finite() && fade_out_secs > 0.0 {
        Some(fade_out_secs.min(3_600.0))
    } else {
        None
    }
}

fn stop_single_with_fade(active: SingleActive, fade_out_secs: f64) {
    let Some(fade_out_secs) = sanitized_fade_secs(fade_out_secs) else {
        active.player.stop();
        return;
    };
    let steps: u32 = 24;
    let start_volume = active.player.volume();
    let step_duration = Duration::from_secs_f64(fade_out_secs / f64::from(steps));
    thread::spawn(move || {
        for step in 1..=steps {
            let remaining = 1.0 - f32::from(step as u16) / f32::from(steps as u16);
            active.player.set_volume(start_volume * remaining.max(0.0));
            thread::sleep(step_duration);
        }
        active.player.stop();
    });
}

fn stop_transition_with_fade(active: TransitionActive, fade_out_secs: f64) {
    active.cancel();
    let Some(fade_out_secs) = sanitized_fade_secs(fade_out_secs) else {
        active.outgoing_player.stop();
        active.incoming_player.stop();
        return;
    };
    let steps: u32 = 24;
    let start_volume = active
        .outgoing_player
        .volume()
        .min(active.incoming_player.volume());
    let step_duration = Duration::from_secs_f64(fade_out_secs / f64::from(steps));
    thread::spawn(move || {
        for step in 1..=steps {
            let remaining = 1.0 - f32::from(step as u16) / f32::from(steps as u16);
            let volume = start_volume * remaining.max(0.0);
            active.outgoing_player.set_volume(volume);
            active.incoming_player.set_volume(volume);
            thread::sleep(step_duration);
        }
        active.outgoing_player.stop();
        active.incoming_player.stop();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use party_core::{TransitionDecision, TransitionEffect, TransitionStyle};

    fn fixture_path(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    fn write_temp(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("write temp file");
        (dir, path)
    }

    struct NoDurationSource {
        samples: std::vec::IntoIter<f32>,
        channels: ChannelCount,
        sample_rate: SampleRate,
    }

    impl Iterator for NoDurationSource {
        type Item = f32;

        fn next(&mut self) -> Option<Self::Item> {
            self.samples.next()
        }
    }

    impl Source for NoDurationSource {
        fn current_span_len(&self) -> Option<usize> {
            Some(usize::from(self.channels.get()))
        }

        fn channels(&self) -> ChannelCount {
            self.channels
        }

        fn sample_rate(&self) -> SampleRate {
            self.sample_rate
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    fn wav_bytes() -> Vec<u8> {
        wav_bytes_with(800, 8_000.0, 0.1)
    }

    fn wav_bytes_with(frames: u32, amplitude: f32, phase_step: f32) -> Vec<u8> {
        let sample_rate = 8_000_u32;
        let data_len = frames * 2;
        let riff_len = 36 + data_len;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&riff_len.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for frame in 0..frames {
            let sample = ((frame as f32 * phase_step).sin() * amplitude) as i16;
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    struct FlagDropSource {
        remaining: usize,
        dropped: Arc<AtomicBool>,
    }

    impl Iterator for FlagDropSource {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            if self.remaining == 0 {
                return None;
            }
            self.remaining -= 1;
            Some(0.25)
        }
    }

    impl Source for FlagDropSource {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> ChannelCount {
            ChannelCount::new(1).expect("mono")
        }

        fn sample_rate(&self) -> SampleRate {
            SampleRate::new(1_000).expect("rate")
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    impl Drop for FlagDropSource {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    struct CountingSource {
        remaining: usize,
        produced: Arc<AtomicU64>,
    }

    impl Iterator for CountingSource {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            if self.remaining == 0 {
                return None;
            }
            self.remaining -= 1;
            self.produced.fetch_add(1, Ordering::Relaxed);
            Some(0.25)
        }
    }

    impl Source for CountingSource {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> ChannelCount {
            ChannelCount::new(1).expect("mono")
        }

        fn sample_rate(&self) -> SampleRate {
            SampleRate::new(1_000).expect("rate")
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    fn transition_decision() -> TransitionDecision {
        TransitionDecision {
            style: TransitionStyle::CrossfadeBarAligned,
            outgoing_start_secs: 0.1,
            outgoing_end_secs: 0.3,
            incoming_play_at_secs: 0.1,
            incoming_start_secs: 0.0,
            overlap_secs: 0.2,
            fade_in_secs: 0.2,
            fade_out_secs: 0.2,
            crossfade_bars: Some(1),
            effects: Vec::new(),
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        }
    }

    fn streaming_input_from_growing_file(
        growing: &party_media::GrowingFile,
        path: &Path,
        extension: &str,
        byte_len: Option<u64>,
    ) -> StreamingInput {
        let source = growing.clone();
        StreamingInput::new(
            path.to_path_buf(),
            Some(extension.to_owned()),
            byte_len,
            move || -> StreamReader { Box::new(source.reader()) },
        )
    }

    #[test]
    #[ignore = "requires outbound network access to SoundCloud"]
    fn live_streaming_soundcloud_fmp4_decodes_growing_file() {
        use party_media::{
            MAX_AUDIO_BYTES, SearchRequest, SoundCloudAnonProvider, SoundCloudDownloadStart,
        };
        let provider = SoundCloudAnonProvider::new().expect("soundcloud init");
        let results = provider
            .search(SearchRequest::new("daft punk", 5))
            .expect("search");
        let mut decoded_ok = false;
        for result in results.iter().take(3) {
            let dir = tempfile::tempdir().expect("tempdir");
            let job =
                match provider.start_download_audio(&result.source_id, dir.path(), MAX_AUDIO_BYTES)
                {
                    Ok(SoundCloudDownloadStart::Streaming(job)) => job,
                    Ok(SoundCloudDownloadStart::Cached(_)) => continue,
                    Err(error) => {
                        println!("start failed for {}: {error}", result.title);
                        continue;
                    }
                };
            let growing = job.growing_file().clone();
            let temp_path = job.temp_path().to_path_buf();
            let extension = if job.mime_type().starts_with("audio/mp4") {
                "m4a"
            } else {
                "mp3"
            };
            let gate = Arc::new(AtomicBool::new(false));
            let job_gate = Arc::clone(&gate);
            let handle = thread::spawn(move || {
                job.run(|progress| {
                    if progress.bytes > 0 && !job_gate.swap(true, Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(500));
                    }
                    true
                })
            });
            let stream = streaming_input_from_growing_file(
                &growing,
                &temp_path,
                extension,
                growing.total_bytes(),
            );
            let spec = RawSourceSpec::from_stream(&stream);
            let opened = open_source_spec(&spec);
            match opened {
                Ok(mut source) => {
                    let mut samples = 0_usize;
                    let mut peak = 0.0_f32;
                    let mut completed_when_sampling = true;
                    while samples < 24_000 {
                        match source.next() {
                            Some(sample) => {
                                if samples == 0 {
                                    completed_when_sampling = growing.is_completed();
                                }
                                peak = peak.max(sample.abs());
                                samples += 1;
                            }
                            None => break,
                        }
                    }
                    println!(
                        "soundcloud stream {}: {samples} samples peak={peak:.3} completed_when_sampling={completed_when_sampling}",
                        result.title
                    );
                    let outcome = handle.join().expect("join job");
                    assert!(samples > 0, "stream should yield decoded samples");
                    assert!(peak > 0.001, "decoded stream should contain audio");
                    if outcome.is_ok() {
                        assert!(
                            !completed_when_sampling,
                            "first decoded sample arrived before download completion"
                        );
                        decoded_ok = true;
                        break;
                    }
                }
                Err(error) => {
                    println!("open stream failed for {}: {error}", result.title);
                    let _ = handle.join();
                }
            }
        }
        assert!(
            decoded_ok,
            "at least one SoundCloud stream should decode progressively"
        );
    }

    #[test]
    #[ignore = "requires outbound network access to YouTube"]
    fn live_streaming_youtube_webm_opus_decodes_growing_file() {
        use party_media::{InnertubeProvider, MAX_AUDIO_BYTES};
        let provider = Arc::new(InnertubeProvider::new().expect("innertube init"));
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("video.webm");
        let job = provider
            .start_streaming_download("A2VpR8HahKc", Some("webm"), &dest, MAX_AUDIO_BYTES)
            .expect("start youtube streaming");
        let growing = job.growing_file().clone();
        let temp_path = job.temp_path().to_path_buf();
        let byte_len = growing.total_bytes();
        let gate = Arc::new(AtomicBool::new(false));
        let job_gate = Arc::clone(&gate);
        let handle = thread::spawn(move || {
            job.run(|progress| {
                if progress.bytes > 0 && !job_gate.swap(true, Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(500));
                }
                true
            })
        });
        let stream = streaming_input_from_growing_file(&growing, &temp_path, "webm", byte_len);
        let spec = RawSourceSpec::from_stream(&stream);
        let mut source = open_source_spec(&spec).expect("open growing webm");
        let mut samples = 0_usize;
        let mut peak = 0.0_f32;
        let mut completed_when_sampling = true;
        while samples < 24_000 {
            match source.next() {
                Some(sample) => {
                    if samples == 0 {
                        completed_when_sampling = growing.is_completed();
                    }
                    peak = peak.max(sample.abs());
                    samples += 1;
                }
                None => break,
            }
        }
        let downloaded = handle.join().expect("join job").expect("download");
        assert!(samples > 0, "stream should yield decoded samples");
        assert!(peak > 0.001, "decoded stream should contain audio");
        assert!(
            !completed_when_sampling,
            "first decoded sample arrived before download completion"
        );
        assert!(downloaded.summary.bytes > 100_000);
        assert!(dest.is_file());
        println!(
            "youtube stream decoded {samples} samples peak={peak:.3} while download finished ({} bytes)",
            downloaded.summary.bytes
        );
    }

    #[test]
    fn streaming_input_opens_reader_backed_webm_opus() {
        let bytes = std::fs::read(fixture_path("opus_stereo_tone.webm")).expect("fixture");
        let len = bytes.len() as u64;
        let source_bytes = bytes.clone();
        let stream = StreamingInput::new(
            "growing.webm",
            Some("webm".to_owned()),
            Some(len),
            move || {
                let data = source_bytes.clone();
                Box::new(std::io::Cursor::new(data))
            },
        );
        let spec = RawSourceSpec::from_stream(&stream);
        let mut source = open_source_spec(&spec).expect("open streaming webm");
        let mut samples = 0_usize;
        while samples < 4_800 {
            assert!(
                source.next().is_some(),
                "stream should yield 100 ms of audio"
            );
            samples += 1;
        }
    }

    #[test]
    fn streaming_input_opens_reader_backed_wav_without_byte_len() {
        let bytes = wav_bytes();
        let source_bytes = bytes.clone();
        let stream = StreamingInput::new("growing.wav", Some("wav".to_owned()), None, move || {
            let data = source_bytes.clone();
            Box::new(std::io::Cursor::new(data))
        });
        let spec = RawSourceSpec::from_stream(&stream);
        let mut source = open_source_spec(&spec).expect("open streaming wav");
        assert!(source.next().is_some(), "wav should decode");
    }

    #[test]
    fn relink_stream_path_updates_active_spec_and_clears_streaming_source() {
        let bytes = wav_bytes();
        let source_bytes = bytes.clone();
        let stream = StreamingInput::new(
            "temp.part",
            Some("wav".to_owned()),
            Some(bytes.len() as u64),
            move || {
                let data = source_bytes.clone();
                Box::new(std::io::Cursor::new(data))
            },
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let final_path = dir.path().join("final.wav");
        std::fs::write(&final_path, &bytes).expect("write final");
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let spec = RawSourceSpec::from_stream(&stream);
        let raw = open_source_spec(&spec).expect("open stream");
        let (buffered, tracker) =
            spawn_buffered_faded_source(raw, 0.0, 0.0, None, 0.0).expect("buffer");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer,
                spec,
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: Some(0.1),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: None,
                gain: 1.0,
                generation: 0,
                outgoing_hook: new_automation_hook(),
            }));
        }
        let before = player.status();
        assert!(
            !before.seekable,
            "a streaming track must report non-seekable before completion"
        );
        let error = player
            .seek(0.05)
            .expect_err("streaming seek must be rejected while downloading");
        assert!(
            matches!(error, AudioError::SeekFailed(ref message) if message.contains("downloading")),
            "unexpected seek error: {error}"
        );
        player.relink_stream_path(Path::new("temp.part"), &final_path);
        let after = player.status();
        assert!(
            after.seekable,
            "complete relinked file must report seekable"
        );
        let guard = player.active.lock().expect("active");
        let Some(Active::Single(active)) = guard.as_ref() else {
            panic!("single active expected");
        };
        assert_eq!(active.spec.path, final_path);
        assert!(active.spec.stream.is_none());
    }

    #[test]
    fn set_duration_hint_if_missing_fills_audio_status_duration() {
        let bytes = wav_bytes();
        let (_dir, wav_path) = write_temp("duration.wav", &bytes);
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let raw = open_raw_source(&wav_path).expect("open wav");
        let (buffered, tracker) =
            spawn_buffered_faded_source(raw, 0.0, 0.0, None, 0.0).expect("buffer");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer,
                spec: RawSourceSpec::from_path(&wav_path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: None,
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: None,
                gain: 1.0,
                generation: 0,
                outgoing_hook: new_automation_hook(),
            }));
        }
        assert_eq!(player.status().duration_secs, None);
        player.set_duration_hint_if_missing(&wav_path, 42.5);
        assert_eq!(player.status().duration_secs, Some(42.5));
        // Another path must not mutate the active track.
        player.set_duration_hint_if_missing(Path::new("other.wav"), 99.0);
        assert_eq!(player.status().duration_secs, Some(42.5));
        // The discovered hint is stored alongside duration_secs so a future seek keeps it.
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected");
            };
            assert_eq!(active.duration_hint_secs, Some(42.5));
        }
        player.stop_immediate();
    }

    #[test]
    fn effective_duration_uses_shorter_known_duration() {
        assert_eq!(
            effective_duration_secs(Some(Duration::from_secs(172)), Some(29.7)),
            Some(29.7)
        );
        assert_eq!(
            effective_duration_secs(Some(Duration::from_secs(10)), Some(251.0)),
            Some(10.0)
        );
        assert_eq!(
            effective_duration_secs(Some(Duration::from_secs(2)), None),
            Some(2.0)
        );
        assert_eq!(effective_duration_secs(None, Some(1.5)), Some(1.5));
        assert_eq!(effective_duration_secs(None, None), None);
    }

    #[test]
    fn seek_failure_message_omits_raw_decoder_errors() {
        let not_supported = SeekError::NotSupported {
            underlying_source: "test",
        };
        let message = seek_failure_message(Path::new("track.mp3"), 62.784, &not_supported);
        assert!(message.contains("62.784"));
        assert!(message.contains("not supported"));
        let damaged = SeekError::Other(Arc::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Symphonia decoder returned an error",
        )));
        let message = seek_failure_message(Path::new("track.mp3"), 62.784, &damaged);
        assert!(message.contains("cannot seek"));
        assert!(!message.contains("Symphonia"));
        assert!(!message.contains("decoder returned an error"));
    }

    #[test]
    fn measured_duration_clamps_seek_on_truncated_mp3() {
        let path = fixture_path("truncated_preview.mp3");
        let wave = analyze_waveform_with_duration(&path, 32, None).expect("waveform");
        let measured = wave.duration_secs;
        assert!(measured > 1.0 && measured < 3.0, "measured {measured}");
        let container = {
            let raw = open_raw_source(&path).expect("open mp3");
            raw.total_duration()
                .expect("Xing header reports a duration")
                .as_secs_f64()
        };
        assert!(
            container > 5.0 && container > measured * 2.0,
            "fixture must simulate a truncated MP3 whose header claims the full track \
             (container={container}, measured={measured})"
        );

        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let raw = open_raw_source(&path).expect("open mp3");
        let (buffered, tracker) =
            spawn_buffered_faded_source(raw, 0.0, 0.0, Some(container), 0.0).expect("buffer");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer,
                spec: RawSourceSpec::from_path(&path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: Some(container),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: Some(container),
                gain: 1.0,
                generation: 0,
                outgoing_hook: new_automation_hook(),
            }));
        }
        assert_eq!(player.status().duration_secs, Some(container));

        player.set_measured_duration(&path, measured);
        let status = player.status();
        assert!(
            (status.duration_secs.expect("duration") - measured).abs() < 0.01,
            "status must use measured duration: {status:?}"
        );

        let outcome = player
            .seek_detailed(4.0)
            .expect("seek past the real end clamps to the measured duration");
        assert!(matches!(
            outcome,
            SeekOutcome::Applied {
                origin: SeekOrigin::Single,
                ..
            }
        ));
        let status = player.status();
        assert!(
            (status.duration_secs.expect("duration") - measured).abs() < 0.01,
            "duration must stay consistent after seek: {status:?}"
        );
        let position = status.position_secs.expect("position");
        assert!(
            position <= measured + 0.02 && position >= (measured - 0.4).max(0.0),
            "seek should land near the real end: {status:?} (measured {measured})"
        );

        // A different path must not overwrite the active measured duration.
        player.set_measured_duration(Path::new("other.mp3"), 99.0);
        assert!(
            (player.status().duration_secs.expect("duration") - measured).abs() < 0.01,
            "unrelated path must not mutate active duration"
        );
        player.stop_immediate();
    }

    #[test]
    fn seek_on_truncated_mp3_without_measurement_never_exposes_raw_decoder_error() {
        let path = fixture_path("truncated_preview.mp3");
        let container = {
            let raw = open_raw_source(&path).expect("open mp3");
            raw.total_duration()
                .expect("Xing header reports a duration")
                .as_secs_f64()
        };
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let raw = open_raw_source(&path).expect("open mp3");
        let (buffered, tracker) =
            spawn_buffered_faded_source(raw, 0.0, 0.0, Some(container), 0.0).expect("buffer");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer,
                spec: RawSourceSpec::from_path(&path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: Some(container),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: Some(container),
                gain: 1.0,
                generation: 0,
                outgoing_hook: new_automation_hook(),
            }));
        }
        match player.seek_detailed(container - 0.5) {
            Ok(_) => {}
            Err(AudioError::SeekFailed(message)) => {
                assert!(message.contains("cannot seek"), "{message}");
                assert!(!message.contains("Symphonia"), "{message}");
                assert!(!message.contains("decoder returned an error"), "{message}");
            }
            Err(other) => panic!("unexpected seek error: {other}"),
        }
        player.stop_immediate();
    }

    #[test]
    fn seek_preparation_does_not_block_status_or_stop_and_stale_seek_is_discarded() {
        let bytes = wav_bytes();
        let (_dir, wav_path) = write_temp("slow-seek.wav", &bytes);
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let raw = open_raw_source(&wav_path).expect("open initial wav");
        let (buffered, tracker) =
            spawn_buffered_faded_source(raw, 0.0, 0.0, None, 0.0).expect("buffer");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer,
                spec: RawSourceSpec::from_path(&wav_path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: Some(0.1),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: Some(0.1),
                gain: 1.0,
                generation: 0,
                outgoing_hook: new_automation_hook(),
            }));
        }
        assert!(player.status().seekable, "local file should be seekable");

        // Deterministically slow down preparation outside the active mutex.
        player.seek_prepare_started.store(false, Ordering::SeqCst);
        player.seek_prepare_delay_ms.store(350, Ordering::SeqCst);
        let seek_player = player.clone();
        let seeker = thread::spawn(move || seek_player.seek(0.05));
        // Wait until the seek is actually inside preparation before probing other controls.
        let wait_start = std::time::Instant::now();
        while !player.seek_prepare_started.load(Ordering::SeqCst) {
            assert!(
                wait_start.elapsed() < Duration::from_secs(2),
                "seek thread did not start preparing in time"
            );
            thread::yield_now();
        }

        let started = std::time::Instant::now();
        let during = player.status();
        let status_elapsed = started.elapsed();
        assert!(
            during.playing,
            "playback should stay active while seek prepares: {during:?}"
        );
        assert!(
            status_elapsed < Duration::from_millis(100),
            "status() blocked for {status_elapsed:?} during seek preparation"
        );

        let started = std::time::Instant::now();
        player.stop_immediate();
        let stop_elapsed = started.elapsed();
        assert!(
            stop_elapsed < Duration::from_millis(100),
            "stop_immediate() blocked for {stop_elapsed:?} during seek preparation"
        );

        // The stale seek finishes after its preparation delay, but must not resurrect playback.
        let seek_result = seeker.join().expect("seek thread");
        assert!(
            seek_result.is_ok(),
            "stale seek should be discarded cleanly: {seek_result:?}"
        );
        let after = player.status();
        assert!(
            !after.playing,
            "stale seek must not replace a stopped track: {after:?}"
        );
    }

    #[test]
    fn opus_source_matches_bulk_decoder_and_seeks() {
        let path = fixture_path("opus_stereo_tone.webm");
        let bulk = crate::decode_opus_file(&path).expect("bulk decode");
        let mut source = OpusSource::open(&RawSourceSpec::from_path(&path)).expect("opus source");
        assert_eq!(source.channels().get(), 2);
        assert_eq!(source.sample_rate().get(), 48_000);
        let mut collected = Vec::new();
        for sample in source.by_ref() {
            collected.push(sample);
        }
        assert_eq!(collected.len(), bulk.samples.len());
        assert!(
            collected
                .iter()
                .zip(bulk.samples.iter())
                .all(|(left, right)| (left - right).abs() < 1e-6)
        );
        assert_eq!(source.current_span_len(), Some(0));

        // Seeking to 0.25s lands exactly 12 000 stereo frames later (no pre-skip replay).
        source
            .try_seek(Duration::from_millis(250))
            .expect("seek to cue");
        let mut after_cue = Vec::new();
        for sample in source.by_ref() {
            after_cue.push(sample);
        }
        let expected_remaining = bulk.samples.len() - 12_000 * 2;
        assert!(
            after_cue.len().abs_diff(expected_remaining) <= 2,
            "after seek got {} samples, expected about {expected_remaining}",
            after_cue.len()
        );
        // Seeking to 0 replays the beginning; seeking past the end exhausts the source.
        source
            .try_seek(Duration::from_millis(0))
            .expect("seek to start");
        assert!(source.next().is_some());
        source
            .try_seek(Duration::from_secs(10))
            .expect("seek past end saturates");
        assert!(source.next().is_none());
    }

    #[test]
    fn public_playback_api_reports_decode_errors_without_touching_output_device() {
        let (_dir, corrupt) = write_temp("broken.webm", b"\x1A\x45\xDF\xA3not really ebml");
        let good = fixture_path("opus_stereo_tone.webm");
        let player = AudioPlayer::new();

        let error = player
            .play_file(&corrupt, 0.5)
            .expect_err("corrupt play_file must fail");
        assert!(matches!(error, AudioError::Decode { .. }), "got {error}");

        let decision = TransitionDecision {
            style: TransitionStyle::CrossfadeBarAligned,
            outgoing_start_secs: 0.1,
            outgoing_end_secs: 0.3,
            incoming_play_at_secs: 0.1,
            incoming_start_secs: 0.0,
            overlap_secs: 0.2,
            fade_in_secs: 0.2,
            fade_out_secs: 0.2,
            crossfade_bars: Some(1),
            effects: Vec::new(),
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        let error = player
            .play_transition(&corrupt, &good, &decision)
            .expect_err("corrupt outgoing must fail");
        assert!(matches!(error, AudioError::Decode { .. }), "got {error}");
        let error = player
            .play_transition(&good, &corrupt, &decision)
            .expect_err("corrupt incoming must fail");
        assert!(matches!(error, AudioError::Decode { .. }), "got {error}");
        assert!(player.transition_status().is_none());
        assert!(!player.status().playing);
    }

    #[test]
    fn open_raw_source_falls_back_to_wav_decoder() {
        let (_dir, path) = write_temp("tone.wav", &wav_bytes());
        let source = open_raw_source(&path).expect("wav fallback");
        assert_eq!(source.channels().get(), 1);
        assert_eq!(source.sample_rate().get(), 8_000);
        let mut frames = 0_usize;
        let mut peak = 0.0_f32;
        for sample in source {
            frames += 1;
            peak = peak.max(sample.abs());
        }
        assert!((795..=805).contains(&frames), "decoded {frames} samples");
        assert!(peak > 0.05, "wav fallback should produce audio");
    }

    #[test]
    fn open_raw_source_reports_corrupt_webm_and_missing_files() {
        let (_dir, corrupt) = write_temp("broken.webm", b"\x1A\x45\xDF\xA3not really ebml");
        let error = match open_raw_source(&corrupt) {
            Err(error) => error,
            Ok(_) => panic!("corrupt webm must fail"),
        };
        assert!(matches!(error, AudioError::Decode { .. }), "got {error}");

        let missing = fixture_path("does-not-exist.webm");
        let error = match open_raw_source(&missing) {
            Err(error) => error,
            Ok(_) => panic!("missing file must fail"),
        };
        assert!(matches!(error, AudioError::Io(_)), "got {error}");
    }

    #[test]
    fn transition_deck_source_applies_automation_and_stops_outgoing() {
        // Pure synthetic source (no Opus/rodio decoder needed) wrapped with automation.
        let source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![1.0_f32; 5_000],
        );
        let decision = TransitionDecision {
            style: TransitionStyle::FadeOutIn,
            outgoing_start_secs: 1.0,
            outgoing_end_secs: 2.0,
            incoming_play_at_secs: 2.0,
            incoming_start_secs: 0.0,
            overlap_secs: 0.0,
            fade_in_secs: 1.0,
            fade_out_secs: 1.0,
            crossfade_bars: None,
            effects: Vec::new(),
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        let automation = TransitionAutomation::new(&decision)
            .with_outgoing_fade_in(DEFAULT_OUTGOING_FADE_IN_SECS);
        let deck = TransitionDeckSource::new(Box::new(source), Deck::Outgoing, &automation, 1.0);
        let mut samples = Vec::new();
        for sample in deck {
            samples.push(sample);
        }
        assert_eq!(samples.len(), 2_000, "outgoing stops at outgoing_end");
        assert!(
            samples[0].abs() < 1e-6,
            "outgoing fade-in starts at silence"
        );
        assert!(samples[500] > 0.2, "outgoing reaches audible level");
        assert!(samples[1_500] > 0.3 && samples[1_500] < 0.7);
        assert!(samples.last().copied().unwrap_or(1.0).abs() < 0.02);
    }

    #[test]
    fn transition_deck_source_applies_bass_swap_on_incoming() {
        let source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(48_000).expect("rate"),
            vec![0.25_f32; 48_000],
        );
        let decision = TransitionDecision {
            style: TransitionStyle::BassSwapCrossfade,
            outgoing_start_secs: 0.0,
            outgoing_end_secs: 1.0,
            incoming_play_at_secs: 0.0,
            incoming_start_secs: 0.0,
            overlap_secs: 1.0,
            fade_in_secs: 0.25,
            fade_out_secs: 1.0,
            crossfade_bars: Some(1),
            effects: vec![TransitionEffect::BassSwap {
                low_shelf_hz: 200.0,
                cut_db: -12.0,
                swap_at_fraction: 0.5,
            }],
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        let automation = TransitionAutomation::new(&decision);
        let deck = TransitionDeckSource::new(Box::new(source), Deck::Incoming, &automation, 1.0);
        assert_eq!(deck.channels().get(), 1);
        assert_eq!(deck.sample_rate().get(), 48_000);
        let mut samples = Vec::new();
        for sample in deck {
            samples.push(sample);
        }
        assert_eq!(samples.len(), 48_000);
        assert!(samples.iter().all(|sample| sample.is_finite()));
        // After fade-in and before swap the low shelf cuts the DC level (~0.25 * 0.25 = 0.0625).
        let cut_sample = samples[12_000];
        assert!(
            cut_sample > 0.03 && cut_sample < 0.1,
            "cut sample {cut_sample}"
        );
        // After the swap the shelf is open; DC settles close to 0.25 (brief filter transient).
        let open_sample = samples[40_000];
        assert!(
            open_sample > 0.2 && open_sample < 0.3,
            "open sample {open_sample}"
        );
    }

    #[test]
    fn track_gain_is_sanitized_and_applied_before_fades() {
        assert_eq!(sanitize_track_gain(f32::NAN), 1.0);
        assert_eq!(sanitize_track_gain(f32::INFINITY), 1.0);
        assert_eq!(sanitize_track_gain(0.0), MIN_TRACK_GAIN);
        assert_eq!(sanitize_track_gain(-3.0), MIN_TRACK_GAIN);
        assert_eq!(sanitize_track_gain(10.0), MAX_TRACK_GAIN);
        assert_eq!(sanitize_track_gain(2.0), 2.0);

        let source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.25_f32; 10],
        );
        let deck =
            AutomationDeckSource::new(Box::new(source), 0.0, None, 0.0, new_automation_hook(), 2.0);
        let samples: Vec<f32> = deck.collect();
        assert_eq!(samples.len(), 10);
        assert!(
            samples.iter().all(|sample| (*sample - 0.5).abs() < 1e-6),
            "static gain must scale decoded PCM: {samples:?}"
        );

        // The fade envelope still runs after the static gain.
        let source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.25_f32; 10],
        );
        let automated =
            AutomationDeckSource::new(Box::new(source), 0.0, None, 0.0, new_automation_hook(), 2.0);
        let faded = TailFadeSource::with_fades(Box::new(automated), 0.005, 0.0, None, 0.0);
        let samples: Vec<f32> = faded.collect();
        assert!(samples[0].abs() < 1e-6, "fade-in starts at silence");
        assert!((samples[5] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn transition_deck_source_applies_gain_before_automation() {
        let source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.25_f32; 3_000],
        );
        let decision = TransitionDecision {
            style: TransitionStyle::FadeOutIn,
            outgoing_start_secs: 1.0,
            outgoing_end_secs: 2.0,
            incoming_play_at_secs: 2.0,
            incoming_start_secs: 0.0,
            overlap_secs: 0.0,
            fade_in_secs: 1.0,
            fade_out_secs: 1.0,
            crossfade_bars: None,
            effects: Vec::new(),
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        let automation = TransitionAutomation::new(&decision);
        let deck = TransitionDeckSource::new(Box::new(source), Deck::Outgoing, &automation, 2.0);
        let samples: Vec<f32> = deck.collect();
        assert_eq!(samples.len(), 2_000);
        assert!(
            (samples[500] - 0.5).abs() < 1e-4,
            "pre-fade gain should be 0.25 * 2, got {}",
            samples[500]
        );
        assert!(
            samples[1_500] > 0.15 && samples[1_500] < 0.35,
            "automation envelope still applies after gain: {}",
            samples[1_500]
        );
    }

    #[test]
    fn public_gain_apis_report_errors_without_touching_output_device() {
        let (_dir, corrupt) = write_temp("broken-gain.webm", b"\x1A\x45\xDF\xA3not really ebml");
        let good = fixture_path("opus_stereo_tone.webm");
        let player = AudioPlayer::new();
        let error = player
            .play_file_with_fades_and_duration_gain(&corrupt, 0.5, 0.5, Some(2.0), 2.0)
            .expect_err("corrupt gain playback must fail");
        assert!(matches!(error, AudioError::Decode { .. }), "got {error}");
        let error = player
            .play_file_with_fades_duration_from_gain(&corrupt, 0.1, 0.5, 0.5, None, 2.0)
            .expect_err("corrupt from-offset gain playback must fail");
        assert!(matches!(error, AudioError::Decode { .. }), "got {error}");

        let bytes = vec![0_u8; 4];
        let stream = StreamingInput::new(
            "broken.wav",
            Some("wav".to_owned()),
            Some(4),
            move || -> StreamReader { Box::new(std::io::Cursor::new(bytes.clone())) },
        );
        assert!(
            player
                .play_stream_with_fades_and_duration_gain(stream, 0.5, 0.5, None, 2.0)
                .is_err(),
            "invalid stream must fail before opening the output device"
        );

        let decision = transition_decision();
        let error = player
            .play_transition_with_gains(&corrupt, &good, &decision, 2.0, 0.5)
            .expect_err("corrupt outgoing transition must fail");
        assert!(matches!(error, AudioError::Decode { .. }), "got {error}");
        let error = player
            .start_tail_transition_with_gain(&good, &decision, 2.0)
            .expect_err("tail transition without active track must fail");
        assert!(matches!(error, AudioError::Transition(_)), "got {error}");
        assert!(player.transition_status().is_none());
        assert!(!player.status().playing);
    }

    #[test]
    fn promote_and_cancel_transition_preserve_deck_gains() {
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let decision = transition_decision();
        let automation = TransitionAutomation::new(&decision);
        let player = AudioPlayer::new();

        let incoming_source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.1_f32; 100],
        );
        let incoming_player = Player::connect_new(&mixer);
        incoming_player.append(incoming_source);
        let flags = TransitionFlags::new();
        flags.incoming_started.store(true, Ordering::SeqCst);
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let scheduler = thread::spawn(move || {
            let _ = cancel_rx.recv();
        });
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Transition(TransitionActive {
                outgoing_player: Arc::new(Player::connect_new(&mixer)),
                incoming_player: Arc::new(incoming_player),
                mixer: mixer.clone(),
                outgoing_path: PathBuf::from("outgoing.wav"),
                incoming_path: PathBuf::from("incoming.wav"),
                outgoing_duration_secs: Some(2.0),
                incoming_duration_secs: Some(3.0),
                outgoing_tracker: PlaybackTracker::new(),
                incoming_tracker: PlaybackTracker::new(),
                outgoing_base_secs: 0.0,
                incoming_base_secs: 0.0,
                outgoing_sample_rate: 48_000,
                incoming_sample_rate: 1_000,
                outgoing_gain: 0.5,
                incoming_gain: 2.5,
                outgoing_hook: None,
                incoming_hook: None,
                automation: automation.clone(),
                flags,
                cancel_tx,
                _scheduler: scheduler,
            }));
        }
        player
            .promote_incoming_to_single()
            .expect("promote incoming");
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected after promotion");
            };
            assert_eq!(active.gain, 2.5);
            assert_eq!(active.sample_rate, 1_000);
        }
        player.stop_immediate();

        let outgoing_source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.1_f32; 100],
        );
        let outgoing_player = Player::connect_new(&mixer);
        outgoing_player.append(outgoing_source);
        let flags = TransitionFlags::new();
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let scheduler = thread::spawn(move || {
            let _ = cancel_rx.recv();
        });
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Transition(TransitionActive {
                outgoing_player: Arc::new(outgoing_player),
                incoming_player: Arc::new(Player::connect_new(&mixer)),
                mixer: mixer.clone(),
                outgoing_path: PathBuf::from("outgoing.wav"),
                incoming_path: PathBuf::from("incoming.wav"),
                outgoing_duration_secs: Some(2.0),
                incoming_duration_secs: Some(3.0),
                outgoing_tracker: PlaybackTracker::new(),
                incoming_tracker: PlaybackTracker::new(),
                outgoing_base_secs: 0.0,
                incoming_base_secs: 0.0,
                outgoing_sample_rate: 48_000,
                incoming_sample_rate: 48_000,
                outgoing_gain: 0.75,
                incoming_gain: 3.0,
                outgoing_hook: None,
                incoming_hook: None,
                automation,
                flags,
                cancel_tx,
                _scheduler: scheduler,
            }));
        }
        player
            .cancel_pending_transition()
            .expect("cancel pending transition");
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected after cancel");
            };
            assert_eq!(active.gain, 0.75);
        }
        player.stop_immediate();
    }

    #[test]
    fn seek_preserves_track_gain() {
        let bytes = wav_bytes();
        let (_dir, wav_path) = write_temp("gain-seek.wav", &bytes);
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let raw = open_raw_source(&wav_path).expect("open wav");
        let hook = new_automation_hook();
        let automated = AutomationDeckSource::new(raw, 0.0, None, 0.0, Arc::clone(&hook), 2.0);
        let faded = TailFadeSource::with_fades(Box::new(automated), 0.0, 0.0, Some(0.1), 0.0);
        let (buffered, tracker) = BufferedSource::spawn(Box::new(faded)).expect("buffer");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer,
                spec: RawSourceSpec::from_path(&wav_path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: Some(0.1),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: Some(0.1),
                gain: 2.0,
                generation: 0,
                outgoing_hook: hook,
            }));
        }
        player.seek(0.05).expect("seek");
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected after seek");
            };
            assert_eq!(active.gain, 2.0);
            assert!((active.base_secs - 0.05).abs() < 1e-9);
        }
        player.stop_immediate();
    }

    #[test]
    fn seek_in_outgoing_only_transition_cancels_and_seeks_outgoing() {
        let outgoing_bytes = wav_bytes_with(32_000, 0.8, 0.05);
        let incoming_bytes = wav_bytes_with(32_000, 0.7, 0.07);
        let (_out_dir, outgoing_path) = write_temp("seek-outgoing.wav", &outgoing_bytes);
        let (_in_dir, incoming_path) = write_temp("seek-incoming.wav", &incoming_bytes);
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let hook = new_automation_hook();
        let raw = open_raw_source(&outgoing_path).expect("open outgoing");
        let automated = AutomationDeckSource::new(raw, 0.0, None, 0.0, hook.clone(), 1.5);
        let faded = TailFadeSource::with_fades(Box::new(automated), 0.0, 0.0, Some(4.0), 0.0);
        let (buffered, tracker) = BufferedSource::spawn(Box::new(faded)).expect("buffer outgoing");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer: mixer.clone(),
                spec: RawSourceSpec::from_path(&outgoing_path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: Some(4.0),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: Some(4.0),
                gain: 1.5,
                generation: 0,
                outgoing_hook: hook.clone(),
            }));
        }
        let decision = TransitionDecision {
            style: TransitionStyle::CrossfadeBarAligned,
            outgoing_start_secs: 2.0,
            outgoing_end_secs: 3.0,
            incoming_play_at_secs: 2.0,
            incoming_start_secs: 0.5,
            overlap_secs: 1.0,
            fade_in_secs: 1.0,
            fade_out_secs: 1.0,
            crossfade_bars: Some(1),
            effects: Vec::new(),
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        player
            .start_tail_transition(&incoming_path, &decision)
            .expect("attach tail transition");
        let before = player.status();
        assert!(before.playing);
        assert!(
            before.seekable,
            "outgoing-only tail transition should be seekable: {before:?}"
        );
        assert_eq!(
            before.path.as_deref(),
            Some(outgoing_path.display().to_string().as_str())
        );
        assert_eq!(before.duration_secs, Some(4.0));
        let transition = player.transition_status().expect("transition status");
        assert_eq!(transition.phase, TransitionPhase::OutgoingOnly);
        assert!(matches!(
            (*hook.lock().expect("hook")).clone(),
            AutomationHookValue::Active(_)
        ));

        player
            .seek(1.25)
            .expect("seeking an outgoing-only transition should cancel and seek");
        assert!(player.transition_status().is_none());
        assert!(matches!(
            (*hook.lock().expect("hook")).clone(),
            AutomationHookValue::Disabled
        ));
        let after = player.status();
        assert!(after.playing);
        assert!(after.seekable);
        assert_eq!(
            after.path.as_deref(),
            Some(outgoing_path.display().to_string().as_str())
        );
        assert!(
            (after.duration_secs.unwrap_or(0.0) - 4.0).abs() < 0.01,
            "seek should keep outgoing duration: {after:?}"
        );
        assert!(
            (after.position_secs.unwrap_or(0.0) - 1.25).abs() < 0.002,
            "seek should land on outgoing timeline: {after:?}"
        );
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected after seek");
            };
            assert_eq!(active.gain, 1.5);
            assert!((active.base_secs - 1.25).abs() < 1e-9);
        }
        player.stop_immediate();
    }

    #[test]
    fn pending_transition_seek_cancels_scheduler_and_stops_incoming_deck() {
        let (mixer, mut mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let (_dir, wav_path) = write_temp("pending-seek.wav", &wav_bytes_with(32_000, 0.8, 0.05));
        let hook = new_automation_hook();
        let raw = open_raw_source(&wav_path).expect("open outgoing");
        let automated = AutomationDeckSource::new(raw, 0.0, None, 0.0, hook.clone(), 0.75);
        let faded = TailFadeSource::with_fades(Box::new(automated), 0.0, 0.0, Some(4.0), 0.0);
        let (outgoing_buffered, outgoing_tracker) =
            BufferedSource::spawn(Box::new(faded)).expect("buffer outgoing");
        let outgoing_sample_rate = outgoing_buffered.sample_rate().get();
        let outgoing_player = Player::connect_new(&mixer);
        outgoing_player.append(outgoing_buffered);
        let incoming_player = Arc::new(Player::connect_new(&mixer));
        incoming_player.append(rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.1_f32; 4_000],
        ));
        incoming_player.pause();
        let flags = TransitionFlags::new();
        let flags_handle = flags.clone();
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let scheduler = thread::spawn(move || {
            let _ = cancel_rx.recv();
        });
        let player = AudioPlayer::new();
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Transition(TransitionActive {
                outgoing_player: Arc::new(outgoing_player),
                incoming_player: Arc::clone(&incoming_player),
                mixer: mixer.clone(),
                outgoing_path: wav_path.clone(),
                incoming_path: PathBuf::from("incoming.wav"),
                outgoing_duration_secs: Some(4.0),
                incoming_duration_secs: Some(4.0),
                outgoing_tracker,
                incoming_tracker: PlaybackTracker::new(),
                outgoing_base_secs: 0.0,
                incoming_base_secs: 0.0,
                outgoing_sample_rate,
                incoming_sample_rate: 1_000,
                outgoing_gain: 0.75,
                incoming_gain: 2.0,
                outgoing_hook: Some(hook.clone()),
                incoming_hook: None,
                automation: TransitionAutomation::new(&transition_decision()),
                flags,
                cancel_tx,
                _scheduler: scheduler,
            }));
        }
        let before = player.status();
        assert!(
            before.seekable,
            "outgoing-only transition should seek: {before:?}"
        );
        assert_eq!(
            player.transition_status().expect("transition").phase,
            TransitionPhase::OutgoingOnly
        );

        player.seek(0.5).expect("seek pending transition");
        assert!(flags_handle.cancelled.load(Ordering::SeqCst));
        assert!(!flags_handle.incoming_started.load(Ordering::SeqCst));
        assert!(matches!(
            (*hook.lock().expect("hook")).clone(),
            AutomationHookValue::Disabled
        ));
        assert!(player.transition_status().is_none());
        let after = player.status();
        assert!(after.playing);
        assert!(after.seekable);
        assert!(
            (after.position_secs.unwrap_or(0.0) - 0.5).abs() < 0.002,
            "seek position: {after:?}"
        );
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected after seek");
            };
            assert_eq!(active.gain, 0.75);
            assert!((active.base_secs - 0.5).abs() < 1e-9);
        }
        // Pull mixer output so the stopped incoming deck's periodic access drains its queue.
        let mut incoming_drained = false;
        for _ in 0..100_000 {
            let _ = mixer_source.next();
            if incoming_player.empty() {
                incoming_drained = true;
                break;
            }
        }
        assert!(
            incoming_drained,
            "cancelled incoming deck must stop and empty its queue"
        );
        player.stop_immediate();
    }

    #[test]
    fn probe_audio_duration_reads_wav_without_output_device() {
        let (_dir, path) = write_temp("probe.wav", &wav_bytes());
        let duration = probe_audio_duration(&path).expect("probe wav");
        let seconds = duration.expect("known duration");
        assert!(seconds > 0.05 && seconds < 0.2, "duration {seconds}");
        assert!(probe_audio_duration(&fixture_path("does-not-exist.wav")).is_err());
    }

    #[test]
    fn tail_fade_source_fades_only_the_last_duration() {
        let source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![1.0_f32; 1_000],
        );
        let faded = TailFadeSource::new(Box::new(source), 0.2, None);
        let samples: Vec<f32> = faded.collect();
        assert_eq!(samples.len(), 1_000);
        assert!((samples[0] - 1.0).abs() < 1e-6);
        assert!((samples[799] - 1.0).abs() < 1e-6);
        assert!(samples[900] > 0.4 && samples[900] < 0.6);
        assert!(samples[999] < 0.01);

        // A duration hint is used when the decoder reports no total duration (fragmented MP4).
        let source = NoDurationSource {
            samples: vec![1.0_f32; 1_000].into_iter(),
            channels: ChannelCount::new(1).expect("mono"),
            sample_rate: SampleRate::new(1_000).expect("rate"),
        };
        let hinted = TailFadeSource::new(Box::new(source), 0.2, Some(0.5));
        let samples: Vec<f32> = hinted.collect();
        assert_eq!(samples.len(), 1_000);
        assert_eq!(samples[299], 1.0);
        assert!(samples[400] > 0.4 && samples[400] < 0.6);
        assert!(samples[700].abs() < 1e-6);
        assert!(samples[999].abs() < 1e-6);
    }

    #[test]
    fn tail_fade_source_keeps_audio_unfaded_when_disabled() {
        let source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.5_f32; 100],
        );
        let faded = TailFadeSource::new(Box::new(source), 0.0, None);
        let samples: Vec<f32> = faded.collect();
        assert_eq!(samples.len(), 100);
        assert!(samples.iter().all(|sample| (*sample - 0.5).abs() < 1e-6));
    }

    #[test]
    fn tail_fade_source_tracks_seek_offset_and_partial_fade_in() {
        // The caller seeks the raw source to 0.9 s; the wrapper receives the remaining 100
        // frames and keeps the tail envelope aligned to the 1.0 s track end (duration hint,
        // since the test source does not know its full length).
        let source = NoDurationSource {
            samples: vec![1.0_f32; 100].into_iter(),
            channels: ChannelCount::new(1).expect("mono"),
            sample_rate: SampleRate::new(1_000).expect("rate"),
        };
        let faded = TailFadeSource::with_fades(Box::new(source), 0.0, 0.2, Some(1.0), 0.9);
        let samples: Vec<f32> = faded.collect();
        assert_eq!(samples.len(), 100);
        assert!((samples[0] - 0.5).abs() < 0.01, "first {}", samples[0]);
        assert!(samples[99].abs() < 0.02, "last {}", samples[99]);

        // Seeking into the fade-in window resumes partway through the ramp, not from silence.
        let source = NoDurationSource {
            samples: vec![1.0_f32; 900].into_iter(),
            channels: ChannelCount::new(1).expect("mono"),
            sample_rate: SampleRate::new(1_000).expect("rate"),
        };
        let faded = TailFadeSource::with_fades(Box::new(source), 0.2, 0.0, Some(1.0), 0.1);
        let samples: Vec<f32> = faded.collect();
        assert_eq!(samples.len(), 900);
        assert!((samples[0] - 0.5).abs() < 0.01, "first {}", samples[0]);
        assert!((samples[100] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn xrun_callback_counts_only_xruns_and_initial_status_exposes_new_fields() {
        let xruns = Arc::new(AtomicU64::new(0));
        let mut callback = make_error_callback(Arc::clone(&xruns));
        callback(rodio::cpal::Error::new(rodio::cpal::ErrorKind::Xrun));
        callback(rodio::cpal::Error::new(rodio::cpal::ErrorKind::Xrun));
        callback(rodio::cpal::Error::new(
            rodio::cpal::ErrorKind::DeviceChanged,
        ));
        assert_eq!(xruns.load(Ordering::Relaxed), 2);

        let player = AudioPlayer::new();
        assert_eq!(player.xrun_count(), 0);
        let status = player.status();
        assert!(!status.playing);
        assert_eq!(status.duration_secs, None);
        assert_eq!(status.xruns, 0);
        let error = player.seek(1.0).expect_err("seek with no track must fail");
        assert!(matches!(error, AudioError::SeekFailed(_)), "got {error}");
        assert!(matches!(
            player.seek(f64::NAN),
            Err(AudioError::SeekFailed(_))
        ));
        assert_eq!(player.xrun_count(), 0, "errors must not open the sink");
    }

    #[test]
    fn buffered_source_streams_counts_starvation_and_ends_on_disconnect() {
        let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(1);
        let (recycle_tx, _recycle_rx) = mpsc::sync_channel::<Vec<f32>>(1);
        let tracker = PlaybackTracker::new();
        let mut source = BufferedSource {
            rx,
            recycle_tx,
            current: Vec::new(),
            pos: 0,
            channels: ChannelCount::new(2).expect("stereo"),
            sample_rate: SampleRate::new(1_000).expect("rate"),
            total_duration: None,
            finished: false,
            sample_in_frame: 0,
            tracker: tracker.clone(),
        };
        // Empty channel: the callback gets immediate silence without blocking.
        assert_eq!(source.next(), Some(0.0));
        assert_eq!(source.next(), Some(0.0));
        assert_eq!(tracker.starved_frames(), 1);
        assert!((tracker.position_secs(0.5, 1_000) - 0.501).abs() < 1e-9);

        tx.send(vec![0.5, -0.5, 0.25, -0.25]).expect("send chunk");
        for expected in [0.5, -0.5, 0.25, -0.25] {
            assert_eq!(source.next(), Some(expected));
        }
        assert_eq!(tracker.starved_frames(), 1);
        assert!((tracker.position_secs(0.5, 1_000) - 0.503).abs() < 1e-9);
        assert_eq!(source.current_span_len(), None);

        drop(tx);
        assert_eq!(source.next(), None);
        assert_eq!(source.next(), None);
        assert_eq!(source.current_span_len(), Some(0));
    }

    #[test]
    fn buffered_source_maintains_deep_decode_ahead_cushion() {
        const {
            assert!(DECODE_BUFFER_CHUNKS > DECODE_PREBUFFER_CHUNKS);
        }
        let produced = Arc::new(AtomicU64::new(0));
        let source = CountingSource {
            remaining: 2_000_000,
            produced: Arc::clone(&produced),
        };
        let (mut buffered, _tracker) =
            BufferedSource::spawn(Box::new(source)).expect("spawn producer");
        let minimum_ahead = ((DECODE_PREBUFFER_CHUNKS + 4) * DECODE_CHUNK_FRAMES) as u64;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while produced.load(Ordering::Relaxed) < minimum_ahead
            && std::time::Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(
            produced.load(Ordering::Relaxed) >= minimum_ahead,
            "producer should keep decoding ahead of the initial prebuffer"
        );
        assert_eq!(buffered.next(), Some(0.25));
        drop(buffered);
    }

    #[test]
    fn buffered_source_prebuffers_and_stops_producer_when_dropped() {
        let dropped = Arc::new(AtomicBool::new(false));
        let source = FlagDropSource {
            remaining: 200_000,
            dropped: Arc::clone(&dropped),
        };
        let (mut buffered, tracker) =
            BufferedSource::spawn(Box::new(source)).expect("spawn producer");
        assert!(
            tracker.position_secs(0.0, 1_000) < 0.01,
            "prebuffering must not count as played frames"
        );
        assert_eq!(buffered.next(), Some(0.25));

        // Drop while the producer is blocked on the full bounded channel.
        drop(buffered);
        let mut stopped = false;
        for _ in 0..200 {
            if dropped.load(Ordering::SeqCst) {
                stopped = true;
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(stopped, "decode producer must exit and drop its source");
    }

    #[test]
    fn rodio_player_position_advances_for_buffered_source() {
        let source = NoDurationSource {
            samples: vec![1.0_f32; 4_000].into_iter(),
            channels: ChannelCount::new(1).expect("mono"),
            sample_rate: SampleRate::new(1_000).expect("rate"),
        };
        let (buffered, tracker) =
            BufferedSource::spawn(Box::new(source)).expect("spawn buffered source");
        let (player, mut queue_rx) = Player::new();
        player.append(buffered);
        for _ in 0..2_000 {
            assert_eq!(queue_rx.next(), Some(1.0));
        }
        let player_pos = player.get_pos().as_secs_f64();
        assert!(
            player_pos > 1.5,
            "rodio Player::get_pos should advance for BufferedSource, got {player_pos}"
        );
        let tracker_pos = tracker.position_secs(0.0, 1_000);
        assert!(
            (tracker_pos - 2.0).abs() < 0.01,
            "tracker should count pulled frames, got {tracker_pos}"
        );
        player.stop();
        for _ in 0..16 {
            let _ = queue_rx.next();
        }
        assert!(player.empty());
    }

    #[test]
    fn seek_components_reseek_wav_and_audio_player_seek_reuses_dummy_mixer() {
        let (_dir, wav_path) = write_temp("seek.wav", &wav_bytes());

        // Raw WAV decode seek lands in the second half and produces fewer samples.
        let mut raw = open_raw_source(&wav_path).expect("open wav");
        raw.try_seek(Duration::from_millis(50)).expect("wav seek");
        let after_seek: Vec<f32> = raw.collect();
        assert!(
            (390..=410).contains(&after_seek.len()),
            "expected ~400 samples after seeking halfway, got {}",
            after_seek.len()
        );
        let expected_first = ((400.0_f32 * 0.1).sin() * 8_000.0) / 32_768.0;
        let first = after_seek.first().copied().unwrap_or(0.0);
        assert!(
            (first - expected_first).abs() < 0.02,
            "first sample after seek {first} != expected {expected_first}"
        );

        // End-to-end AudioPlayer::seek against an in-memory dummy mixer (no output device).
        let (mixer, mut mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        player.set_volume(0.4).expect("set volume");
        let raw = open_raw_source(&wav_path).expect("open wav");
        let duration_secs = effective_duration_secs(raw.total_duration(), Some(0.2));
        let (buffered, tracker) =
            spawn_buffered_faded_source(raw, 0.1, 0.02, Some(0.2), 0.0).expect("buffer source");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.set_volume(0.4);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active lock");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer,
                spec: RawSourceSpec::from_path(&wav_path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs,
                measured_duration_secs: None,
                fade_in_secs: 0.1,
                fade_out_secs: 0.02,
                duration_hint_secs: Some(0.2),
                gain: 1.0,
                generation: 0,
                outgoing_hook: new_automation_hook(),
            }));
        }
        let initial = player.status();
        assert!(initial.playing);
        let initial_duration = initial.duration_secs.expect("wav duration");
        assert!(
            (initial_duration - 0.1).abs() < 0.005,
            "duration {initial_duration}"
        );
        assert_eq!(initial.xruns, 0);

        player.seek(0.05).expect("seek mid-track");
        let status = player.status();
        assert!(status.playing);
        assert!(!status.paused);
        assert_eq!(status.path, initial.path);
        assert_eq!(status.duration_secs, initial.duration_secs);
        assert!(
            (status.position_secs.unwrap_or(0.0) - 0.05).abs() < 0.002,
            "position right after seek: {status:?}"
        );
        {
            let guard = player.active.lock().expect("active lock");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("expected single active playback");
            };
            assert!((active.player.volume() - 0.4).abs() < 1e-6);
            assert_eq!(active.fade_in_secs, 0.1);
            assert_eq!(active.fade_out_secs, 0.02);
            assert_eq!(active.duration_hint_secs, Some(0.2));
            assert!((active.base_secs - 0.05).abs() < 1e-9);
        }

        // Pull a slice of mixer output (200 source frames through the channel/rate adapter),
        // leaving part of the seeked tail still queued.
        let mut peak = 0.0_f32;
        for _ in 0..400 {
            if let Some(sample) = mixer_source.next() {
                peak = peak.max(sample.abs());
            }
        }
        assert!(
            peak > 0.01,
            "expected audible samples after seek, peak {peak}"
        );
        let advanced = player.status();
        assert!(
            advanced.playing,
            "seeked track should still be playing: {advanced:?}"
        );
        let position = advanced.position_secs.unwrap_or(0.0);
        assert!(
            position > 0.06 && position < initial_duration,
            "position should advance after seek: {position}"
        );

        player.pause();
        assert!(player.status().paused);
        player.seek(0.02).expect("seek while paused");
        let paused_status = player.status();
        assert!(paused_status.paused, "seek must preserve paused state");
        assert_eq!(paused_status.path, initial.path);
        assert!(
            (paused_status.position_secs.unwrap_or(0.0) - 0.02).abs() < 0.002,
            "paused seek position: {paused_status:?}"
        );
        {
            let guard = player.active.lock().expect("active lock");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("expected single active playback");
            };
            assert!((active.player.volume() - 0.4).abs() < 1e-6);
            assert!(active.player.is_paused());
        }
        assert!(matches!(
            player.seek(f64::NAN),
            Err(AudioError::SeekFailed(_))
        ));
        player
            .seek(-5.0)
            .expect("negative position clamps to start");
        assert!(player.status().paused);
        player
            .seek(99.0)
            .expect("past-end position clamps to duration");
        let end_status = player.status();
        assert!(
            (end_status.position_secs.unwrap_or(0.0) - initial_duration).abs() < 0.002,
            "clamped seek position: {end_status:?}"
        );
        player.stop_immediate();
        assert_eq!(player.xrun_count(), 0);
    }

    #[test]
    fn automation_deck_source_applies_dynamic_outgoing_hook_and_stops_at_end() {
        let source = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![1.0_f32; 5_000],
        );
        let hook = new_automation_hook();
        let decision = TransitionDecision {
            style: TransitionStyle::FadeOutIn,
            outgoing_start_secs: 1.0,
            outgoing_end_secs: 2.0,
            incoming_play_at_secs: 2.0,
            incoming_start_secs: 0.0,
            overlap_secs: 0.0,
            fade_in_secs: 1.0,
            fade_out_secs: 1.0,
            crossfade_bars: None,
            effects: Vec::new(),
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        *hook.lock().expect("hook") =
            AutomationHookValue::Active(TransitionAutomation::new(&decision));
        let mut deck = AutomationDeckSource::new(Box::new(source), 0.0, None, 0.0, hook, 1.0);
        let samples: Vec<f32> = std::iter::from_fn(|| deck.next()).collect();
        assert_eq!(samples.len(), 2_000, "outgoing stops at outgoing_end");
        assert!(samples[500].abs() > 0.99, "pre-fade gain stays unity");
        assert!(
            samples[1_500] > 0.2 && samples[1_500] < 0.8,
            "mid fade sample {}",
            samples[1_500]
        );
        assert!(samples[1_999].abs() < 0.05, "tail approaches silence");
    }

    #[test]
    fn tail_transition_attaches_to_playing_single_and_promotes_incoming() {
        let outgoing_bytes = wav_bytes_with(32_000, 0.8, 0.05);
        let incoming_bytes = wav_bytes_with(32_000, 0.7, 0.07);
        let (_out_dir, outgoing_path) = write_temp("outgoing.wav", &outgoing_bytes);
        let (_in_dir, incoming_path) = write_temp("incoming.wav", &incoming_bytes);
        let (mixer, mut mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let hook = new_automation_hook();
        let raw = open_raw_source(&outgoing_path).expect("open outgoing");
        let automated = AutomationDeckSource::new(raw, 0.0, None, 0.0, hook.clone(), 1.0);
        let faded = TailFadeSource::with_fades(Box::new(automated), 0.0, 0.0, Some(4.0), 0.0);
        let (buffered, tracker) = BufferedSource::spawn(Box::new(faded)).expect("buffer outgoing");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer: mixer.clone(),
                spec: RawSourceSpec::from_path(&outgoing_path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: Some(4.0),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: Some(4.0),
                gain: 1.0,
                generation: 0,
                outgoing_hook: hook,
            }));
        }
        let decision = TransitionDecision {
            style: TransitionStyle::CrossfadeBarAligned,
            outgoing_start_secs: 2.0,
            outgoing_end_secs: 3.0,
            incoming_play_at_secs: 2.0,
            incoming_start_secs: 0.5,
            overlap_secs: 1.0,
            fade_in_secs: 1.0,
            fade_out_secs: 1.0,
            crossfade_bars: Some(1),
            effects: Vec::new(),
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        player
            .start_tail_transition(&incoming_path, &decision)
            .expect("attach tail transition");
        let initial = player.transition_status().expect("transition status");
        assert_eq!(initial.phase, TransitionPhase::OutgoingOnly);
        assert_eq!(initial.incoming_path, incoming_path.display().to_string());

        let mut pulled = 0_usize;
        let mut saw_overlap = false;
        let mut saw_incoming_only = false;
        for _ in 0..500_000 {
            let _ = mixer_source.next();
            pulled += 1;
            if pulled.is_multiple_of(2_000) {
                if let Some(status) = player.transition_status() {
                    if status.phase == TransitionPhase::Overlapping {
                        saw_overlap = true;
                    }
                    if status.phase == TransitionPhase::IncomingOnly {
                        saw_incoming_only = true;
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
        assert!(saw_overlap, "crossfade should expose an overlapping phase");
        assert!(
            saw_incoming_only,
            "outgoing should finish while incoming continues"
        );
        let transition = player.transition_status().expect("transition");
        assert!(
            transition.incoming_position_secs.unwrap_or(0.0) >= 0.5,
            "incoming cue applied: {transition:?}"
        );
        player
            .promote_incoming_to_single()
            .expect("promote incoming");
        assert!(player.transition_status().is_none());
        let status = player.status();
        assert!(status.playing);
        assert_eq!(
            status.path.as_deref(),
            Some(incoming_path.display().to_string().as_str())
        );
        assert_eq!(status.duration_secs, Some(4.0));
        assert!(status.position_secs.unwrap_or(0.0) >= 0.5);

        // Chained handoff: the promoted incoming track can immediately receive its own tail
        // transition without restarting playback.
        let third_bytes = wav_bytes_with(32_000, 0.6, 0.09);
        let (_third_dir, third_path) = write_temp("third.wav", &third_bytes);
        let chained = TransitionDecision {
            style: TransitionStyle::FadeOutIn,
            outgoing_start_secs: 2.5,
            outgoing_end_secs: 3.5,
            incoming_play_at_secs: 3.5,
            incoming_start_secs: 0.0,
            overlap_secs: 0.0,
            fade_in_secs: 1.0,
            fade_out_secs: 1.0,
            crossfade_bars: None,
            effects: Vec::new(),
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        player
            .start_tail_transition(&third_path, &chained)
            .expect("attach chained tail transition");
        let chained_status = player.transition_status().expect("chained transition");
        assert_eq!(
            chained_status.incoming_path,
            third_path.display().to_string()
        );
        assert_eq!(chained_status.phase, TransitionPhase::OutgoingOnly);
        player.stop_immediate();
    }

    #[allow(clippy::type_complexity)]
    fn build_transition_player(
        outgoing_path: &Path,
        incoming_path: &Path,
        flags: TransitionFlags,
        outgoing_hook: AutomationHook,
        incoming_hook: AutomationHook,
        outgoing_gain: f32,
        incoming_gain: f32,
    ) -> (
        AudioPlayer,
        Arc<Player>,
        Arc<Player>,
        rodio::mixer::MixerSource,
        Arc<dyn Fn() -> bool + Send + Sync>,
    ) {
        let (mixer, mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let outgoing_player = Arc::new(Player::connect_new(&mixer));
        outgoing_player.append(rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.1_f32; 4_000],
        ));
        let incoming_player = Arc::new(Player::connect_new(&mixer));
        incoming_player.append(rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.1_f32; 4_000],
        ));
        let flags_handle = flags.clone();
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let scheduler = thread::spawn(move || {
            let _ = cancel_rx.recv();
        });
        let decision = transition_decision();
        let automation = TransitionAutomation::new(&decision);
        let player = AudioPlayer::new();
        {
            let mut guard = player.active.lock().expect("active lock");
            *guard = Some(Active::Transition(TransitionActive {
                outgoing_player: Arc::clone(&outgoing_player),
                incoming_player: Arc::clone(&incoming_player),
                mixer,
                outgoing_path: outgoing_path.to_path_buf(),
                incoming_path: incoming_path.to_path_buf(),
                outgoing_duration_secs: Some(4.0),
                incoming_duration_secs: Some(4.0),
                outgoing_tracker: PlaybackTracker::new(),
                incoming_tracker: PlaybackTracker::new(),
                outgoing_base_secs: 0.0,
                incoming_base_secs: 0.0,
                outgoing_sample_rate: 48_000,
                incoming_sample_rate: 48_000,
                outgoing_gain,
                incoming_gain,
                outgoing_hook: Some(outgoing_hook),
                incoming_hook: Some(incoming_hook),
                automation,
                flags,
                cancel_tx,
                _scheduler: scheduler,
            }));
        }
        let flag_check = Arc::new({
            let flags_handle = flags_handle.clone();
            move || flags_handle.cancelled.load(Ordering::SeqCst)
        });
        (
            player,
            outgoing_player,
            incoming_player,
            mixer_source,
            flag_check,
        )
    }

    #[test]
    fn seek_during_overlapping_transition_interrupts_mix_and_targets_outgoing() {
        let outgoing_bytes = wav_bytes_with(32_000, 0.8, 0.05);
        let incoming_bytes = wav_bytes_with(32_000, 0.7, 0.07);
        let (_out_dir, outgoing_path) = write_temp("overlap-outgoing.wav", &outgoing_bytes);
        let (_in_dir, incoming_path) = write_temp("overlap-incoming.wav", &incoming_bytes);
        let flags = TransitionFlags::new();
        flags.incoming_started.store(true, Ordering::SeqCst);
        let hook = new_automation_hook();
        *hook.lock().expect("hook") =
            AutomationHookValue::Active(TransitionAutomation::new(&transition_decision()));
        let incoming_hook = new_automation_hook();
        let (player, _outgoing_player, incoming_player, mut mixer_source, is_cancelled) =
            build_transition_player(
                &outgoing_path,
                &incoming_path,
                flags,
                hook.clone(),
                incoming_hook.clone(),
                1.5,
                2.0,
            );
        let before = player.status();
        assert!(
            before.seekable,
            "overlapping transition should be seekable: {before:?}"
        );
        assert_eq!(
            player.transition_status().expect("transition").phase,
            TransitionPhase::Overlapping
        );

        let outcome = player.seek_detailed(2.25).expect("seek during overlap");
        assert_eq!(
            outcome,
            SeekOutcome::Applied {
                origin: SeekOrigin::TransitionOutgoing,
                path: outgoing_path.clone(),
            }
        );
        assert!(is_cancelled(), "transition scheduler should be cancelled");
        assert!(matches!(
            (*hook.lock().expect("hook")).clone(),
            AutomationHookValue::Disabled
        ));
        assert!(player.transition_status().is_none());
        let after = player.status();
        assert!(after.playing);
        assert!(after.seekable);
        assert_eq!(
            after.path.as_deref(),
            Some(outgoing_path.display().to_string().as_str())
        );
        assert!((after.duration_secs.unwrap_or(0.0) - 4.0).abs() < 0.01);
        assert!(
            (after.position_secs.unwrap_or(0.0) - 2.25).abs() < 0.002,
            "seek should target outgoing timeline: {after:?}"
        );
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected after overlap seek");
            };
            assert_eq!(active.gain, 1.5);
            assert!((active.base_secs - 2.25).abs() < 1e-9);
        }
        let mut incoming_drained = false;
        for _ in 0..100_000 {
            let _ = mixer_source.next();
            if incoming_player.empty() {
                incoming_drained = true;
                break;
            }
        }
        assert!(
            incoming_drained,
            "incoming deck must stop and empty its queue after overlapping seek"
        );
        player.stop_immediate();
    }

    #[test]
    fn seek_during_incoming_only_transition_promotes_incoming_and_seeks() {
        let outgoing_bytes = wav_bytes_with(32_000, 0.8, 0.05);
        let incoming_bytes = wav_bytes_with(32_000, 0.7, 0.07);
        let (_out_dir, outgoing_path) = write_temp("incoming-seek-out.wav", &outgoing_bytes);
        let (_in_dir, incoming_path) = write_temp("incoming-seek-in.wav", &incoming_bytes);
        let flags = TransitionFlags::new();
        flags.incoming_started.store(true, Ordering::SeqCst);
        flags.paused.store(true, Ordering::SeqCst);
        let hook = new_automation_hook();
        let incoming_hook = new_automation_hook();
        let decision = transition_decision();
        let automation = TransitionAutomation::new(&decision);
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let outgoing_player = Arc::new(Player::connect_new(&mixer));
        let incoming_player = Arc::new(Player::connect_new(&mixer));
        incoming_player.append(rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.1_f32; 8_000],
        ));
        incoming_player.pause();
        let flags_handle = flags.clone();
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let scheduler = thread::spawn(move || {
            let _ = cancel_rx.recv();
        });
        let player = AudioPlayer::new();
        {
            let mut guard = player.active.lock().expect("active lock");
            *guard = Some(Active::Transition(TransitionActive {
                outgoing_player,
                incoming_player: Arc::clone(&incoming_player),
                mixer,
                outgoing_path: outgoing_path.clone(),
                incoming_path: incoming_path.clone(),
                outgoing_duration_secs: Some(4.0),
                incoming_duration_secs: Some(4.0),
                outgoing_tracker: PlaybackTracker::new(),
                incoming_tracker: PlaybackTracker::new(),
                outgoing_base_secs: 0.0,
                incoming_base_secs: 0.5,
                outgoing_sample_rate: 48_000,
                incoming_sample_rate: 48_000,
                outgoing_gain: 1.0,
                incoming_gain: 2.0,
                outgoing_hook: Some(hook),
                incoming_hook: Some(incoming_hook.clone()),
                automation,
                flags,
                cancel_tx,
                _scheduler: scheduler,
            }));
        }
        let before = player.status();
        assert!(
            before.seekable,
            "incoming-only transition should be seekable: {before:?}"
        );
        assert_eq!(
            player.transition_status().expect("transition").phase,
            TransitionPhase::IncomingOnly
        );
        assert_eq!(
            before.path.as_deref(),
            Some(incoming_path.display().to_string().as_str())
        );

        let outcome = player
            .seek_detailed(2.5)
            .expect("seek during incoming-only");
        assert_eq!(
            outcome,
            SeekOutcome::Applied {
                origin: SeekOrigin::TransitionIncoming,
                path: incoming_path.clone(),
            }
        );
        assert!(flags_handle.cancelled.load(Ordering::SeqCst));
        assert!(matches!(
            (*incoming_hook.lock().expect("hook")).clone(),
            AutomationHookValue::Disabled
        ));
        assert!(player.transition_status().is_none());
        let after = player.status();
        assert!(after.playing);
        assert!(after.paused);
        assert!(after.seekable);
        assert_eq!(
            after.path.as_deref(),
            Some(incoming_path.display().to_string().as_str())
        );
        assert!((after.duration_secs.unwrap_or(0.0) - 4.0).abs() < 0.01);
        assert!(
            (after.position_secs.unwrap_or(0.0) - 2.5).abs() < 0.002,
            "seek should land on incoming absolute timeline: {after:?}"
        );
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected after incoming seek");
            };
            assert_eq!(active.gain, 2.0);
            assert!((active.base_secs - 2.5).abs() < 1e-9);
            assert!(active.player.is_paused());
        }
        player.stop_immediate();
    }

    #[test]
    fn seek_during_finished_transition_is_rejected() {
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let decision = transition_decision();
        let automation = TransitionAutomation::new(&decision);
        let flags = TransitionFlags::new();
        flags.finished.store(true, Ordering::SeqCst);
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let scheduler = thread::spawn(move || {
            let _ = cancel_rx.recv();
        });
        let outgoing_player = Player::connect_new(&mixer);
        let incoming_player = Player::connect_new(&mixer);
        let player = AudioPlayer::new();
        {
            let mut guard = player.active.lock().expect("active lock");
            *guard = Some(Active::Transition(TransitionActive {
                outgoing_player: Arc::new(outgoing_player),
                incoming_player: Arc::new(incoming_player),
                mixer,
                outgoing_path: PathBuf::from("outgoing.webm"),
                incoming_path: PathBuf::from("incoming.webm"),
                outgoing_duration_secs: Some(2.5),
                incoming_duration_secs: Some(3.0),
                outgoing_tracker: PlaybackTracker::new(),
                incoming_tracker: PlaybackTracker::new(),
                outgoing_base_secs: 0.0,
                incoming_base_secs: 0.0,
                outgoing_sample_rate: 48_000,
                incoming_sample_rate: 48_000,
                outgoing_gain: 1.0,
                incoming_gain: 1.0,
                outgoing_hook: None,
                incoming_hook: None,
                automation,
                flags,
                cancel_tx,
                _scheduler: scheduler,
            }));
        }
        let status = player.status();
        assert!(
            !status.seekable,
            "finished transition must not be seekable: {status:?}"
        );
        assert_eq!(
            player.transition_status().expect("transition").phase,
            TransitionPhase::Finished
        );
        let error = player
            .seek(1.0)
            .expect_err("seek during finished transition must fail");
        assert!(
            matches!(error, AudioError::SeekFailed(ref message) if message == "no active track to seek"),
            "unexpected error: {error}"
        );
        player.stop_immediate();
        assert!(!player.status().playing);
    }

    #[test]
    fn seek_latest_wins_cancels_previous_preparation() {
        let bytes = wav_bytes();
        let (_dir, wav_path) = write_temp("latest-seek.wav", &bytes);
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let raw = open_raw_source(&wav_path).expect("open wav");
        let (buffered, tracker) =
            spawn_buffered_faded_source(raw, 0.0, 0.0, None, 0.0).expect("buffer");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer,
                spec: RawSourceSpec::from_path(&wav_path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: Some(0.1),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: Some(0.1),
                gain: 1.0,
                generation: 0,
                outgoing_hook: new_automation_hook(),
            }));
        }
        player.seek_prepare_started.store(false, Ordering::SeqCst);
        player.seek_prepare_delay_ms.store(300, Ordering::SeqCst);
        let first_player = player.clone();
        let first = thread::spawn(move || first_player.seek(0.02));
        let wait_start = std::time::Instant::now();
        while !player.seek_prepare_started.load(Ordering::SeqCst) {
            assert!(
                wait_start.elapsed() < Duration::from_secs(2),
                "first seek did not start preparing"
            );
            thread::yield_now();
        }
        let second_player = player.clone();
        let second = thread::spawn(move || second_player.seek(0.08));
        let first_result = first.join().expect("first seek thread");
        assert!(
            matches!(
                first_result,
                Err(AudioError::SeekFailed(ref message)) if message == "seek cancelled"
            ),
            "superseded seek should be cancelled: {first_result:?}"
        );
        let second_result = second.join().expect("second seek thread");
        assert!(
            second_result.is_ok(),
            "latest seek should succeed: {second_result:?}"
        );
        let status = player.status();
        assert!(
            (status.position_secs.unwrap_or(0.0) - 0.08).abs() < 0.002,
            "latest seek target should win: {status:?}"
        );
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected");
            };
            assert!((active.base_secs - 0.08).abs() < 1e-9);
        }
        player.stop_immediate();
    }

    #[test]
    fn cancel_seek_aborts_preparation_and_keeps_current_playback() {
        let bytes = wav_bytes();
        let (_dir, wav_path) = write_temp("cancel-seek.wav", &bytes);
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let raw = open_raw_source(&wav_path).expect("open wav");
        let (buffered, tracker) =
            spawn_buffered_faded_source(raw, 0.0, 0.0, None, 0.0).expect("buffer");
        let sample_rate = buffered.sample_rate().get();
        let rodio_player = Player::connect_new(&mixer);
        rodio_player.append(buffered);
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(rodio_player),
                mixer,
                spec: RawSourceSpec::from_path(&wav_path),
                tracker,
                sample_rate,
                base_secs: 0.0,
                duration_secs: Some(0.1),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 0.0,
                duration_hint_secs: Some(0.1),
                gain: 1.0,
                generation: 0,
                outgoing_hook: new_automation_hook(),
            }));
        }
        player.seek_prepare_started.store(false, Ordering::SeqCst);
        player.seek_prepare_delay_ms.store(300, Ordering::SeqCst);
        let seek_player = player.clone();
        let seeker = thread::spawn(move || seek_player.seek(0.05));
        let wait_start = std::time::Instant::now();
        while !player.seek_prepare_started.load(Ordering::SeqCst) {
            assert!(
                wait_start.elapsed() < Duration::from_secs(2),
                "seek did not start preparing"
            );
            thread::yield_now();
        }
        player.cancel_seek();
        let result = seeker.join().expect("seek thread");
        assert!(
            matches!(
                result,
                Err(AudioError::SeekFailed(ref message)) if message == "seek cancelled"
            ),
            "cancelled seek should fail cleanly: {result:?}"
        );
        let status = player.status();
        assert!(status.playing);
        assert!(
            status.position_secs.unwrap_or(0.0) < 0.01,
            "cancelled seek must not move playback: {status:?}"
        );
        {
            let guard = player.active.lock().expect("active");
            let Some(Active::Single(active)) = guard.as_ref() else {
                panic!("single active expected");
            };
            assert!(active.base_secs.abs() < 1e-9);
        }
        player.seek_prepare_delay_ms.store(0, Ordering::SeqCst);
        player.seek(0.03).expect("seek after cancel should work");
        assert!(
            (player.status().position_secs.unwrap_or(0.0) - 0.03).abs() < 0.002,
            "seek after cancel should land on target"
        );
        player.stop_immediate();
    }

    #[test]
    #[ignore = "requires PARTY_OPUS_SEEK_FIXTURE pointing to a long WebM/Opus file"]
    fn long_opus_audio_player_seek_is_fast() {
        let path = std::path::PathBuf::from(
            std::env::var("PARTY_OPUS_SEEK_FIXTURE").expect("set PARTY_OPUS_SEEK_FIXTURE"),
        );
        let (mixer, _mixer_source) = rodio::mixer::mixer(
            ChannelCount::new(2).expect("stereo"),
            SampleRate::new(48_000).expect("rate"),
        );
        let player = AudioPlayer::new();
        let placeholder = Player::connect_new(&mixer);
        placeholder.append(rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.0_f32; 1_000],
        ));
        {
            let mut guard = player.active.lock().expect("active");
            *guard = Some(Active::Single(SingleActive {
                player: Arc::new(placeholder),
                mixer,
                spec: RawSourceSpec::from_path(&path),
                tracker: PlaybackTracker::new(),
                sample_rate: 48_000,
                base_secs: 0.0,
                duration_secs: Some(238.0),
                measured_duration_secs: None,
                fade_in_secs: 0.0,
                fade_out_secs: 2.0,
                duration_hint_secs: Some(238.0),
                gain: 1.0,
                generation: 0,
                outgoing_hook: new_automation_hook(),
            }));
        }
        for target in [60.0_f64, 150.0, 220.0] {
            let started = std::time::Instant::now();
            let outcome = player
                .seek_detailed(target)
                .unwrap_or_else(|error| panic!("seek to {target}s failed: {error}"));
            let elapsed = started.elapsed();
            assert!(
                elapsed < Duration::from_secs(2),
                "AudioPlayer seek to {target}s took {elapsed:?} (expected < 2s)"
            );
            assert!(matches!(
                outcome,
                SeekOutcome::Applied {
                    origin: SeekOrigin::Single,
                    ..
                }
            ));
            let status = player.status();
            assert!(
                (status.position_secs.unwrap_or(0.0) - target).abs() < 0.01,
                "seek to {target}s landed at {status:?}"
            );
        }
        player.stop_immediate();
    }

    #[test]
    fn buffered_source_cancel_stops_producer_before_prebuffer() {
        let dropped = Arc::new(AtomicBool::new(false));
        let source = FlagDropSource {
            remaining: 10_000_000,
            dropped: Arc::clone(&dropped),
        };
        let cancel = Arc::new(AtomicBool::new(true));
        let (_buffered, _tracker) =
            BufferedSource::spawn_cancellable(Box::new(source), Some(Arc::clone(&cancel)))
                .expect("spawn cancellable producer");
        let mut stopped = false;
        for _ in 0..200 {
            if dropped.load(Ordering::SeqCst) {
                stopped = true;
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(stopped, "cancelled producer must drop its source promptly");
    }

    #[test]
    fn waveform_from_wav_is_normalized_clamped_and_deterministic() {
        let (_dir, path) = write_temp("wave.wav", &wav_bytes());
        let first = compute_waveform(&path, 32).expect("waveform wav");
        let second = compute_waveform(&path, 32).expect("waveform wav repeat");
        let analysis = analyze_waveform_with_duration(&path, 32, None).expect("waveform analysis");
        assert!(
            (analysis.duration_secs - 0.1).abs() < 0.005,
            "decoded wav duration: {}",
            analysis.duration_secs
        );
        assert_eq!(analysis.peaks, first);
        assert_eq!(first, second, "waveform must be deterministic");
        assert_eq!(first.len(), 32);
        assert!(first.iter().all(|peak| peak.is_finite()));
        assert!(first.iter().all(|peak| (0.0..=1.0).contains(peak)));
        let max_peak = first.iter().copied().fold(0.0_f32, f32::max);
        assert!((max_peak - 1.0).abs() < 1e-6, "max peak {max_peak}");
        assert!(first.iter().any(|peak| *peak > 0.1));

        let clamped_low = compute_waveform(&path, 1).expect("low bins clamp");
        assert_eq!(clamped_low.len(), 16);
        let clamped_high = compute_waveform(&path, 10_000).expect("high bins clamp");
        assert_eq!(clamped_high.len(), 512);

        let (_silent_dir, silent_path) = write_temp("silent.wav", &wav_bytes_with(100, 0.0, 0.1));
        let silent = compute_waveform(&silent_path, 24).expect("silent waveform");
        assert_eq!(silent.len(), 24);
        assert!(silent.iter().all(|peak| *peak == 0.0));

        let (_short_dir, short_path) = write_temp("short.wav", &wav_bytes_with(4, 8_000.0, 0.5));
        let short = compute_waveform(&short_path, 64).expect("short waveform");
        assert_eq!(short.len(), 64);
        assert!(short.iter().all(|peak| (0.0..=1.0).contains(peak)));
        assert!(short.iter().any(|peak| *peak > 0.0));
        assert!(
            compute_waveform(&fixture_path("missing.wav"), 32).is_err(),
            "missing file must error"
        );
    }

    #[test]
    fn waveform_from_source_handles_empty_short_and_unknown_duration() {
        let mut empty = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            Vec::<f32>::new(),
        );
        let peaks = compute_waveform_from_source(&mut empty, 32);
        assert_eq!(peaks.len(), 32);
        assert!(peaks.iter().all(|peak| *peak == 0.0));

        let mut short = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).expect("mono"),
            SampleRate::new(1_000).expect("rate"),
            vec![0.5_f32, -1.0, 0.25],
        );
        let peaks = compute_waveform_from_source(&mut short, 64);
        assert_eq!(peaks.len(), 64);
        assert!(peaks.iter().all(|peak| (0.0..=1.0).contains(peak)));
        let max_peak = peaks.iter().copied().fold(0.0_f32, f32::max);
        assert!((max_peak - 1.0).abs() < 1e-6);

        let samples: Vec<f32> = (0..10_000)
            .map(|index| ((index as f32) * 0.05).sin() * if index < 5_000 { 0.25 } else { 0.75 })
            .collect();
        let mut first_source = NoDurationSource {
            samples: samples.clone().into_iter(),
            channels: ChannelCount::new(1).expect("mono"),
            sample_rate: SampleRate::new(1_000).expect("rate"),
        };
        let first = compute_waveform_from_source(&mut first_source, 40);
        let mut second_source = NoDurationSource {
            samples: samples.into_iter(),
            channels: ChannelCount::new(1).expect("mono"),
            sample_rate: SampleRate::new(1_000).expect("rate"),
        };
        let second = compute_waveform_from_source(&mut second_source, 40);
        assert_eq!(
            first, second,
            "unknown-duration waveform must be deterministic"
        );
        assert_eq!(first.len(), 40);
        assert!(first.iter().all(|peak| (0.0..=1.0).contains(peak)));
        let max_peak = first.iter().copied().fold(0.0_f32, f32::max);
        assert!((max_peak - 1.0).abs() < 1e-6);
        assert!(first.iter().filter(|peak| **peak > 0.1).count() >= 10);
    }

    #[test]
    fn waveform_preserves_time_order_on_long_unknown_duration_streams() {
        let samples: Vec<f32> = (0..120_000)
            .map(|index| {
                let amplitude = if index < 60_000 { 0.2 } else { 0.8 };
                (index as f32 * 0.11).sin() * amplitude
            })
            .collect();
        let mut source = NoDurationSource {
            samples: samples.into_iter(),
            channels: ChannelCount::new(1).expect("mono"),
            sample_rate: SampleRate::new(1_000).expect("rate"),
        };
        let analysis = analyze_waveform_from_source_with_duration(&mut source, 40, Some(120.0));
        assert!(
            (analysis.duration_secs - 120.0).abs() < 0.5,
            "decoded duration fallback should be measured from frames: {}",
            analysis.duration_secs
        );
        let peaks = analysis.peaks;
        assert_eq!(peaks.len(), 40);
        let left = peaks[..20].iter().sum::<f32>() / 20.0;
        let right = peaks[20..].iter().sum::<f32>() / 20.0;
        assert!(
            right > left + 0.15,
            "later louder section must stay louder (left={left:.3}, right={right:.3}): {peaks:?}"
        );
        assert!(
            peaks[..20].iter().all(|peak| *peak > 0.2),
            "quiet half should remain visible: {peaks:?}"
        );
        let max_peak = peaks.iter().copied().fold(0.0_f32, f32::max);
        assert!((max_peak - 1.0).abs() < 1e-6);
    }

    #[test]
    fn waveform_from_opus_fixture_is_normalized_and_deterministic() {
        for fixture in ["opus_stereo_tone.webm", "opus_mono_tone.opus"] {
            let path = fixture_path(fixture);
            let first = compute_waveform(&path, 48).expect("opus waveform");
            let second = compute_waveform(&path, 48).expect("opus waveform repeat");
            assert_eq!(first, second, "{fixture} waveform must be deterministic");
            assert_eq!(first.len(), 48);
            assert!(
                first
                    .iter()
                    .all(|peak| peak.is_finite() && (0.0..=1.0).contains(peak)),
                "{fixture} peaks out of range: {first:?}"
            );
            let max_peak = first.iter().copied().fold(0.0_f32, f32::max);
            assert!(
                (max_peak - 1.0).abs() < 1e-6,
                "{fixture} max peak {max_peak}"
            );
            assert!(
                first.iter().any(|peak| *peak > 0.1),
                "{fixture} should contain audible peaks"
            );
        }
    }
}
