//! Real audio output backend using `rodio` 0.23 (cpal).
//!
//! This module is compiled only when the `rodio` feature is enabled. [`AudioPlayer`] owns a
//! single output device lazily and supports:
//!
//! - single-track playback of any file rodio decodes (AAC/M4A, MP3, FLAC, WAV, Ogg Vorbis) plus
//!   WebM/Matroska and Ogg Opus through the pure-Rust decoder in [`crate::opus`];
//! - Auto-DJ transition playback between two local files driven by a
//!   `party_core::autodj::TransitionDecision` (two rodio [`Player`]s on the same device mixer, with
//!   sample-clock gain envelopes and biquad automation supplied by [`crate::automation`]).
//!
//! ## Transition timing model and limits
//!
//! Each deck is wrapped in a custom [`rodio::Source`] that applies the pure
//! [`crate::automation::DeckProcessor`] per frame, so gain envelopes and bass-swap/filter-sweep
//! processing are sample-accurate on that deck's own rendered sample clock. Two decks run on two
//! rodio players on the same mixer. A lightweight scheduler thread starts the incoming deck when
//! the outgoing player's rendered position reaches `incoming_play_at_secs`; rodio updates that
//! position every 5 ms via its periodic access hook, so cross-deck start alignment has
//! millisecond-scale jitter (typically within one rodio control period plus output buffer
//! latency) rather than sample accuracy. `incoming_start_secs` is applied as an accurate seek of
//! the incoming source before it is queued. For the incoming deck, Opus seeks are implemented by
//! reopening and decoding forward to the cue (exact, but proportional to the cue position); other
//! formats use rodio's built-in seeking. A future shared render core can schedule both decks from
//! one sample clock without changing the automation model.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::{
    ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source,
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

    /// Filesystem error opening the file.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Internal state lock was poisoned.
    #[error("playback state is unavailable")]
    StatePoisoned,
}

impl AudioError {
    fn decode(path: &Path, message: impl std::fmt::Display) -> Self {
        Self::Decode {
            path: path.display().to_string(),
            message: message.to_string(),
        }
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
    /// Current output volume (`0.0..=1.0`).
    pub volume: f32,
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
/// sample rate and channel count to the output device. Seeking reopens the file and decodes forward
/// to the requested position so it is sample-exact at the cost of time proportional to the target.
struct OpusSource {
    path: PathBuf,
    decoder: OpusFileDecoder,
    channels: ChannelCount,
    sample_rate: SampleRate,
    total_duration: Option<Duration>,
    chunk_pos: usize,
    chunk_len: usize,
    exhausted: bool,
}

impl OpusSource {
    fn open(path: &Path) -> Result<Self, OpusDecodeError> {
        let decoder = OpusFileDecoder::open(path)?;
        let channels = ChannelCount::new(decoder.channels())
            .ok_or_else(|| OpusDecodeError::Corrupt("Opus stream has zero channels".to_owned()))?;
        let sample_rate = SampleRate::new(OPUS_SAMPLE_RATE_HZ).ok_or_else(|| {
            OpusDecodeError::Unsupported("invalid Opus output sample rate".to_owned())
        })?;
        let total_duration = decoder.total_duration();
        let mut source = Self {
            path: path.to_path_buf(),
            decoder,
            channels,
            sample_rate,
            total_duration,
            chunk_pos: 0,
            chunk_len: 0,
            exhausted: false,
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
        let channels = usize::from(self.channels.get());
        let target_secs = pos.as_secs_f64();
        let target_frames = (target_secs * f64::from(OPUS_SAMPLE_RATE_HZ))
            .round()
            .max(0.0) as u64;
        let mut fresh =
            OpusFileDecoder::open(&self.path).map_err(|error| SeekError::Other(Arc::new(error)))?;
        let mut remaining = target_frames;
        let mut chunk_pos = 0_usize;
        let mut chunk_len = 0_usize;
        let mut exhausted = false;
        loop {
            let chunk = match fresh.next_chunk() {
                Ok(Some(chunk)) => chunk,
                Ok(None) => {
                    exhausted = true;
                    break;
                }
                Err(error) => return Err(SeekError::Other(Arc::new(error))),
            };
            let chunk_frames = chunk.len() / channels.max(1);
            if chunk_frames == 0 {
                continue;
            }
            if remaining >= chunk_frames as u64 {
                remaining -= chunk_frames as u64;
            } else {
                chunk_pos = (remaining as usize) * channels;
                chunk_len = chunk.len();
                break;
            }
        }
        self.decoder = fresh;
        self.chunk_pos = chunk_pos;
        self.chunk_len = chunk_len;
        self.exhausted = exhausted || chunk_len == 0;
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

/// Wraps a source and linearly fades out the last `fade_out_secs` of its known duration.
struct TailFadeSource {
    inner: Box<dyn Source<Item = f32> + Send>,
    channels: usize,
    sample_rate: u32,
    total_frames: Option<u64>,
    fade_out_frames: u64,
    elapsed_frames: u64,
    sample_in_frame: usize,
    current_gain: f32,
}

impl TailFadeSource {
    fn new(
        inner: Box<dyn Source<Item = f32> + Send>,
        fade_out_secs: f64,
        duration_hint_secs: Option<f64>,
    ) -> Self {
        let channels = usize::from(inner.channels().get()).max(1);
        let sample_rate = inner.sample_rate().get();
        let fade_out = if fade_out_secs.is_finite() && fade_out_secs > 0.0 {
            fade_out_secs
        } else {
            0.0
        };
        let duration_secs = inner
            .total_duration()
            .map(|duration| duration.as_secs_f64())
            .or_else(|| duration_hint_secs.filter(|seconds| seconds.is_finite() && *seconds > 0.0));
        let total_frames =
            duration_secs.map(|seconds| (seconds * f64::from(sample_rate)).round() as u64);
        let fade_out_frames = (fade_out * f64::from(sample_rate)).round() as u64;
        Self {
            inner,
            channels,
            sample_rate,
            total_frames,
            fade_out_frames,
            elapsed_frames: 0,
            sample_in_frame: 0,
            current_gain: 1.0,
        }
    }

    fn gain_at_frame(&self, frame: u64) -> f32 {
        if self.fade_out_frames == 0 {
            return 1.0;
        }
        let Some(total) = self.total_frames else {
            return 1.0;
        };
        let fade_start = total.saturating_sub(self.fade_out_frames);
        if frame < fade_start {
            return 1.0;
        }
        let remaining = total.saturating_sub(frame);
        (remaining as f32 / self.fade_out_frames as f32).clamp(0.0, 1.0)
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

/// Opens a local file as a rodio-compatible PCM f32 source.
///
/// WebM/Matroska/Ogg Opus streams are decoded by the pure-Rust Opus pipeline; everything else
/// (AAC/M4A, MP3, FLAC, WAV, Ogg Vorbis) falls back to rodio's built-in decoder. Non-Opus Ogg
/// files transparently fall back so existing Vorbis playback keeps working.
fn open_raw_source(path: &Path) -> Result<Box<dyn Source<Item = f32> + Send>, AudioError> {
    // Preserve `AudioError::Io` for missing/unreadable files before dispatching by container.
    std::fs::metadata(path)?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let opus_extension = matches!(extension.as_str(), "webm" | "mkv" | "opus");
    let has_magic = opus::has_opus_container_magic(path);

    if has_magic || opus_extension {
        match OpusSource::open(path) {
            Ok(source) => return Ok(Box::new(source)),
            Err(error) if error.is_not_opus() && !opus_extension => {
                // For example an Ogg Vorbis file: let rodio handle it.
            }
            Err(error) => return Err(AudioError::decode(path, error)),
        }
    }

    let file = BufReader::new(File::open(path)?);
    let decoder = Decoder::try_from(file).map_err(|error| AudioError::decode(path, error))?;
    Ok(Box::new(decoder))
}

/// Applies [`DeckProcessor`] automation to a decoded source, one frame at a time.
struct TransitionDeckSource {
    inner: Box<dyn Source<Item = f32> + Send>,
    processor: DeckProcessor,
    channels: usize,
    channel_count: ChannelCount,
    sample_rate: SampleRate,
    frame: Vec<f32>,
    sample_in_frame: usize,
    finished: bool,
}

impl TransitionDeckSource {
    fn new(
        inner: Box<dyn Source<Item = f32> + Send>,
        deck: Deck,
        automation: &TransitionAutomation,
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
                Some(sample) => *slot = sample,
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

struct SingleActive {
    player: Player,
    _sink: MixerDeviceSink,
    path: PathBuf,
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
    _sink: MixerDeviceSink,
    outgoing_path: PathBuf,
    incoming_path: PathBuf,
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

/// Dual-deck audio player with fades, Opus/WebM decoding, Auto-DJ transitions and pause/resume.
#[derive(Clone)]
pub struct AudioPlayer {
    active: Arc<Mutex<Option<Active>>>,
    volume: Arc<Mutex<f32>>,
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
        let volume = *self.volume.lock().map_err(|_| AudioError::StatePoisoned)?;
        let mut guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;
        if let Some(previous) = guard.take() {
            previous.stop_immediate();
        }

        let source = open_raw_source(path)?;
        let mut sink = DeviceSinkBuilder::open_default_sink()
            .map_err(|error| AudioError::OutputUnavailable(error.to_string()))?;
        sink.log_on_drop(false);
        let player = Player::connect_new(sink.mixer());

        player.set_volume(volume);
        let fade = if fade_in_secs.is_finite() && fade_in_secs > 0.0 {
            fade_in_secs
        } else {
            0.0
        };
        let fade_duration = Duration::try_from_secs_f64(fade)
            .unwrap_or(Duration::from_secs(3_600))
            .min(Duration::from_secs(3_600));
        let source: Box<dyn Source<Item = f32> + Send> = if fade > 0.0 {
            Box::new(source.fade_in(fade_duration))
        } else {
            source
        };
        let source = TailFadeSource::new(source, fade_out_secs, duration_hint_secs);
        player.append(source);

        *guard = Some(Active::Single(SingleActive {
            player,
            _sink: sink,
            path: path.to_path_buf(),
        }));
        Ok(())
    }

    /// Starts an Auto-DJ transition between two local files using the Director's decision.
    ///
    /// The outgoing deck starts at the beginning of `outgoing_path` with a
    /// [`DEFAULT_OUTGOING_FADE_IN_SECS`] fade-in; the incoming deck is queued paused, seeked to
    /// `decision.incoming_start_secs`, and started when the outgoing deck's rendered position
    /// reaches `incoming_play_at_secs`. Gain envelopes, equal-power crossfade, bass swap and
    /// filter sweep run per frame on each deck's sample clock. The outgoing deck stops at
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
        let volume = *self.volume.lock().map_err(|_| AudioError::StatePoisoned)?;
        let mut guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;
        if let Some(previous) = guard.take() {
            previous.stop_immediate();
        }

        let automation = TransitionAutomation::new(decision)
            .with_outgoing_fade_in(DEFAULT_OUTGOING_FADE_IN_SECS);

        let outgoing_raw = open_raw_source(outgoing_path)?;
        let mut incoming_raw = open_raw_source(incoming_path)?;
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

        let outgoing_source = TransitionDeckSource::new(outgoing_raw, Deck::Outgoing, &automation);
        let incoming_source = TransitionDeckSource::new(incoming_raw, Deck::Incoming, &automation);

        let mut sink = DeviceSinkBuilder::open_default_sink()
            .map_err(|error| AudioError::OutputUnavailable(error.to_string()))?;
        sink.log_on_drop(false);
        let outgoing_player = Arc::new(Player::connect_new(sink.mixer()));
        let incoming_player = Arc::new(Player::connect_new(sink.mixer()));
        outgoing_player.set_volume(volume);
        incoming_player.set_volume(volume);

        // Queue the incoming source paused so it is decoded/ready before its scheduled start.
        incoming_player.pause();
        incoming_player.append(incoming_source);
        // Appending the outgoing source starts the transition on the output callback thread.
        outgoing_player.append(outgoing_source);

        let flags = TransitionFlags::new();
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let scheduler_outgoing = Arc::clone(&outgoing_player);
        let scheduler_incoming = Arc::clone(&incoming_player);
        let scheduler_flags = flags.clone();
        let incoming_play_at = automation.incoming_play_at_secs();
        let scheduler = thread::spawn(move || {
            run_transition_scheduler(
                &scheduler_outgoing,
                &scheduler_incoming,
                incoming_play_at,
                &scheduler_flags,
                &cancel_rx,
            );
        });

        *guard = Some(Active::Transition(TransitionActive {
            outgoing_player,
            incoming_player,
            _sink: sink,
            outgoing_path: outgoing_path.to_path_buf(),
            incoming_path: incoming_path.to_path_buf(),
            automation,
            flags,
            cancel_tx,
            _scheduler: scheduler,
        }));
        Ok(())
    }

    /// Stops the current track or transition with a fade-out; returns immediately while the fade
    /// runs on a background thread.
    pub fn stop_with_fade(&self, fade_out_secs: f64) {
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
        let Ok(guard) = self.active.lock() else {
            return PlaybackStatus {
                playing: false,
                paused: false,
                path: None,
                position_secs: None,
                volume,
            };
        };
        match guard.as_ref() {
            Some(Active::Single(active)) => {
                let finished = active.player.empty();
                PlaybackStatus {
                    playing: !finished,
                    paused: active.player.is_paused(),
                    path: Some(active.path.display().to_string()),
                    position_secs: Some(active.player.get_pos().as_secs_f64()),
                    volume,
                }
            }
            Some(Active::Transition(active)) => {
                let finished = active.flags.finished.load(Ordering::SeqCst);
                let paused = active.flags.paused.load(Ordering::SeqCst);
                let outgoing_active = !active.outgoing_player.empty();
                let incoming_started = active.flags.incoming_started.load(Ordering::SeqCst);
                let incoming_active = incoming_started && !active.incoming_player.empty();
                let playing = !finished && (outgoing_active || incoming_active);
                let (path, position_secs) = if outgoing_active {
                    (
                        Some(active.outgoing_path.display().to_string()),
                        Some(active.outgoing_player.get_pos().as_secs_f64()),
                    )
                } else if incoming_started {
                    (
                        Some(active.incoming_path.display().to_string()),
                        Some(
                            active.automation.incoming_start_secs()
                                + active.incoming_player.get_pos().as_secs_f64(),
                        ),
                    )
                } else {
                    (Some(active.outgoing_path.display().to_string()), None)
                };
                PlaybackStatus {
                    playing,
                    paused,
                    path,
                    position_secs,
                    volume,
                }
            }
            None => PlaybackStatus {
                playing: false,
                paused: false,
                path: None,
                position_secs: None,
                volume,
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
        let outgoing_position_secs = active.outgoing_player.get_pos().as_secs_f64();
        let incoming_position_secs = if incoming_started {
            Some(
                active.automation.incoming_start_secs()
                    + active.incoming_player.get_pos().as_secs_f64(),
            )
        } else {
            None
        };
        let timeline_secs = if outgoing_active {
            outgoing_position_secs
        } else if incoming_started {
            active.automation.incoming_play_at_secs()
                + active.incoming_player.get_pos().as_secs_f64()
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

fn run_transition_scheduler(
    outgoing_player: &Player,
    incoming_player: &Player,
    incoming_play_at_secs: f64,
    flags: &TransitionFlags,
    cancel_rx: &mpsc::Receiver<()>,
) {
    let wait_timeout = Duration::from_millis(2);
    // Wait on the outgoing deck's rendered position so pausing/seeking/stalls keep both decks
    // synchronized without relying on wall-clock sleeps.
    loop {
        if flags.cancelled.load(Ordering::SeqCst) {
            return;
        }
        let outgoing_position = outgoing_player.get_pos().as_secs_f64();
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
        let sample_rate = 8_000_u32;
        let frames = 800_u32;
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
            let sample = ((frame as f32 * 0.1).sin() * 8_000.0) as i16;
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn opus_source_matches_bulk_decoder_and_seeks() {
        let path = fixture_path("opus_stereo_tone.webm");
        let bulk = crate::decode_opus_file(&path).expect("bulk decode");
        let mut source = OpusSource::open(&path).expect("opus source");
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
        };
        let automation = TransitionAutomation::new(&decision)
            .with_outgoing_fade_in(DEFAULT_OUTGOING_FADE_IN_SECS);
        let deck = TransitionDeckSource::new(Box::new(source), Deck::Outgoing, &automation);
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
        };
        let automation = TransitionAutomation::new(&decision);
        let deck = TransitionDeckSource::new(Box::new(source), Deck::Incoming, &automation);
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
}
