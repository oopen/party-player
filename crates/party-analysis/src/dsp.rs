//! Lightweight pure-Rust DSP features used as immediate and fallback analysis.

use std::sync::atomic::{AtomicBool, Ordering};

const CANCELLATION_CHECK_SAMPLES: usize = 8192;
/// Target sampling rate of the full-track normalized energy curve.
pub const ENERGY_CURVE_HZ: f64 = 2.0;
/// Hard cap on the number of points stored in the energy curve sidecar field.
pub const MAX_ENERGY_CURVE_POINTS: usize = 4096;
/// Hard cap on the streamed 50 Hz RMS envelope used for fallback BPM estimation.
const MAX_ENVELOPE_POINTS: usize = 90_100;

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// Basic acoustic features derived from mono 32 kHz samples.
#[derive(Clone, Debug, Default)]
pub struct DspFeatures {
    pub duration_secs: f64,
    pub energy: f32,
    pub low_band_energy: f32,
    pub brightness: f32,
    pub bpm: Option<f64>,
    pub bpm_confidence: f32,
}

/// Computes energy, spectral proxy features and a fallback onset-autocorrelation BPM.
#[must_use]
pub fn analyze_mono(samples: &[f32], sample_rate: u32) -> DspFeatures {
    analyze_mono_cancellable(samples, sample_rate, None).unwrap_or_default()
}

/// Like [`analyze_mono`], returning `None` when cancellation is requested before completion.
#[must_use]
pub fn analyze_mono_cancellable(
    samples: &[f32],
    sample_rate: u32,
    cancel: Option<&AtomicBool>,
) -> Option<DspFeatures> {
    if is_cancelled(cancel) {
        return None;
    }
    if samples.is_empty() || sample_rate == 0 {
        return Some(DspFeatures::default());
    }
    let rate = f64::from(sample_rate);
    let mut total_energy = 0.0_f64;
    let mut diff_energy = 0.0_f64;
    let mut bass_energy = 0.0_f64;
    let low_alpha = 1.0 - (-2.0 * std::f64::consts::PI * 180.0 / rate).exp();
    let mut low_state = 0.0_f64;
    let mut previous = 0.0_f64;
    for (index, &sample) in samples.iter().enumerate() {
        if index.is_multiple_of(CANCELLATION_CHECK_SAMPLES) && is_cancelled(cancel) {
            return None;
        }
        let value = if sample.is_finite() {
            f64::from(sample)
        } else {
            0.0
        };
        total_energy += value * value;
        let diff = value - previous;
        diff_energy += diff * diff;
        previous = value;
        low_state += low_alpha * (value - low_state);
        bass_energy += low_state * low_state;
    }
    if is_cancelled(cancel) {
        return None;
    }
    let count = samples.len() as f64;
    let rms = (total_energy / count).sqrt();
    let energy = (rms * 4.0).clamp(0.0, 1.0) as f32;
    let brightness = if total_energy > 1e-12 {
        (diff_energy / total_energy / 4.0).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let low_band_energy = if total_energy > 1e-12 {
        (bass_energy / total_energy).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let (bpm, bpm_confidence) = estimate_bpm_cancellable(samples, sample_rate, cancel)?;
    Some(DspFeatures {
        duration_secs: count / rate,
        energy,
        low_band_energy,
        brightness,
        bpm,
        bpm_confidence,
    })
}

/// Full-track streaming DSP statistics produced while decoding audio.
#[derive(Clone, Debug, Default)]
pub struct DspStreamSummary {
    pub duration_secs: f64,
    pub energy: f32,
    pub low_band_energy: f32,
    pub brightness: f32,
    pub rms_dbfs: Option<f32>,
    pub peak_dbfs: Option<f32>,
    pub energy_curve: Vec<f32>,
    pub bpm: Option<f64>,
    pub bpm_confidence: f32,
}

/// Streaming accumulator for full-track DSP features with bounded memory.
pub struct DspAccumulator {
    sample_rate: f64,
    total_samples: usize,
    total_energy: f64,
    diff_energy: f64,
    bass_energy: f64,
    low_alpha: f64,
    low_state: f64,
    previous: f64,
    peak: f64,
    curve_hop: usize,
    curve_energy: f64,
    curve_count: usize,
    curve: Vec<f32>,
    envelope_hop: usize,
    envelope_energy: f64,
    envelope_count: usize,
    envelope: Vec<f32>,
}

impl DspAccumulator {
    /// Creates an accumulator for mono samples at `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = sample_rate.max(1);
        let rate = f64::from(sample_rate);
        let curve_hop = ((rate / ENERGY_CURVE_HZ).round() as usize).max(1);
        let envelope_hop = ((rate / 50.0).round() as usize).max(1);
        Self {
            sample_rate: rate,
            total_samples: 0,
            total_energy: 0.0,
            diff_energy: 0.0,
            bass_energy: 0.0,
            low_alpha: 1.0 - (-2.0 * std::f64::consts::PI * 180.0 / rate).exp(),
            low_state: 0.0,
            previous: 0.0,
            peak: 0.0,
            curve_hop,
            curve_energy: 0.0,
            curve_count: 0,
            curve: Vec::new(),
            envelope_hop,
            envelope_energy: 0.0,
            envelope_count: 0,
            envelope: Vec::new(),
        }
    }

    /// Feeds one mono chunk of decoded audio.
    pub fn push(&mut self, samples: &[f32]) {
        for &sample in samples {
            let value = if sample.is_finite() {
                f64::from(sample)
            } else {
                0.0
            };
            self.total_samples += 1;
            self.total_energy += value * value;
            let diff = value - self.previous;
            self.diff_energy += diff * diff;
            self.previous = value;
            self.low_state += self.low_alpha * (value - self.low_state);
            self.bass_energy += self.low_state * self.low_state;
            self.peak = self.peak.max(value.abs());
            self.curve_energy += value * value;
            self.curve_count += 1;
            if self.curve_count >= self.curve_hop {
                push_energy_point(
                    &mut self.curve,
                    (self.curve_energy / self.curve_count as f64).sqrt(),
                );
                self.curve_energy = 0.0;
                self.curve_count = 0;
            }
            self.envelope_energy += value * value;
            self.envelope_count += 1;
            if self.envelope_count >= self.envelope_hop {
                if self.envelope.len() < MAX_ENVELOPE_POINTS {
                    self.envelope
                        .push((self.envelope_energy / self.envelope_count as f64).sqrt() as f32);
                }
                self.envelope_energy = 0.0;
                self.envelope_count = 0;
            }
        }
    }

    /// Finalizes features and runs fallback BPM autocorrelation. Returns `None` if cancelled.
    #[must_use]
    pub fn finish_cancellable(mut self, cancel: Option<&AtomicBool>) -> Option<DspStreamSummary> {
        if is_cancelled(cancel) {
            return None;
        }
        if self.curve_count > 0 {
            push_energy_point(
                &mut self.curve,
                (self.curve_energy / self.curve_count as f64).sqrt(),
            );
        }
        let count = self.total_samples as f64;
        let rms = if self.total_samples > 0 {
            (self.total_energy / count).sqrt()
        } else {
            0.0
        };
        let energy = (rms * 4.0).clamp(0.0, 1.0) as f32;
        let brightness = if self.total_energy > 1e-12 {
            (self.diff_energy / self.total_energy / 4.0).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let low_band_energy = if self.total_energy > 1e-12 {
            (self.bass_energy / self.total_energy).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let (bpm, bpm_confidence) =
            estimate_bpm_from_envelope_cancellable(&self.envelope, 50.0, cancel)?;
        let (rms_dbfs, peak_dbfs) = if self.total_samples > 0 {
            (Some(amplitude_dbfs(rms)), Some(amplitude_dbfs(self.peak)))
        } else {
            (None, None)
        };
        Some(DspStreamSummary {
            duration_secs: count / self.sample_rate,
            energy,
            low_band_energy,
            brightness,
            rms_dbfs,
            peak_dbfs,
            energy_curve: self.curve,
            bpm,
            bpm_confidence,
        })
    }
}

fn push_energy_point(curve: &mut Vec<f32>, rms: f64) {
    if curve.len() < MAX_ENERGY_CURVE_POINTS {
        curve.push((rms * 4.0).clamp(0.0, 1.0) as f32);
    }
}

fn amplitude_dbfs(amplitude: f64) -> f32 {
    if amplitude <= 1.0e-6 {
        -120.0
    } else {
        (20.0 * amplitude.log10()).clamp(-120.0, 24.0) as f32
    }
}

fn estimate_bpm_from_envelope_cancellable(
    envelope: &[f32],
    frame_rate: f64,
    cancel: Option<&AtomicBool>,
) -> Option<(Option<f64>, f32)> {
    if is_cancelled(cancel) {
        return None;
    }
    if envelope.len() < 50 {
        return Some((None, 0.0));
    }
    let mut onset = vec![0.0_f64; envelope.len()];
    for index in 1..envelope.len() {
        let current = f64::from(envelope[index]);
        let previous = f64::from(envelope[index - 1]);
        onset[index] = (current - previous).max(0.0);
    }
    let min_bpm = 60.0_f64;
    let max_bpm = 190.0_f64;
    let min_lag = (frame_rate * 60.0 / max_bpm).floor().max(1.0) as usize;
    let max_lag = (frame_rate * 60.0 / min_bpm).ceil() as usize;
    if onset.len() <= max_lag * 2 {
        return Some((None, 0.0));
    }
    let mut best_lag = 0_usize;
    let mut best_score = 0.0_f64;
    let mut scores = Vec::new();
    for lag in min_lag..=max_lag.min(onset.len() / 2) {
        if is_cancelled(cancel) {
            return None;
        }
        let mut sum = 0.0_f64;
        for index in lag..onset.len() {
            if (index & 0x3fff) == 0 && is_cancelled(cancel) {
                return None;
            }
            sum += onset[index] * onset[index - lag];
        }
        scores.push(sum);
        if sum > best_score {
            best_score = sum;
            best_lag = lag;
        }
    }
    if best_lag == 0 || best_score <= 1e-12 {
        return Some((None, 0.0));
    }
    let mean = scores.iter().sum::<f64>() / scores.len().max(1) as f64;
    let confidence = ((best_score / (mean * 3.0).max(1e-12)) as f32).clamp(0.0, 1.0);
    let mut bpm = frame_rate * 60.0 / best_lag as f64;
    if bpm < 80.0 {
        bpm *= 2.0;
    } else if bpm > 180.0 {
        bpm /= 2.0;
    }
    Some(
        if bpm.is_finite() && (50.0..=220.0).contains(&bpm) && confidence > 0.05 {
            (Some(bpm), confidence)
        } else {
            (None, confidence)
        },
    )
}

/// Normalized energy (0..=1) of the first or last `max_secs` of `samples`.
#[must_use]
pub fn edge_energy(
    samples: &[f32],
    sample_rate: u32,
    from_end: bool,
    max_secs: f64,
) -> Option<f32> {
    if samples.is_empty() || sample_rate == 0 || !max_secs.is_finite() || max_secs <= 0.0 {
        return None;
    }
    let max_len = ((max_secs * f64::from(sample_rate)).ceil() as usize).min(samples.len());
    if max_len == 0 {
        return None;
    }
    let slice = if from_end {
        &samples[samples.len() - max_len..]
    } else {
        &samples[..max_len]
    };
    let mut total = 0.0_f64;
    for &sample in slice {
        let value = if sample.is_finite() {
            f64::from(sample)
        } else {
            0.0
        };
        total += value * value;
    }
    let rms = (total / slice.len() as f64).sqrt();
    Some((rms * 4.0).clamp(0.0, 1.0) as f32)
}

/// 95th percentile reference energy used by heuristics on the full-track energy curve.
#[must_use]
pub fn reference_energy(curve: &[f32]) -> f32 {
    let mut values: Vec<f32> = curve
        .iter()
        .copied()
        .filter(|value| value.is_finite())
        .collect();
    if values.is_empty() {
        return 0.02;
    }
    values.sort_by(f32::total_cmp);
    values[(values.len() * 95 / 100).min(values.len() - 1)].max(0.02)
}

/// Heuristic intro/outro cues derived from retained head/tail window envelopes.
pub fn heuristic_cues_from_windows(
    intro: &[f32],
    intro_offset_secs: f64,
    outro: &[f32],
    outro_offset_secs: f64,
    sample_rate: u32,
    reference: f32,
    cancel: Option<&AtomicBool>,
) -> Option<(Option<f64>, Option<f64>)> {
    if is_cancelled(cancel) {
        return None;
    }
    let reference = if reference.is_finite() {
        reference.max(0.02)
    } else {
        0.02
    };
    let threshold = reference * 0.55;
    const SUSTAIN_FRAMES: usize = 25; // 0.5 s at 50 Hz.
    const ENVELOPE_HZ: f64 = 50.0;

    let intro_cue = if intro.is_empty() {
        None
    } else {
        let envelope = energy_envelope_cancellable(intro, sample_rate, cancel)?;
        if envelope.len() < 100 {
            None
        } else {
            let mut run = 0_usize;
            let mut cue = None;
            for (index, &value) in envelope.iter().enumerate() {
                if index.is_multiple_of(512) && is_cancelled(cancel) {
                    return None;
                }
                if value >= threshold {
                    run += 1;
                    if run >= SUSTAIN_FRAMES {
                        let local = (index.saturating_sub(SUSTAIN_FRAMES - 1)) as f64 / ENVELOPE_HZ;
                        cue = Some(intro_offset_secs + local);
                        break;
                    }
                } else {
                    run = 0;
                }
            }
            cue
        }
    };
    let outro_cue = if outro.is_empty() {
        None
    } else {
        let envelope = energy_envelope_cancellable(outro, sample_rate, cancel)?;
        if envelope.len() < 100 {
            None
        } else {
            let mut run = 0_usize;
            let mut cue = None;
            for (index, &value) in envelope.iter().enumerate().rev() {
                if index.is_multiple_of(512) && is_cancelled(cancel) {
                    return None;
                }
                if value >= threshold {
                    run += 1;
                    if run >= SUSTAIN_FRAMES {
                        let local = (index + SUSTAIN_FRAMES - 1) as f64 / ENVELOPE_HZ;
                        cue = Some(outro_offset_secs + local);
                        break;
                    }
                } else {
                    run = 0;
                }
            }
            cue
        }
    };
    if is_cancelled(cancel) {
        return None;
    }
    Some((intro_cue, outro_cue))
}

fn estimate_bpm_cancellable(
    samples: &[f32],
    sample_rate: u32,
    cancel: Option<&AtomicBool>,
) -> Option<(Option<f64>, f32)> {
    if is_cancelled(cancel) {
        return None;
    }
    let hop = (sample_rate as usize / 50).max(1); // 20 ms at 50 Hz frames
    if samples.len() < hop * 100 {
        return Some((None, 0.0));
    }
    let mut envelope: Vec<f64> = Vec::new();
    let mut frame_energy = 0.0_f64;
    let mut frame_count = 0_usize;
    for (index, &sample) in samples.iter().enumerate() {
        if index.is_multiple_of(CANCELLATION_CHECK_SAMPLES) && is_cancelled(cancel) {
            return None;
        }
        let value = if sample.is_finite() {
            f64::from(sample)
        } else {
            0.0
        };
        frame_energy += value * value;
        frame_count += 1;
        if frame_count >= hop {
            envelope.push((frame_energy / frame_count as f64).sqrt());
            frame_energy = 0.0;
            frame_count = 0;
        }
    }
    if is_cancelled(cancel) {
        return None;
    }
    if envelope.len() < 50 {
        return Some((None, 0.0));
    }
    let mut onset = vec![0.0_f64; envelope.len()];
    for index in 1..envelope.len() {
        onset[index] = (envelope[index] - envelope[index - 1]).max(0.0);
    }
    let frame_rate = 50.0_f64;
    let min_bpm = 60.0_f64;
    let max_bpm = 190.0_f64;
    let min_lag = (frame_rate * 60.0 / max_bpm).floor().max(1.0) as usize;
    let max_lag = (frame_rate * 60.0 / min_bpm).ceil() as usize;
    if onset.len() <= max_lag * 2 {
        return Some((None, 0.0));
    }
    let mut best_lag = 0_usize;
    let mut best_score = 0.0_f64;
    let mut scores = Vec::new();
    for lag in min_lag..=max_lag.min(onset.len() / 2) {
        if is_cancelled(cancel) {
            return None;
        }
        let mut sum = 0.0;
        for index in lag..onset.len() {
            sum += onset[index] * onset[index - lag];
        }
        scores.push(sum);
        if sum > best_score {
            best_score = sum;
            best_lag = lag;
        }
    }
    if best_lag == 0 || best_score <= 1e-12 {
        return Some((None, 0.0));
    }
    let mean = scores.iter().sum::<f64>() / scores.len().max(1) as f64;
    let confidence = ((best_score / (mean * 3.0).max(1e-12)) as f32).clamp(0.0, 1.0);
    let mut bpm = frame_rate * 60.0 / best_lag as f64;
    if bpm < 80.0 {
        bpm *= 2.0;
    } else if bpm > 180.0 {
        bpm /= 2.0;
    }
    Some(
        if bpm.is_finite() && (50.0..=220.0).contains(&bpm) && confidence > 0.05 {
            (Some(bpm), confidence)
        } else {
            (None, confidence)
        },
    )
}

/// Energy envelope sampled at 50 Hz used for intro/outro cue heuristics.
#[must_use]
pub fn energy_envelope(samples: &[f32], sample_rate: u32) -> Vec<f32> {
    energy_envelope_cancellable(samples, sample_rate, None).unwrap_or_default()
}

fn energy_envelope_cancellable(
    samples: &[f32],
    sample_rate: u32,
    cancel: Option<&AtomicBool>,
) -> Option<Vec<f32>> {
    let hop = ((sample_rate as f64 / 50.0).round() as usize).max(1);
    let mut env = Vec::new();
    let mut energy = 0.0_f64;
    let mut count = 0_usize;
    for (index, &sample) in samples.iter().enumerate() {
        if index.is_multiple_of(CANCELLATION_CHECK_SAMPLES) && is_cancelled(cancel) {
            return None;
        }
        let value = if sample.is_finite() {
            f64::from(sample)
        } else {
            0.0
        };
        energy += value * value;
        count += 1;
        if count >= hop {
            env.push(((energy / count as f64).sqrt() * 4.0).clamp(0.0, 1.0) as f32);
            energy = 0.0;
            count = 0;
        }
    }
    (!is_cancelled(cancel)).then_some(env)
}

/// Returns heuristic intro/outro cue times (seconds) from an energy envelope.
#[must_use]
pub fn heuristic_cues(samples: &[f32], sample_rate: u32) -> (Option<f64>, Option<f64>) {
    heuristic_cues_cancellable(samples, sample_rate, None).unwrap_or((None, None))
}

/// Like [`heuristic_cues`], returning `None` when cancellation is requested before completion.
#[must_use]
pub fn heuristic_cues_cancellable(
    samples: &[f32],
    sample_rate: u32,
    cancel: Option<&AtomicBool>,
) -> Option<(Option<f64>, Option<f64>)> {
    let env = energy_envelope_cancellable(samples, sample_rate, cancel)?;
    if env.len() < 100 {
        return Some((None, None));
    }
    let mut sorted = env.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    if is_cancelled(cancel) {
        return None;
    }
    let reference = sorted[(sorted.len() * 95 / 100).min(sorted.len() - 1)].max(0.02);
    let threshold = reference * 0.55;
    let sustain_frames = 25; // 0.5 s at 50 Hz
    let mut run = 0_usize;
    let mut intro = None;
    for (index, &value) in env.iter().enumerate() {
        if index.is_multiple_of(512) && is_cancelled(cancel) {
            return None;
        }
        if value >= threshold {
            run += 1;
            if run >= sustain_frames {
                intro = Some((index.saturating_sub(sustain_frames - 1)) as f64 / 50.0);
                break;
            }
        } else {
            run = 0;
        }
    }
    let mut run = 0_usize;
    let mut outro = None;
    for (index, &value) in env.iter().enumerate().rev() {
        if index.is_multiple_of(512) && is_cancelled(cancel) {
            return None;
        }
        if value >= threshold {
            run += 1;
            if run >= sustain_frames {
                outro = Some((index + sustain_frames - 1) as f64 / 50.0);
                break;
            }
        } else {
            run = 0;
        }
    }
    if is_cancelled(cancel) {
        return None;
    }
    Some((intro, outro))
}

/// Snap a timestamp to the nearest supplied beat/downbeat timestamp.
#[must_use]
pub fn snap_to_grid(time: f64, grid: &[f32]) -> f64 {
    grid.iter()
        .copied()
        .filter(|value| value.is_finite())
        .min_by(|a, b| {
            (f64::from(*a) - time)
                .abs()
                .total_cmp(&(f64::from(*b) - time).abs())
        })
        .map_or(time, f64::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn click_track(bpm: f64, seconds: f64, sample_rate: u32) -> Vec<f32> {
        let len = (seconds * f64::from(sample_rate)) as usize;
        let mut samples = vec![0.0_f32; len];
        let beat_samples = (60.0 / bpm * f64::from(sample_rate)) as usize;
        let mut position = 0;
        while position < len {
            for offset in 0..80.min(len - position) {
                let env = (-(offset as f32) / 15.0).exp();
                samples[position + offset] = env * 0.8 * (offset as f32 * 0.25).sin();
            }
            position += beat_samples;
        }
        samples
    }

    #[test]
    fn dsp_features_find_tempo_on_click_track() {
        let samples = click_track(120.0, 8.0, 32_000);
        let features = analyze_mono(&samples, 32_000);
        let bpm = features.bpm.expect("tempo estimated");
        assert!((bpm - 120.0).abs() < 6.0, "bpm was {bpm}");
        assert!(features.energy > 0.0);
        assert!(features.duration_secs > 7.5);
    }

    #[test]
    fn dsp_handles_silence_without_panicking() {
        let features = analyze_mono(&[0.0; 32_000], 32_000);
        assert_eq!(features.energy, 0.0);
        assert!(features.bpm.is_none());
    }

    #[test]
    fn cancellable_dsp_stages_stop_when_flagged() {
        let cancel = AtomicBool::new(true);
        let samples = click_track(120.0, 8.0, 32_000);
        assert!(analyze_mono_cancellable(&samples, 32_000, Some(&cancel)).is_none());
        assert!(heuristic_cues_cancellable(&samples, 32_000, Some(&cancel)).is_none());
        assert!(analyze_mono_cancellable(&samples, 32_000, None).is_some());
    }
}
