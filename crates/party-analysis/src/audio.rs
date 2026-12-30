//! Streaming audio loading and resampling for local analysis.
//!
//! Opus streams (YouTube WebM/Ogg) are decoded with the pure-Rust
//! [`party_audio::OpusFileDecoder`] and streamed chunk-by-chunk through a bounded-memory
//! resampler. Other containers fall back to streaming Symphonia decoding.
//!
//! The chunked [`StreamResampler`] is a lightweight linear interpolator tailored for
//! analysis-grade features with bounded memory (not playback-grade audio).

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use party_audio::{OpusFileDecoder, ReadSeek, WaveformAccumulator};
use sha2::{Digest, Sha256};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;

use crate::dsp::{DspAccumulator, DspStreamSummary};

/// Sample rate used by DSP features, PANNs and the sidecar-facing pipeline.
pub const TARGET_SAMPLE_RATE: u32 = 32_000;
/// Sample rate expected by the Beat This! ONNX model.
pub const MODELS_SAMPLE_RATE: u32 = 22_050;

/// Generous safety cap for full-track local analysis (30 minutes).
pub const MAX_ANALYSIS_SECONDS: f64 = 1800.0;
/// Length of the retained head/intro and tail/outro analysis windows.
#[cfg(target_os = "android")]
pub const HEAD_TAIL_WINDOW_SECONDS: f64 = 20.0;
/// Length of the retained head/intro and tail/outro analysis windows.
#[cfg(not(target_os = "android"))]
pub const HEAD_TAIL_WINDOW_SECONDS: f64 = 20.0;
/// Number of distributed 5 s style/key windows.
#[cfg(target_os = "android")]
pub const STYLE_WINDOW_COUNT: usize = 3;
/// Number of distributed 5 s style/key windows.
#[cfg(not(target_os = "android"))]
pub const STYLE_WINDOW_COUNT: usize = 4;
/// Length of each distributed style/key window (one PANNs model input frame).
pub const STYLE_WINDOW_SECONDS: f64 = 5.0;

/// Reopenable seekable reader input used for non-path audio (Android SAF documents).
///
/// `open` is called for each decode/probe pass and must return a fresh independent reader
/// positioned at byte 0. `extension` is the container hint (`mp3`, `m4a`, `opus`, ...).
#[derive(Clone)]
pub struct ReaderInput {
    pub extension: Option<String>,
    pub byte_len: u64,
    pub open: Arc<dyn Fn() -> Result<Box<dyn ReadSeek>, String> + Send + Sync>,
}

impl std::fmt::Debug for ReaderInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ReaderInput")
            .field("extension", &self.extension)
            .field("byte_len", &self.byte_len)
            .finish_non_exhaustive()
    }
}

struct ReaderMediaSource {
    inner: Box<dyn ReadSeek>,
    byte_len: Option<u64>,
}

impl Read for ReaderMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl Seek for ReaderMediaSource {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

impl MediaSource for ReaderMediaSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.byte_len
    }
}

fn reader_media_source(input: &ReaderInput) -> Result<Box<dyn MediaSource>, String> {
    let reader = (input.open)().map_err(|error| format!("cannot open audio reader: {error}"))?;
    Ok(Box::new(ReaderMediaSource {
        inner: reader,
        byte_len: Some(input.byte_len),
    }))
}

fn reader_hint(input: &ReaderInput) -> Hint {
    let mut hint = Hint::new();
    if let Some(extension) = input.extension.as_deref() {
        hint.with_extension(extension);
    }
    hint
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn cancelled() -> String {
    crate::ANALYSIS_CANCELLED_ERROR.to_owned()
}

/// Clamps caller-supplied limits so malformed values can never trigger unbounded decoding.
pub(crate) fn bounded_max_seconds(max_seconds: f64) -> f64 {
    if max_seconds.is_finite() && max_seconds > 0.0 {
        max_seconds.min(MAX_ANALYSIS_SECONDS)
    } else {
        MAX_ANALYSIS_SECONDS
    }
}

/// Decoded mono analysis audio at the rates needed by the pipeline.
#[derive(Debug)]
pub struct LoadedAudio {
    /// Mono 32 kHz samples.
    pub samples_32k: Vec<f32>,
    /// Mono 22.05 kHz samples when requested by the caller.
    pub samples_22k: Option<Vec<f32>>,
    /// True when decoding stopped early at the analysis duration limit.
    pub truncated: bool,
    /// Full track duration when the container exposes it.
    pub total_duration_secs: Option<f64>,
}

/// Loads an audio file once, converting to mono and resampling to 32 kHz (and optionally
/// 22.05 kHz for local models), bounded to [`MAX_ANALYSIS_SECONDS`].
pub fn load_audio(path: &Path, include_models_rate: bool) -> Result<LoadedAudio, String> {
    load_audio_cancellable(path, include_models_rate, None)
}

/// Like [`load_audio`], with cooperative cancellation checked between decode/resample chunks.
pub fn load_audio_cancellable(
    path: &Path,
    include_models_rate: bool,
    cancel: Option<&AtomicBool>,
) -> Result<LoadedAudio, String> {
    load_audio_bounded_cancellable(path, include_models_rate, MAX_ANALYSIS_SECONDS, cancel)
}

/// Like [`load_audio`], with an explicit maximum decoded duration in seconds.
pub fn load_audio_bounded(
    path: &Path,
    include_models_rate: bool,
    max_seconds: f64,
) -> Result<LoadedAudio, String> {
    load_audio_bounded_cancellable(path, include_models_rate, max_seconds, None)
}

/// Like [`load_audio_bounded`], with cooperative cancellation checked between decode and
/// resampling steps. Caller limits are clamped to [`MAX_ANALYSIS_SECONDS`] so memory stays
/// bounded even for malformed metadata.
pub fn load_audio_bounded_cancellable(
    path: &Path,
    include_models_rate: bool,
    max_seconds: f64,
    cancel: Option<&AtomicBool>,
) -> Result<LoadedAudio, String> {
    let max_seconds = bounded_max_seconds(max_seconds);
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    match decode_opus_streaming(path, include_models_rate, max_seconds, cancel) {
        Ok(audio) => Ok(audio),
        Err(opus_error) => {
            if opus_error == crate::ANALYSIS_CANCELLED_ERROR || is_cancelled(cancel) {
                return Err(cancelled());
            }
            match decode_fallback(path, include_models_rate, max_seconds, cancel) {
                Ok(audio) => Ok(audio),
                Err(fallback_error)
                    if fallback_error == crate::ANALYSIS_CANCELLED_ERROR
                        || is_cancelled(cancel) =>
                {
                    Err(cancelled())
                }
                Err(fallback_error) => Err(format!(
                    "opus decode failed: {opus_error}; fallback decode failed: {fallback_error}"
                )),
            }
        }
    }
}

/// Version of the deterministic audio fingerprint algorithm.
pub const AUDIO_FINGERPRINT_VERSION: u32 = 1;

/// Bounded-memory full-track analysis capture.
///
/// The decoder streams the whole track once through a single analysis-grade resampler while
/// retaining only the head/outro windows, distributed style/key windows, full-track statistics,
/// a ~2 Hz energy curve, 20 ms waveform/RMS blocks and a deterministic audio fingerprint.
/// Full-track 32 kHz / 22.05 kHz buffers are never kept in RAM.
#[derive(Debug)]
pub struct BoundedAudio {
    /// Full-track duration in seconds (container duration when available, otherwise decoded).
    pub duration_secs: f64,
    /// Actual decoded duration covered by the captured statistics and windows.
    pub decoded_secs: f64,
    /// True when decoding stopped at the analysis safety cap or metadata exceeded it.
    pub truncated: bool,
    /// Full container duration when exposed by the decoder.
    pub total_duration_secs: Option<f64>,
    /// Mono 32 kHz head/intro window (first [`HEAD_TAIL_WINDOW_SECONDS`] seconds).
    pub intro_32k: Vec<f32>,
    /// Mono 32 kHz tail/outro window (last [`HEAD_TAIL_WINDOW_SECONDS`] seconds).
    pub outro_32k: Vec<f32>,
    /// Mono 22.05 kHz head/intro window for Beat This.
    pub intro_22k: Vec<f32>,
    /// Mono 22.05 kHz tail/outro window for Beat This.
    pub outro_22k: Vec<f32>,
    /// Absolute start offset (seconds) of the tail/outro window in the decoded timeline.
    pub outro_offset_secs: f64,
    /// Distributed 5 s style/key windows at 32 kHz (up to 4 desktop / 3 Android).
    pub style_windows_32k: Vec<Vec<f32>>,
    /// Full-track streaming DSP summary (energy curve, RMS/peak dBFS, fallback BPM).
    pub dsp: DspStreamSummary,
    /// 20 ms RMS blocks captured during the same decode pass for waveform folding.
    pub waveform_blocks: Vec<f32>,
    /// Decoded duration used for waveform bucketing.
    pub waveform_duration_secs: f64,
    /// Deterministic fingerprint of the decoded normalized 32 kHz PCM feed + window config.
    pub fingerprint: String,
}

impl BoundedAudio {
    /// Folds the captured 20 ms RMS blocks into `bins` normalized waveform peaks.
    #[must_use]
    pub fn waveform_peaks(&self, bins: usize) -> Vec<f32> {
        party_audio::waveform_peaks_from_blocks(&self.waveform_blocks, bins)
    }

    /// Builds the playback-facing waveform analysis from the single decode pass.
    #[must_use]
    pub fn waveform_analysis(&self, bins: usize) -> party_audio::WaveformAnalysis {
        party_audio::WaveformAnalysis {
            peaks: self.waveform_peaks(bins),
            duration_secs: self.waveform_duration_secs,
        }
    }
}

/// Deterministic streaming fingerprint over normalized 32 kHz mono PCM + window configuration.
struct AudioFingerprint {
    hasher: Sha256,
    frame_count: u64,
}

impl AudioFingerprint {
    fn new() -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"party-player-audio-fingerprint-v1\0");
        hasher.update(AUDIO_FINGERPRINT_VERSION.to_le_bytes());
        hasher.update(TARGET_SAMPLE_RATE.to_le_bytes());
        hasher.update(MODELS_SAMPLE_RATE.to_le_bytes());
        hasher.update(HEAD_TAIL_WINDOW_SECONDS.to_bits().to_le_bytes());
        hasher.update((STYLE_WINDOW_COUNT as u64).to_le_bytes());
        hasher.update(STYLE_WINDOW_SECONDS.to_bits().to_le_bytes());
        hasher.update(MAX_ANALYSIS_SECONDS.to_bits().to_le_bytes());
        Self {
            hasher,
            frame_count: 0,
        }
    }

    fn push_samples(&mut self, samples: &[f32]) {
        let mut bytes = [0_u8; 512];
        let mut index = 0_usize;
        for &sample in samples {
            let quantized = if sample.is_finite() {
                (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
            } else {
                0_i16
            };
            let encoded = quantized.to_le_bytes();
            bytes[index] = encoded[0];
            bytes[index + 1] = encoded[1];
            index += 2;
            if index == bytes.len() {
                self.hasher.update(bytes);
                index = 0;
            }
        }
        if index > 0 {
            self.hasher.update(&bytes[..index]);
        }
        self.frame_count = self.frame_count.saturating_add(samples.len() as u64);
    }

    fn finish(mut self, duration_secs: f64) -> String {
        self.hasher.update(self.frame_count.to_le_bytes());
        self.hasher.update(duration_secs.to_bits().to_le_bytes());
        hex::encode(self.hasher.finalize())
    }
}

/// Decodes a track once with bounded memory and captures windows/statistics for full-track
/// analysis. Opus uses the pure-Rust streaming decoder; other containers fall back to Symphonia.
pub(crate) fn load_bounded_audio_cancellable(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    match decode_opus_bounded(path, cancel) {
        Ok(audio) => Ok(audio),
        Err(opus_error) => {
            if opus_error == crate::ANALYSIS_CANCELLED_ERROR || is_cancelled(cancel) {
                return Err(cancelled());
            }
            match decode_fallback_bounded(path, cancel) {
                Ok(audio) => Ok(audio),
                Err(fallback_error)
                    if fallback_error == crate::ANALYSIS_CANCELLED_ERROR
                        || is_cancelled(cancel) =>
                {
                    Err(cancelled())
                }
                Err(fallback_error) => Err(format!(
                    "opus decode failed: {opus_error}; fallback decode failed: {fallback_error}"
                )),
            }
        }
    }
}

/// Reader-backed equivalent of [`load_bounded_audio_cancellable`] for Android SAF documents.
pub(crate) fn load_bounded_audio_reader_cancellable(
    input: &ReaderInput,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    match decode_opus_reader_bounded(input, cancel) {
        Ok(audio) => Ok(audio),
        Err(opus_error) => {
            if opus_error == crate::ANALYSIS_CANCELLED_ERROR || is_cancelled(cancel) {
                return Err(cancelled());
            }
            match decode_fallback_bounded_reader(input, cancel) {
                Ok(audio) => Ok(audio),
                Err(fallback_error)
                    if fallback_error == crate::ANALYSIS_CANCELLED_ERROR
                        || is_cancelled(cancel) =>
                {
                    Err(cancelled())
                }
                Err(fallback_error) => Err(format!(
                    "opus decode failed: {opus_error}; fallback decode failed: {fallback_error}"
                )),
            }
        }
    }
}

fn decode_opus_reader_bounded(
    input: &ReaderInput,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let reader = (input.open)().map_err(|error| format!("cannot open audio reader: {error}"))?;
    let mut decoder =
        OpusFileDecoder::open_reader(reader, input.extension.as_deref(), Some(input.byte_len))
            .map_err(|error| error.to_string())?;
    decode_opus_decoder_full_bounded(&mut decoder, None, cancel)
}

fn decode_opus_bounded(path: &Path, cancel: Option<&AtomicBool>) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    // Demux-only packet timestamp scan gives the planned duration without decoding audio; the
    // unified streaming decoder below then decodes the track exactly once for analysis, waveform
    // and fingerprint. The old windowed range decode skipped most packets and could not produce
    // a full-track waveform in the same single pass.
    let duration = party_audio::probe_opus_duration_secs(path)
        .ok()
        .flatten()
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
    decode_opus_full_bounded(path, duration, cancel)
}

fn decode_opus_full_bounded(
    path: &Path,
    total_duration_secs: Option<f64>,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let mut decoder = OpusFileDecoder::open(path).map_err(|error| error.to_string())?;
    decode_opus_decoder_full_bounded(&mut decoder, total_duration_secs, cancel)
}

fn decode_opus_decoder_full_bounded(
    decoder: &mut OpusFileDecoder,
    mut total_duration_secs: Option<f64>,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let channels = usize::from(decoder.channels());
    if channels == 0 || channels > 2 {
        return Err(format!(
            "unsupported Opus channel count {channels} (only mono/stereo is supported)"
        ));
    }
    let source_rate = decoder.sample_rate();
    if source_rate == 0 || source_rate > 192_000 {
        return Err(format!("unsupported Opus sample rate {source_rate}"));
    }
    if total_duration_secs.is_none() {
        total_duration_secs = decoder
            .total_duration()
            .map(|duration| duration.as_secs_f64())
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
    }
    // The demux-only probe normally supplies the planned duration; if a malformed container
    // still hides it, stream with the safety cap and resolve the measured duration at EOF so
    // the audio is never decoded twice.
    let planned_duration = total_duration_secs.unwrap_or(MAX_ANALYSIS_SECONDS);
    let mut stream = BoundedStream::new(source_rate, planned_duration)?;
    let mut mono_scratch = Vec::new();
    while let Some(chunk) = decoder.next_chunk().map_err(|error| error.to_string())? {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        let mono: &[f32] = if channels == 1 {
            chunk
        } else {
            mono_scratch.clear();
            mono_scratch.reserve(chunk.len() / channels);
            mono_scratch.extend(
                chunk
                    .chunks_exact(channels)
                    .map(|frame| frame.iter().sum::<f32>() / channels as f32),
            );
            mono_scratch.as_slice()
        };
        if stream.push_mono(mono, cancel)? {
            break;
        }
    }
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    if stream.total_source_frames() == 0 {
        return Err("Opus stream decoded zero audio frames".to_owned());
    }
    stream.finish(total_duration_secs, cancel)
}

struct BoundedStream {
    resampler: Option<StreamResampler>,
    collector: BoundedCollector,
    max_source_frames: usize,
    total_source_frames: usize,
    scratch: Vec<f32>,
}

impl BoundedStream {
    fn new(source_rate: u32, planned_duration: f64) -> Result<Self, String> {
        let resampler = if source_rate == TARGET_SAMPLE_RATE {
            None
        } else {
            Some(StreamResampler::new(source_rate, TARGET_SAMPLE_RATE)?)
        };
        let max_source_frames = (MAX_ANALYSIS_SECONDS * f64::from(source_rate))
            .ceil()
            .max(1.0) as usize;
        let collector = BoundedCollector::new(planned_duration, TARGET_SAMPLE_RATE);
        Ok(Self {
            resampler,
            collector,
            max_source_frames,
            total_source_frames: 0,
            scratch: Vec::new(),
        })
    }

    fn total_source_frames(&self) -> usize {
        self.total_source_frames
    }

    /// Feeds native-rate mono samples. Returns `true` when the safety duration cap was hit.
    fn push_mono(&mut self, mono: &[f32], cancel: Option<&AtomicBool>) -> Result<bool, String> {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        if self.total_source_frames >= self.max_source_frames {
            self.collector.mark_truncated();
            return Ok(true);
        }
        let remaining = self.max_source_frames - self.total_source_frames;
        let hit_limit = mono.len() > remaining;
        let take = remaining.min(mono.len());
        if hit_limit {
            self.collector.mark_truncated();
        }
        let slice = &mono[..take];
        self.total_source_frames += take;
        if let Some(resampler) = self.resampler.as_mut() {
            self.scratch.clear();
            resampler.push(slice, &mut self.scratch, cancel)?;
            self.collector.push_output(&self.scratch);
        } else {
            self.collector.push_output(slice);
        }
        Ok(hit_limit)
    }

    fn finish(
        mut self,
        total_duration_secs: Option<f64>,
        cancel: Option<&AtomicBool>,
    ) -> Result<BoundedAudio, String> {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        if let Some(resampler) = self.resampler.take() {
            self.scratch.clear();
            resampler.finish(&mut self.scratch, cancel)?;
            self.collector.push_output(&self.scratch);
        }
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        self.collector.finish(total_duration_secs, cancel)
    }
}

struct WindowCapture {
    start: usize,
    end: usize,
    samples: Vec<f32>,
}

struct BoundedCollector {
    sample_rate: u32,
    head_frames: usize,
    tail_frames: usize,
    head: Vec<f32>,
    tail: VecDeque<f32>,
    style_windows: Vec<WindowCapture>,
    dsp: DspAccumulator,
    waveform: WaveformAccumulator,
    fingerprint: AudioFingerprint,
    emitted_frames: usize,
    max_output_frames: usize,
    truncated: bool,
}

impl BoundedCollector {
    fn new(planned_duration: f64, sample_rate: u32) -> Self {
        let planned = if planned_duration.is_finite() && planned_duration > 0.0 {
            planned_duration.min(MAX_ANALYSIS_SECONDS)
        } else {
            MAX_ANALYSIS_SECONDS
        };
        let rate = f64::from(sample_rate);
        let head_frames = ((HEAD_TAIL_WINDOW_SECONDS * rate).round() as usize).max(1);
        let tail_frames = head_frames;
        let window_frames = ((STYLE_WINDOW_SECONDS * rate).round() as usize).max(1);
        let total_frames = ((planned * rate).round() as usize).max(1);
        let max_start = total_frames.saturating_sub(window_frames);
        let count = STYLE_WINDOW_COUNT.max(1);
        let mut starts = Vec::new();
        for index in 0..count {
            let start = if count <= 1 || max_start == 0 {
                0
            } else {
                index * max_start / (count - 1)
            };
            if !starts.contains(&start) {
                starts.push(start);
            }
        }
        let style_windows = starts
            .into_iter()
            .map(|start| WindowCapture {
                start,
                end: start.saturating_add(window_frames),
                samples: Vec::new(),
            })
            .collect();
        let max_output_frames = ((MAX_ANALYSIS_SECONDS * rate).ceil() as usize).saturating_add(32);
        Self {
            sample_rate,
            head_frames,
            tail_frames,
            head: Vec::new(),
            tail: VecDeque::new(),
            style_windows,
            dsp: DspAccumulator::new(sample_rate),
            waveform: WaveformAccumulator::new(sample_rate, 1),
            fingerprint: AudioFingerprint::new(),
            emitted_frames: 0,
            max_output_frames,
            truncated: false,
        }
    }

    fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    fn push_output(&mut self, chunk: &[f32]) {
        let start = self.emitted_frames;
        let remaining = self.max_output_frames.saturating_sub(start);
        if remaining == 0 {
            if !chunk.is_empty() {
                self.truncated = true;
            }
            return;
        }
        let capped = chunk.len() > remaining;
        let chunk = if capped {
            self.truncated = true;
            &chunk[..remaining]
        } else {
            chunk
        };
        if chunk.is_empty() {
            return;
        }
        let end = start + chunk.len();
        self.dsp.push(chunk);
        self.waveform.push_samples(chunk);
        self.fingerprint.push_samples(chunk);
        if start < self.head_frames {
            let take = (self.head_frames - start).min(chunk.len());
            self.head.extend_from_slice(&chunk[..take]);
        }
        self.tail.extend(chunk.iter().copied());
        if self.tail.len() > self.tail_frames {
            let excess = self.tail.len() - self.tail_frames;
            self.tail.drain(..excess).for_each(drop);
        }
        for window in &mut self.style_windows {
            let overlap_start = start.max(window.start);
            let overlap_end = end.min(window.end);
            if overlap_start < overlap_end {
                let target_offset = overlap_start - window.start;
                if window.samples.len() < target_offset {
                    window.samples.resize(target_offset, 0.0);
                }
                window
                    .samples
                    .extend_from_slice(&chunk[overlap_start - start..overlap_end - start]);
            }
        }
        self.emitted_frames = end;
    }

    fn finish(
        self,
        total_duration_secs: Option<f64>,
        cancel: Option<&AtomicBool>,
    ) -> Result<BoundedAudio, String> {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        let decoded_secs = self.emitted_frames as f64 / f64::from(self.sample_rate);
        let dsp = self.dsp.finish_cancellable(cancel).ok_or_else(cancelled)?;
        let duration_secs = resolve_analysis_duration_secs(total_duration_secs, decoded_secs);
        let waveform_duration_secs = if decoded_secs.is_finite() && decoded_secs > 0.0 {
            decoded_secs
        } else {
            duration_secs
        };
        let waveform_blocks = self.waveform.finish_blocks();
        let fingerprint = self.fingerprint.finish(duration_secs);
        let intro_32k = self.head;
        let outro_32k: Vec<f32> = self.tail.into_iter().collect();
        let outro_offset_secs =
            (decoded_secs - outro_32k.len() as f64 / f64::from(TARGET_SAMPLE_RATE)).max(0.0);
        let style_windows_32k = self
            .style_windows
            .into_iter()
            .map(|window| window.samples)
            .filter(|samples| !samples.is_empty())
            .collect();
        let intro_22k = if intro_32k.is_empty() {
            Vec::new()
        } else {
            resample_mono(&intro_32k, TARGET_SAMPLE_RATE, MODELS_SAMPLE_RATE, cancel)?
        };
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        let outro_22k = if outro_32k.is_empty() {
            Vec::new()
        } else if outro_offset_secs <= 1.0e-6 && outro_32k.len() == intro_32k.len() {
            intro_22k.clone()
        } else {
            resample_mono(&outro_32k, TARGET_SAMPLE_RATE, MODELS_SAMPLE_RATE, cancel)?
        };
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        Ok(BoundedAudio {
            duration_secs,
            decoded_secs,
            truncated: self.truncated,
            total_duration_secs: (duration_secs > 0.0).then_some(duration_secs),
            intro_32k,
            outro_32k,
            intro_22k,
            outro_22k,
            outro_offset_secs,
            style_windows_32k,
            dsp,
            waveform_blocks,
            waveform_duration_secs,
            fingerprint,
        })
    }
}

fn decode_fallback_bounded(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let header_hint = probe_symphonia_duration(path)?;
    // Fragmented MP4/M4A files (notably SoundCloud HLS concatenations) can expose a short
    // init-segment duration (~10 s) in their headers while the actual stream is minutes long.
    // Demuxing packet timestamps is cheap and gives the real media span, so take the larger of
    // the two and never compress the style windows into the bogus header span.
    let packet_duration = scan_symphonia_duration_by_packets(path, cancel)?;
    let duration_hint = match (packet_duration, header_hint) {
        (Some(packet), Some(header)) => Some(packet.max(header)),
        (Some(packet), None) => Some(packet),
        (None, Some(header)) => Some(header),
        (None, None) => None,
    };
    let planned_duration = match duration_hint {
        Some(seconds) if seconds.is_finite() && seconds > 0.0 => seconds,
        _ => scan_symphonia_duration(path, cancel)?,
    };
    decode_symphonia_stream(path, planned_duration, duration_hint, cancel)
}

fn decode_fallback_bounded_reader(
    input: &ReaderInput,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let header_hint = probe_symphonia_duration_reader(input)?;
    let packet_duration = scan_symphonia_duration_by_packets_reader(input, cancel)?;
    let duration_hint = match (packet_duration, header_hint) {
        (Some(packet), Some(header)) => Some(packet.max(header)),
        (Some(packet), None) => Some(packet),
        (None, Some(header)) => Some(header),
        (None, None) => None,
    };
    let planned_duration = match duration_hint {
        Some(seconds) if seconds.is_finite() && seconds > 0.0 => seconds,
        _ => scan_symphonia_duration_reader(input, cancel)?,
    };
    decode_symphonia_stream_reader(input, planned_duration, duration_hint, cancel)
}

fn probe_symphonia_duration_reader(input: &ReaderInput) -> Result<Option<f64>, String> {
    let hint = reader_hint(input);
    let mss = MediaSourceStream::new(reader_media_source(input)?, Default::default());
    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| format!("fallback probe failed: {error}"))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| "fallback decode failed: no supported audio tracks".to_owned())?;
    if let (Some(time_base), Some(duration)) = (track.time_base, track.duration)
        && let Some(time) = time_base.calc_duration(duration)
    {
        let seconds = time.as_secs_f64();
        if seconds.is_finite() && seconds > 0.0 {
            return Ok(Some(seconds));
        }
    }
    if let Some(frames) = track.num_frames
        && let Some(sample_rate) = track
            .codec_params
            .as_ref()
            .and_then(|params| params.audio())
            .and_then(|audio| audio.sample_rate)
        && sample_rate > 0
    {
        let seconds = frames as f64 / f64::from(sample_rate);
        if seconds.is_finite() && seconds > 0.0 {
            return Ok(Some(seconds));
        }
    }
    Ok(None)
}

fn scan_symphonia_duration_by_packets_reader(
    input: &ReaderInput,
    cancel: Option<&AtomicBool>,
) -> Result<Option<f64>, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let hint = reader_hint(input);
    let mss = MediaSourceStream::new(reader_media_source(input)?, Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| format!("fallback probe failed: {error}"))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| "fallback decode failed: no supported audio tracks".to_owned())?;
    let track_id = track.id;
    let time_base = format
        .media_info()
        .time_base
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|candidate| candidate.id == track_id)
                .and_then(|candidate| candidate.time_base)
        })
        .ok_or_else(|| "fallback duration scan: container has no time base".to_owned())?;
    let mut end_secs = 0.0_f64;
    loop {
        match format.next_packet() {
            Ok(Some(packet)) => {
                if is_cancelled(cancel) {
                    return Err(cancelled());
                }
                if packet.track_id != track_id {
                    continue;
                }
                let start = time_base
                    .calc_time(packet.pts)
                    .map(|time| time.as_secs_f64())
                    .unwrap_or(0.0);
                let duration = time_base
                    .calc_duration(packet.dur)
                    .map(|time| time.as_secs_f64())
                    .unwrap_or(0.0);
                let end = start + duration;
                if end.is_finite() && end > end_secs {
                    end_secs = end;
                }
            }
            Ok(None) => break,
            Err(error) => {
                return Err(format!("fallback duration scan failed: {error}"));
            }
        }
    }
    Ok((end_secs.is_finite() && end_secs > 0.0).then_some(end_secs))
}

fn scan_symphonia_duration_reader(
    input: &ReaderInput,
    cancel: Option<&AtomicBool>,
) -> Result<f64, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let hint = reader_hint(input);
    let mss = MediaSourceStream::new(reader_media_source(input)?, Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| format!("fallback probe failed: {error}"))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| "fallback decode failed: no supported audio tracks".to_owned())?;
    let track_id = track.id;
    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| "fallback decode failed: audio track missing codec parameters".to_owned())?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|error| format!("fallback decoder init failed: {error}"))?;
    let mut source_sr = 0_u32;
    let mut total_frames = 0_u64;
    while let Some(packet) = format
        .next_packet()
        .map_err(|error| format!("fallback read failed: {error}"))?
    {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let rate = decoded.spec().rate();
                if rate == 0 || rate > 384_000 {
                    return Err(format!(
                        "fallback decode failed: unsupported sample rate {rate}"
                    ));
                }
                source_sr = rate;
                total_frames = total_frames.saturating_add(decoded.frames() as u64);
            }
            Err(SymphoniaError::DecodeError(_)) => {}
            Err(error) => return Err(format!("fallback decode failed: {error}")),
        }
    }
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    if source_sr == 0 || total_frames == 0 {
        return Err("fallback decode failed: no decodable audio packets".to_owned());
    }
    let seconds = total_frames as f64 / f64::from(source_sr);
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err("fallback decode failed: invalid duration".to_owned());
    }
    Ok(seconds)
}

fn decode_symphonia_stream_reader(
    input: &ReaderInput,
    planned_duration: f64,
    total_duration_secs: Option<f64>,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let hint = reader_hint(input);
    let mss = MediaSourceStream::new(reader_media_source(input)?, Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| format!("fallback probe failed: {error}"))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| "fallback decode failed: no supported audio tracks".to_owned())?;
    let track_id = track.id;
    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| "fallback decode failed: audio track missing codec parameters".to_owned())?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|error| format!("fallback decoder init failed: {error}"))?;

    let mut stream: Option<BoundedStream> = None;
    let mut scratch: Vec<f32> = Vec::new();
    let mut mono_scratch: Vec<f32> = Vec::new();
    while let Some(packet) = format
        .next_packet()
        .map_err(|error| format!("fallback read failed: {error}"))?
    {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = decoded.spec();
                let source_sr = spec.rate();
                let channels = spec.channels().count();
                if channels == 0 || source_sr == 0 {
                    continue;
                }
                if channels > 32 || source_sr > 384_000 {
                    return Err(format!(
                        "fallback decode failed: unsupported stream format ({source_sr} Hz, {channels} channels)"
                    ));
                }
                if stream.is_none() {
                    stream = Some(BoundedStream::new(source_sr, planned_duration)?);
                }
                decoded.copy_to_vec_interleaved(&mut scratch);
                let mono: &[f32] = if channels <= 1 {
                    &scratch
                } else {
                    mono_scratch.clear();
                    mono_scratch.reserve(scratch.len() / channels);
                    mono_scratch.extend(
                        scratch
                            .chunks_exact(channels)
                            .map(|frame| frame.iter().sum::<f32>() / channels as f32),
                    );
                    mono_scratch.as_slice()
                };
                if let Some(active) = stream.as_mut()
                    && active.push_mono(mono, cancel)?
                {
                    break;
                }
            }
            Err(SymphoniaError::DecodeError(_)) => {}
            Err(error) => return Err(format!("fallback decode failed: {error}")),
        }
    }
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let stream =
        stream.ok_or_else(|| "fallback decode failed: no decodable audio packets".to_owned())?;
    if stream.total_source_frames() == 0 {
        return Err("fallback decode failed: no decodable audio packets".to_owned());
    }
    let total_duration = total_duration_secs.or(Some(planned_duration));
    stream.finish(total_duration, cancel)
}

/// Resolves the authoritative analysis duration from a container hint and the actually decoded
/// span. A hint that disagrees materially with the decoded audio is ignored (fragmented MP4
/// headers often describe only the init fragment).
pub(crate) fn resolve_analysis_duration_secs(hint: Option<f64>, decoded_secs: f64) -> f64 {
    let decoded_valid = decoded_secs.is_finite() && decoded_secs > 0.0;
    let hint_valid = hint.is_some_and(|seconds| seconds.is_finite() && seconds > 0.0);
    match (hint, hint_valid, decoded_valid) {
        (_, _, true) if hint_valid => {
            let hint_secs = hint.unwrap_or(decoded_secs);
            let tolerance = (hint_secs * 0.02).max(0.5);
            if (decoded_secs - hint_secs).abs() > tolerance {
                decoded_secs
            } else {
                hint_secs
            }
        }
        (_, _, true) => decoded_secs,
        (Some(seconds), true, false) => seconds,
        _ => 0.0,
    }
}

/// Scans packet timestamps (without decoding audio) to estimate the real media duration.
fn scan_symphonia_duration_by_packets(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<Option<f64>, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let src = File::open(path).map_err(|error| format!("cannot open audio: {error}"))?;
    let mss = MediaSourceStream::new(Box::new(src), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| format!("fallback probe failed: {error}"))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| "fallback decode failed: no supported audio tracks".to_owned())?;
    let track_id = track.id;
    let time_base = format
        .media_info()
        .time_base
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|candidate| candidate.id == track_id)
                .and_then(|candidate| candidate.time_base)
        })
        .ok_or_else(|| "fallback duration scan: container has no time base".to_owned())?;
    let mut end_secs = 0.0_f64;
    loop {
        match format.next_packet() {
            Ok(Some(packet)) => {
                if is_cancelled(cancel) {
                    return Err(cancelled());
                }
                if packet.track_id != track_id {
                    continue;
                }
                let start = time_base
                    .calc_time(packet.pts)
                    .map(|time| time.as_secs_f64())
                    .unwrap_or(0.0);
                let duration = time_base
                    .calc_duration(packet.dur)
                    .map(|time| time.as_secs_f64())
                    .unwrap_or(0.0);
                let end = start + duration;
                if end.is_finite() && end > end_secs {
                    end_secs = end;
                }
            }
            Ok(None) => break,
            Err(error) => {
                return Err(format!("fallback duration scan failed: {error}"));
            }
        }
    }
    Ok((end_secs.is_finite() && end_secs > 0.0).then_some(end_secs))
}

fn probe_symphonia_duration(path: &Path) -> Result<Option<f64>, String> {
    let src = File::open(path).map_err(|error| format!("cannot open audio: {error}"))?;
    let mss = MediaSourceStream::new(Box::new(src), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        hint.with_extension(extension);
    }
    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| format!("fallback probe failed: {error}"))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| "fallback decode failed: no supported audio tracks".to_owned())?;
    if let (Some(time_base), Some(duration)) = (track.time_base, track.duration)
        && let Some(time) = time_base.calc_duration(duration)
    {
        let seconds = time.as_secs_f64();
        if seconds.is_finite() && seconds > 0.0 {
            return Ok(Some(seconds));
        }
    }
    if let Some(frames) = track.num_frames
        && let Some(sample_rate) = track
            .codec_params
            .as_ref()
            .and_then(|params| params.audio())
            .and_then(|audio| audio.sample_rate)
        && sample_rate > 0
    {
        let seconds = frames as f64 / f64::from(sample_rate);
        if seconds.is_finite() && seconds > 0.0 {
            return Ok(Some(seconds));
        }
    }
    Ok(None)
}

fn scan_symphonia_duration(path: &Path, cancel: Option<&AtomicBool>) -> Result<f64, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let src = File::open(path).map_err(|error| format!("cannot open audio: {error}"))?;
    let mss = MediaSourceStream::new(Box::new(src), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| format!("fallback probe failed: {error}"))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| "fallback decode failed: no supported audio tracks".to_owned())?;
    let track_id = track.id;
    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| "fallback decode failed: audio track missing codec parameters".to_owned())?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|error| format!("fallback decoder init failed: {error}"))?;
    let mut source_sr = 0_u32;
    let mut total_frames = 0_u64;
    while let Some(packet) = format
        .next_packet()
        .map_err(|error| format!("fallback read failed: {error}"))?
    {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let rate = decoded.spec().rate();
                if rate == 0 || rate > 384_000 {
                    return Err(format!(
                        "fallback decode failed: unsupported sample rate {rate}"
                    ));
                }
                source_sr = rate;
                total_frames = total_frames.saturating_add(decoded.frames() as u64);
            }
            Err(SymphoniaError::DecodeError(_)) => {}
            Err(error) => return Err(format!("fallback decode failed: {error}")),
        }
    }
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    if source_sr == 0 || total_frames == 0 {
        return Err("fallback decode failed: no decodable audio packets".to_owned());
    }
    let seconds = total_frames as f64 / f64::from(source_sr);
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err("fallback decode failed: invalid duration".to_owned());
    }
    Ok(seconds)
}

fn decode_symphonia_stream(
    path: &Path,
    planned_duration: f64,
    total_duration_secs: Option<f64>,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let src = File::open(path).map_err(|error| format!("cannot open audio: {error}"))?;
    let mss = MediaSourceStream::new(Box::new(src), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| format!("fallback probe failed: {error}"))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| "fallback decode failed: no supported audio tracks".to_owned())?;
    let track_id = track.id;
    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| "fallback decode failed: audio track missing codec parameters".to_owned())?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|error| format!("fallback decoder init failed: {error}"))?;

    let mut stream: Option<BoundedStream> = None;
    let mut scratch: Vec<f32> = Vec::new();
    let mut mono_scratch: Vec<f32> = Vec::new();
    while let Some(packet) = format
        .next_packet()
        .map_err(|error| format!("fallback read failed: {error}"))?
    {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = decoded.spec();
                let source_sr = spec.rate();
                let channels = spec.channels().count();
                if channels == 0 || source_sr == 0 {
                    continue;
                }
                if channels > 32 || source_sr > 384_000 {
                    return Err(format!(
                        "fallback decode failed: unsupported stream format ({source_sr} Hz, {channels} channels)"
                    ));
                }
                if stream.is_none() {
                    stream = Some(BoundedStream::new(source_sr, planned_duration)?);
                }
                decoded.copy_to_vec_interleaved(&mut scratch);
                let mono: &[f32] = if channels <= 1 {
                    &scratch
                } else {
                    mono_scratch.clear();
                    mono_scratch.reserve(scratch.len() / channels);
                    mono_scratch.extend(
                        scratch
                            .chunks_exact(channels)
                            .map(|frame| frame.iter().sum::<f32>() / channels as f32),
                    );
                    mono_scratch.as_slice()
                };
                if let Some(active) = stream.as_mut()
                    && active.push_mono(mono, cancel)?
                {
                    break;
                }
            }
            Err(SymphoniaError::DecodeError(_)) => {}
            Err(error) => return Err(format!("fallback decode failed: {error}")),
        }
    }
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let stream =
        stream.ok_or_else(|| "fallback decode failed: no decodable audio packets".to_owned())?;
    if stream.total_source_frames() == 0 {
        return Err("fallback decode failed: no decodable audio packets".to_owned());
    }
    let total_duration = total_duration_secs.or(Some(planned_duration));
    stream.finish(total_duration, cancel)
}

fn decode_opus_streaming(
    path: &Path,
    include_models_rate: bool,
    max_seconds: f64,
    cancel: Option<&AtomicBool>,
) -> Result<LoadedAudio, String> {
    let mut decoder = OpusFileDecoder::open(path).map_err(|error| error.to_string())?;
    let channels = usize::from(decoder.channels());
    if channels == 0 || channels > 2 {
        return Err(format!(
            "unsupported Opus channel count {channels} (only mono/stereo is supported)"
        ));
    }
    let source_rate = decoder.sample_rate();
    if source_rate == 0 || source_rate > 192_000 {
        return Err(format!("unsupported Opus sample rate {source_rate}"));
    }
    let total_duration_secs = decoder
        .total_duration()
        .map(|duration| duration.as_secs_f64())
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
    let max_frames = (max_seconds.is_finite() && max_seconds > 0.0)
        .then(|| (max_seconds * f64::from(source_rate)).ceil() as usize);
    let mut resampler_32k = StreamResampler::new(source_rate, TARGET_SAMPLE_RATE)?;
    let mut resampler_22k = if include_models_rate {
        Some(StreamResampler::new(source_rate, MODELS_SAMPLE_RATE)?)
    } else {
        None
    };

    let mut samples_32k = Vec::new();
    let mut samples_22k = Vec::new();
    let mut mono_scratch = Vec::new();
    let mut total_frames = 0_usize;
    let mut truncated = false;

    while let Some(chunk) = decoder.next_chunk().map_err(|error| error.to_string())? {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        let mono: &[f32] = if channels == 1 {
            chunk
        } else {
            mono_scratch.clear();
            mono_scratch.reserve(chunk.len() / channels);
            mono_scratch.extend(
                chunk
                    .chunks_exact(channels)
                    .map(|frame| frame.iter().sum::<f32>() / channels as f32),
            );
            mono_scratch.as_slice()
        };
        let frames = mono.len();
        let take = if let Some(limit) = max_frames {
            let remaining = limit.saturating_sub(total_frames);
            if remaining == 0 {
                truncated = true;
                break;
            }
            if frames > remaining {
                truncated = true;
            }
            remaining.min(frames)
        } else {
            frames
        };
        let slice = &mono[..take];
        total_frames += take;
        resampler_32k.push(slice, &mut samples_32k, cancel)?;
        if let Some(resampler) = resampler_22k.as_mut() {
            resampler.push(slice, &mut samples_22k, cancel)?;
        }
        if take < frames {
            break;
        }
    }

    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    if total_frames == 0 {
        return Err("Opus stream decoded zero audio frames".to_owned());
    }
    resampler_32k.finish(&mut samples_32k, cancel)?;
    if let Some(resampler) = resampler_22k {
        resampler.finish(&mut samples_22k, cancel)?;
    }

    Ok(LoadedAudio {
        samples_32k,
        samples_22k: if include_models_rate {
            Some(samples_22k)
        } else {
            None
        },
        truncated,
        total_duration_secs,
    })
}

fn decode_fallback(
    path: &Path,
    include_models_rate: bool,
    max_seconds: f64,
    cancel: Option<&AtomicBool>,
) -> Result<LoadedAudio, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    let src = File::open(path).map_err(|error| format!("cannot open audio: {error}"))?;
    let mss = MediaSourceStream::new(Box::new(src), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| format!("fallback probe failed: {error}"))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| "fallback decode failed: no supported audio tracks".to_owned())?;
    let track_id = track.id;
    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| "fallback decode failed: audio track missing codec parameters".to_owned())?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|error| format!("fallback decoder init failed: {error}"))?;

    let mut samples_interleaved: Vec<f32> = Vec::new();
    let mut scratch: Vec<f32> = Vec::new();
    let mut source_sr = 0_u32;
    let mut channels = 0_usize;
    let mut decoded_frames = 0_usize;
    let mut max_frames: Option<usize> = None;
    let mut truncated = false;

    while let Some(packet) = format
        .next_packet()
        .map_err(|error| format!("fallback read failed: {error}"))?
    {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = decoded.spec();
                source_sr = spec.rate();
                channels = spec.channels().count();
                if channels == 0 || source_sr == 0 {
                    continue;
                }
                if channels > 32 || source_sr > 384_000 {
                    return Err(format!(
                        "fallback decode failed: unsupported stream format ({source_sr} Hz, {channels} channels)"
                    ));
                }
                if max_frames.is_none() && max_seconds.is_finite() && max_seconds > 0.0 {
                    max_frames = Some((max_seconds * f64::from(source_sr)).ceil() as usize);
                }
                decoded.copy_to_vec_interleaved(&mut scratch);
                let packet_frames = scratch.len() / channels;
                if let Some(limit) = max_frames {
                    let remaining = limit.saturating_sub(decoded_frames);
                    if remaining == 0 {
                        truncated = true;
                        break;
                    }
                    if packet_frames > remaining {
                        scratch.truncate(remaining * channels);
                        samples_interleaved.extend_from_slice(&scratch);
                        truncated = true;
                        break;
                    }
                }
                samples_interleaved.extend_from_slice(&scratch);
                decoded_frames += packet_frames;
            }
            Err(SymphoniaError::DecodeError(_)) => {}
            Err(error) => return Err(format!("fallback decode failed: {error}")),
        }
    }
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    if source_sr == 0 || channels == 0 || samples_interleaved.is_empty() {
        return Err("fallback decode failed: no decodable audio packets".to_owned());
    }

    let mono = to_mono(&samples_interleaved, channels);
    drop(samples_interleaved);
    let samples_32k = resample_mono(&mono, source_sr, TARGET_SAMPLE_RATE, cancel)?;
    let samples_22k = if include_models_rate {
        Some(resample_mono(&mono, source_sr, MODELS_SAMPLE_RATE, cancel)?)
    } else {
        None
    };
    Ok(LoadedAudio {
        samples_32k,
        samples_22k,
        truncated,
        total_duration_secs: None,
    })
}

fn to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

/// Resamples mono audio from `source_sr` to `target_sr` with bounded intermediate buffers.
fn resample_mono(
    samples: &[f32],
    source_sr: u32,
    target_sr: u32,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<f32>, String> {
    if is_cancelled(cancel) {
        return Err(cancelled());
    }
    if source_sr == target_sr {
        return Ok(samples.to_vec());
    }
    if samples.is_empty() {
        return Ok(Vec::new());
    }
    let mut resampler = StreamResampler::new(source_sr, target_sr)?;
    let mut out = Vec::with_capacity(one_shot_len(samples.len(), resampler.ratio));
    resampler.push(samples, &mut out, cancel)?;
    resampler.finish(&mut out, cancel)?;
    Ok(out)
}

/// Output length of the analysis resampler for `n` input frames.
///
/// Kept compatible with the previous sinc resampler convention (`floor((n - 2) * ratio)`) so
/// duration/peak expectations and callers stay stable.
fn one_shot_len(n: usize, ratio: f64) -> usize {
    if n <= 2 || !ratio.is_finite() || ratio <= 0.0 {
        0
    } else {
        ((n as f64 - 2.0) * ratio).floor().max(0.0) as usize
    }
}

/// Streaming analysis-grade resampler with bounded memory.
///
/// Local analysis only needs feature/model-grade audio (not hi-fi playback). A linear
/// interpolator is orders of magnitude faster than a 64-tap polyphase sinc on low-power ARM
/// hosts while preserving exact pitch/tempo and output duration; this keeps full-track decoding
/// in the low-seconds range instead of minutes.
struct StreamResampler {
    ratio: f64,
    next_out_index: usize,
    next_time: f64,
    input_start: usize,
    buffer: Vec<f32>,
    total_in: usize,
}

impl StreamResampler {
    fn new(source_sr: u32, target_sr: u32) -> Result<Self, String> {
        if source_sr == 0 || target_sr == 0 {
            return Err(format!(
                "invalid sample rate: cannot resample from {source_sr} Hz to {target_sr} Hz"
            ));
        }
        Ok(Self {
            ratio: f64::from(target_sr) / f64::from(source_sr),
            next_out_index: 0,
            next_time: 1.0,
            input_start: 0,
            buffer: Vec::new(),
            total_in: 0,
        })
    }

    fn sample_at(&self, index: usize) -> f32 {
        if index < self.input_start {
            return 0.0;
        }
        self.buffer
            .get(index - self.input_start)
            .copied()
            .unwrap_or(0.0)
    }

    fn emit_available(
        &mut self,
        out: &mut Vec<f32>,
        limit: Option<usize>,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), String> {
        let step = 1.0 / self.ratio;
        let mut emitted_since_check = 0_usize;
        loop {
            if let Some(limit) = limit
                && self.next_out_index >= limit
            {
                break;
            }
            let time = self.next_time;
            let index = time.floor() as usize;
            let need_index = index.saturating_add(1);
            if limit.is_none() && need_index >= self.total_in {
                break;
            }
            let frac = (time - index as f64).clamp(0.0, 1.0) as f32;
            let a = self.sample_at(index);
            let b = self.sample_at(need_index);
            out.push(a + (b - a) * frac);
            self.next_out_index += 1;
            self.next_time += step;
            emitted_since_check += 1;
            if emitted_since_check >= 4096 {
                emitted_since_check = 0;
                if is_cancelled(cancel) {
                    return Err(cancelled());
                }
            }
        }
        // Drop samples that can no longer be needed; keep a one-sample guard behind next_time.
        let keep_from = (self.next_time.floor() as usize).saturating_sub(1);
        if keep_from > self.input_start {
            let drop_count = (keep_from - self.input_start).min(self.buffer.len());
            if drop_count > 0 {
                self.buffer.drain(..drop_count);
                self.input_start += drop_count;
            }
        }
        Ok(())
    }

    /// Feed native-rate mono; append releasable output to `out`.
    fn push(
        &mut self,
        input: &[f32],
        out: &mut Vec<f32>,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), String> {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        if input.is_empty() {
            return Ok(());
        }
        self.total_in += input.len();
        self.buffer.extend_from_slice(input);
        self.emit_available(out, None, cancel)
    }

    /// Flush the remaining samples; total output length equals [`one_shot_len`].
    fn finish(mut self, out: &mut Vec<f32>, cancel: Option<&AtomicBool>) -> Result<(), String> {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        if self.total_in == 0 {
            return Err("cannot resample empty input".to_owned());
        }
        let target = one_shot_len(self.total_in, self.ratio);
        self.emit_available(out, Some(target), cancel)?;
        // Quantization safety: never return fewer frames than the documented target length.
        while self.next_out_index < target {
            out.push(0.0);
            self.next_out_index += 1;
        }
        Ok(())
    }
}
