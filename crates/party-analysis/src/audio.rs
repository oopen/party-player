//! Streaming audio loading and resampling for local analysis.
//!
//! Opus streams (YouTube WebM/Ogg) are decoded with the pure-Rust
//! [`party_audio::OpusFileDecoder`] and streamed chunk-by-chunk through a bounded-memory
//! resampler. Other containers (m4a/AAC, mp3, wav, ...) fall back to `beat_this::load_audio`.
//!
//! The chunked [`StreamResampler`] implementation is adapted from `beat-this` 1.1.0
//! `src/audio.rs` (MIT License, Copyright (c) Daniel G.) so chunked output matches its
//! one-shot resampling behavior with bounded buffers.

use std::path::Path;

use party_audio::OpusFileDecoder;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, FixedAsync, Indexing, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

/// Sample rate used by DSP features, PANNs and the sidecar-facing pipeline.
pub const TARGET_SAMPLE_RATE: u32 = 32_000;
/// Sample rate expected by the Beat This! ONNX model.
pub const MODELS_SAMPLE_RATE: u32 = 22_050;

/// Decoded mono analysis audio at the rates needed by the pipeline.
#[derive(Debug)]
pub struct LoadedAudio {
    /// Mono 32 kHz samples.
    pub samples_32k: Vec<f32>,
    /// Mono 22.05 kHz samples when requested by the caller.
    pub samples_22k: Option<Vec<f32>>,
}

/// Loads an audio file once, converting to mono and resampling to 32 kHz (and optionally
/// 22.05 kHz for local models).
///
/// Opus WebM/Ogg inputs use the streaming [`OpusFileDecoder`]; other containers fall back to
/// `beat_this::load_audio`. If both paths fail, the returned error contains both causes.
pub fn load_audio(path: &Path, include_models_rate: bool) -> Result<LoadedAudio, String> {
    match decode_opus_streaming(path, include_models_rate) {
        Ok(audio) => Ok(audio),
        Err(opus_error) => match decode_fallback(path, include_models_rate) {
            Ok(audio) => Ok(audio),
            Err(fallback_error) => Err(format!(
                "opus decode failed: {opus_error}; fallback decode failed: {fallback_error}"
            )),
        },
    }
}

fn decode_opus_streaming(path: &Path, include_models_rate: bool) -> Result<LoadedAudio, String> {
    let mut decoder = OpusFileDecoder::open(path).map_err(|error| error.to_string())?;
    let channels = usize::from(decoder.channels());
    if channels == 0 || channels > 2 {
        return Err(format!(
            "unsupported Opus channel count {channels} (only mono/stereo is supported)"
        ));
    }
    let source_rate = decoder.sample_rate();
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

    while let Some(chunk) = decoder.next_chunk().map_err(|error| error.to_string())? {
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
        total_frames += mono.len();
        resampler_32k.push(mono, &mut samples_32k)?;
        if let Some(resampler) = resampler_22k.as_mut() {
            resampler.push(mono, &mut samples_22k)?;
        }
    }

    if total_frames == 0 {
        return Err("Opus stream decoded zero audio frames".to_owned());
    }
    resampler_32k.finish(&mut samples_32k)?;
    if let Some(resampler) = resampler_22k {
        resampler.finish(&mut samples_22k)?;
    }

    Ok(LoadedAudio {
        samples_32k,
        samples_22k: if include_models_rate {
            Some(samples_22k)
        } else {
            None
        },
    })
}

fn decode_fallback(path: &Path, include_models_rate: bool) -> Result<LoadedAudio, String> {
    let audio =
        beat_this::load_audio(path, TARGET_SAMPLE_RATE).map_err(|error| format!("{error:#}"))?;
    let samples_22k = if include_models_rate {
        Some(resample_mono(
            &audio.samples,
            audio.sample_rate,
            MODELS_SAMPLE_RATE,
        )?)
    } else {
        None
    };
    Ok(LoadedAudio {
        samples_32k: audio.samples,
        samples_22k,
    })
}

/// Resamples mono audio from `source_sr` to `target_sr` with bounded intermediate buffers.
fn resample_mono(samples: &[f32], source_sr: u32, target_sr: u32) -> Result<Vec<f32>, String> {
    if source_sr == target_sr {
        return Ok(samples.to_vec());
    }
    if samples.is_empty() {
        return Ok(Vec::new());
    }
    let mut resampler = StreamResampler::new(source_sr, target_sr)?;
    let mut out = Vec::with_capacity(one_shot_len(samples.len(), resampler.ratio));
    resampler.push(samples, &mut out)?;
    resampler.finish(&mut out)?;
    Ok(out)
}

/// Sinc resampler parameters shared by all streaming resamplers in this module.
fn sinc_params() -> SincInterpolationParameters {
    SincInterpolationParameters {
        sinc_len: 256,
        f_cutoff: 0.95,
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 256,
        window: WindowFunction::BlackmanHarris2,
    }
}

/// Input frames fed to rubato per call, keeping resampler buffers around 70 KB.
const RESAMPLE_CHUNK: usize = 8192;

/// Output length of the one-shot rubato 3.0.0 call for `n` input frames.
fn one_shot_len(n: usize, ratio: f64) -> usize {
    ((n as f64 - (256 + 1) as f64 - (-(256.0 - 1.0))) * (0.5 * ratio + 0.5 * ratio)).floor()
        as usize
}

/// Push-based sinc resampler with bounded memory.
///
/// Feeds rubato fixed chunks of [`RESAMPLE_CHUNK`] frames so retained state is O(chunk)
/// instead of O(signal). Output length and leading delay match a one-shot rubato call.
struct StreamResampler {
    inner: Async<f32>,
    ratio: f64,
    /// Fewer than [`RESAMPLE_CHUNK`] native samples waiting for a full chunk.
    pending: Vec<f32>,
    /// Computed, not yet released.
    produced: Vec<f32>,
    out_buf: Vec<f32>,
    total_in: usize,
    released: usize,
}

impl StreamResampler {
    fn new(source_sr: u32, target_sr: u32) -> Result<Self, String> {
        if source_sr == 0 || target_sr == 0 {
            return Err(format!(
                "invalid sample rate: cannot resample from {source_sr} Hz to {target_sr} Hz"
            ));
        }
        let ratio = target_sr as f64 / source_sr as f64;
        let inner = Async::<f32>::new_sinc(
            ratio,
            2.0,
            &sinc_params(),
            RESAMPLE_CHUNK,
            1, // mono
            FixedAsync::Input,
        )
        .map_err(|error| format!("resampler init failed: {error}"))?;
        let out_buf = vec![0.0; inner.output_frames_max()];
        Ok(Self {
            inner,
            ratio,
            pending: Vec::with_capacity(RESAMPLE_CHUNK),
            produced: Vec::new(),
            out_buf,
            total_in: 0,
            released: 0,
        })
    }

    /// Run one rubato call on `chunk` (exactly [`RESAMPLE_CHUNK`] frames, of which the first
    /// `partial` are valid when given) and append its output to `produced`.
    fn run(&mut self, chunk: &[f32], partial: Option<usize>) -> Result<(), String> {
        let input = InterleavedSlice::new(chunk, 1, RESAMPLE_CHUNK)
            .map_err(|error| format!("resampler input adapter: {error:?}"))?;
        let frames_out = self.inner.output_frames_next();
        let mut output = InterleavedSlice::new_mut(&mut self.out_buf, 1, frames_out)
            .map_err(|error| format!("resampler output adapter: {error:?}"))?;
        let indexing = partial.map(|n| Indexing {
            input_offset: 0,
            output_offset: 0,
            partial_len: Some(n),
            active_channels_mask: None,
        });
        let (_, written) = self
            .inner
            .process_into_buffer(&input, &mut output, indexing.as_ref())
            .map_err(|error| format!("resampler processing failed: {error}"))?;
        self.produced.extend_from_slice(&self.out_buf[..written]);
        Ok(())
    }

    /// Move what is releasable from `produced` to `out`: never more than the one-shot length
    /// for the input seen so far, which the final length can only exceed.
    fn release(&mut self, out: &mut Vec<f32>) {
        let cap = one_shot_len(self.total_in, self.ratio);
        let k = cap.saturating_sub(self.released).min(self.produced.len());
        out.extend(self.produced.drain(..k));
        self.released += k;
    }

    /// Feed native-rate mono; append releasable output to `out`.
    fn push(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<(), String> {
        self.total_in += input.len();
        let mut rest = input;
        while !rest.is_empty() {
            if self.pending.is_empty() && rest.len() >= RESAMPLE_CHUNK {
                // Whole chunk available: process straight from the caller's slice.
                let (chunk, tail) = rest.split_at(RESAMPLE_CHUNK);
                self.run(chunk, None)?;
                self.release(out);
                rest = tail;
            } else {
                let take = (RESAMPLE_CHUNK - self.pending.len()).min(rest.len());
                self.pending.extend_from_slice(&rest[..take]);
                rest = &rest[take..];
                if self.pending.len() == RESAMPLE_CHUNK {
                    let chunk = std::mem::take(&mut self.pending);
                    self.run(&chunk, None)?;
                    self.release(out);
                    self.pending = chunk;
                    self.pending.clear();
                }
            }
        }
        Ok(())
    }

    /// Flush and append the rest. Total appended over the stream equals the one-shot length.
    fn finish(mut self, out: &mut Vec<f32>) -> Result<(), String> {
        if self.total_in == 0 {
            return Err("cannot resample empty input".to_owned());
        }
        let target = one_shot_len(self.total_in, self.ratio);
        let valid = self.pending.len();
        let mut chunk = std::mem::take(&mut self.pending);
        chunk.resize(RESAMPLE_CHUNK, 0.0);
        self.run(&chunk, Some(valid))?;
        chunk.fill(0.0);
        // Each zero chunk yields about `RESAMPLE_CHUNK * ratio` frames, so the missing frames
        // need about `missing / (RESAMPLE_CHUNK * ratio)` chunks. Allow that plus slack, and
        // fail rather than loop forever if rubato stops producing output.
        let missing = target.saturating_sub(self.released + self.produced.len());
        let max_runs = 4 + (missing as f64 / (RESAMPLE_CHUNK as f64 * self.ratio)).ceil() as usize;
        let mut runs = 0;
        while self.released + self.produced.len() < target {
            if runs >= max_runs {
                return Err(format!(
                    "resampler flush produced {} of {target} frames after {runs} chunks",
                    self.released + self.produced.len()
                ));
            }
            self.run(&chunk, Some(0))?;
            runs += 1;
        }
        let k = target - self.released;
        out.extend(self.produced.drain(..k));
        Ok(())
    }
}
