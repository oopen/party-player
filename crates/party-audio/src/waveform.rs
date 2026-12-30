//! Shared waveform peak representation and bounded-memory extraction helpers.
//!
//! Both the playback decoder and the analysis single-decode pipeline feed decoded PCM into
//! [`WaveformAccumulator`], so waveforms stay consistent regardless of which path decoded the
//! track. Peaks are aggregated into ~20 ms RMS blocks first and then folded uniformly into the
//! requested number of buckets, which keeps memory bounded for long tracks and avoids mixing
//! buckets of different durations when the container does not expose a duration.

/// Minimum number of waveform buckets accepted by the public APIs.
pub const MIN_WAVEFORM_BINS: usize = 16;
/// Maximum number of waveform buckets accepted by the public APIs.
pub const MAX_WAVEFORM_BINS: usize = 512;
/// Default number of waveform buckets stored in compact waveform BLOBs.
pub const WAVEFORM_DEFAULT_BINS: usize = 128;
/// Duration of one internal RMS aggregation block.
const WAVEFORM_BLOCK_SECS_NUMERATOR: u64 = 20;
const WAVEFORM_BLOCK_SECS_DENOMINATOR: u64 = 1000;

/// Normalized waveform peaks plus the duration measured from the decoded stream.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveformAnalysis {
    /// Normalized peaks (`0.0..=1.0`) across the requested bucket count.
    pub peaks: Vec<f32>,
    /// Duration in seconds measured from decoded frames (or the optional hint for empty
    /// streams). This is a reliable fallback when the container exposes no duration (long live
    /// WebM sessions, SoundCloud fragmented MP4).
    pub duration_secs: f64,
}

/// Clamps a requested waveform bucket count to `16..=512`.
#[must_use]
pub fn clamp_waveform_bins(bins: usize) -> usize {
    bins.clamp(MIN_WAVEFORM_BINS, MAX_WAVEFORM_BINS)
}

/// Folds a sequence of 20 ms RMS blocks into normalized waveform peaks.
///
/// The output always has [`clamp_waveform_bins`] buckets and is normalized so its loudest bucket
/// is `1.0` (all zeros for silence or empty input).
#[must_use]
pub fn waveform_peaks_from_blocks(blocks: &[f32], bins: usize) -> Vec<f32> {
    let bins = clamp_waveform_bins(bins);
    let mut peaks = vec![0.0_f32; bins];
    if blocks.is_empty() {
        return peaks;
    }
    let block_len = blocks.len();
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
    peaks
}

/// Normalizes waveform peaks with 95th-percentile reference, square-root compression and a small
/// visible floor. Non-finite and non-positive values become zero.
pub fn normalize_waveform_peaks(peaks: &mut [f32]) {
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

/// Streaming RMS-block accumulator shared by playback waveform extraction and the analysis
/// single-decode pipeline.
#[derive(Debug)]
pub struct WaveformAccumulator {
    sample_rate: u32,
    channels: usize,
    block_frames: usize,
    blocks: Vec<f32>,
    block_energy: f64,
    block_samples: u64,
    block_frames_done: usize,
    frame_channels: usize,
    total_samples: u64,
}

impl WaveformAccumulator {
    /// Creates an accumulator for interleaved samples at `sample_rate` with `channels`.
    #[must_use]
    pub fn new(sample_rate: u32, channels: usize) -> Self {
        let sample_rate = sample_rate.max(1);
        let channels = channels.max(1);
        let block_frames = ((u64::from(sample_rate) * WAVEFORM_BLOCK_SECS_NUMERATOR)
            / WAVEFORM_BLOCK_SECS_DENOMINATOR)
            .max(1) as usize;
        Self {
            sample_rate,
            channels,
            block_frames,
            blocks: Vec::new(),
            block_energy: 0.0,
            block_samples: 0,
            block_frames_done: 0,
            frame_channels: 0,
            total_samples: 0,
        }
    }

    /// Number of channels configured on this accumulator.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Pushes one interleaved sample.
    pub fn push_sample(&mut self, sample: f32) {
        self.total_samples = self.total_samples.saturating_add(1);
        if sample.is_finite() {
            self.block_energy += f64::from(sample) * f64::from(sample);
        }
        self.block_samples = self.block_samples.saturating_add(1);
        self.frame_channels += 1;
        if self.frame_channels >= self.channels {
            self.frame_channels = 0;
            self.block_frames_done += 1;
            if self.block_frames_done >= self.block_frames {
                let rms = if self.block_samples > 0 {
                    (self.block_energy / self.block_samples as f64).sqrt() as f32
                } else {
                    0.0
                };
                self.blocks.push(rms);
                self.block_energy = 0.0;
                self.block_samples = 0;
                self.block_frames_done = 0;
            }
        }
    }

    /// Pushes a chunk of interleaved samples.
    pub fn push_samples(&mut self, samples: &[f32]) {
        for &sample in samples {
            self.push_sample(sample);
        }
    }

    /// Number of decoded frames (samples per channel) seen so far.
    #[must_use]
    pub fn total_frames(&self) -> u64 {
        self.total_samples / self.channels as u64
    }

    /// Decoded duration in seconds, or `0.0` when no full frame was decoded.
    #[must_use]
    pub fn measured_duration_secs(&self) -> f64 {
        self.total_frames() as f64 / f64::from(self.sample_rate)
    }

    /// Finishes accumulation and returns the raw 20 ms RMS blocks.
    #[must_use]
    pub fn finish_blocks(mut self) -> Vec<f32> {
        if self.block_samples > 0 {
            let rms = (self.block_energy / self.block_samples as f64).sqrt() as f32;
            self.blocks.push(rms);
        }
        self.blocks
    }

    /// Finishes accumulation into a normalized waveform using decoded duration first and the
    /// optional container hint as fallback.
    #[must_use]
    pub fn finish(mut self, bins: usize, duration_hint_secs: Option<f64>) -> WaveformAnalysis {
        let measured_duration = self.measured_duration_secs();
        let hint_duration = duration_hint_secs
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .unwrap_or(0.0);
        let duration_secs = if measured_duration.is_finite() && measured_duration > 0.0 {
            measured_duration
        } else {
            hint_duration
        };
        if self.block_samples > 0 {
            let rms = (self.block_energy / self.block_samples as f64).sqrt() as f32;
            self.blocks.push(rms);
        }
        WaveformAnalysis {
            peaks: waveform_peaks_from_blocks(&self.blocks, bins),
            duration_secs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accumulator_matches_block_folding_and_duration() {
        let mut accumulator = WaveformAccumulator::new(8_000, 1);
        let chunk: Vec<f32> = (0..800)
            .map(|index| (index as f32 * 0.1).sin() * 0.5)
            .collect();
        accumulator.push_samples(&chunk);
        let analysis = accumulator.finish(32, Some(120.0));
        assert_eq!(analysis.peaks.len(), 32);
        assert!((analysis.duration_secs - 0.1).abs() < 1e-6);
        assert!(
            analysis
                .peaks
                .iter()
                .all(|peak| peak.is_finite() && (0.0..=1.0).contains(peak))
        );
        assert!(analysis.peaks.iter().any(|peak| *peak > 0.0));
    }

    #[test]
    fn block_folding_is_deterministic_and_handles_silence_and_unknown_duration() {
        let blocks = vec![0.1_f32, 0.5, 0.25, 0.75];
        let first = waveform_peaks_from_blocks(&blocks, 16);
        let second = waveform_peaks_from_blocks(&blocks, 16);
        assert_eq!(first, second);
        assert_eq!(first.len(), 16);
        assert!(first.iter().any(|peak| *peak > 0.0));

        let silent = waveform_peaks_from_blocks(&[0.0; 4], 16);
        assert_eq!(silent, vec![0.0; 16]);

        let mut accumulator = WaveformAccumulator::new(1_000, 1);
        accumulator.push_samples(&[0.0; 10]);
        let analysis = accumulator.finish(16, Some(2.5));
        assert!((analysis.duration_secs - 0.01).abs() < 1e-9);
        assert_eq!(analysis.peaks, vec![0.0; 16]);

        let empty = WaveformAccumulator::new(1_000, 1).finish(16, Some(2.5));
        assert_eq!(empty.duration_secs, 2.5);
        assert_eq!(empty.peaks, vec![0.0; 16]);
    }

    #[test]
    fn stereo_accumulator_counts_frames_and_blocks() {
        let mut accumulator = WaveformAccumulator::new(1_000, 2);
        // 10 interleaved frames = 20 samples = 0.01 s at 1 kHz.
        let samples: Vec<f32> = (0..20)
            .map(|index| if index % 2 == 0 { 0.5 } else { -0.5 })
            .collect();
        accumulator.push_samples(&samples);
        assert_eq!(accumulator.total_frames(), 10);
        assert!((accumulator.measured_duration_secs() - 0.01).abs() < 1e-9);
        let analysis = accumulator.finish(16, None);
        assert!((analysis.duration_secs - 0.01).abs() < 1e-9);
        assert!(analysis.peaks.iter().any(|peak| *peak > 0.0));
    }
}
