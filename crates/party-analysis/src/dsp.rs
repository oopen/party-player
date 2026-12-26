//! Lightweight pure-Rust DSP features used as immediate and fallback analysis.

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
    if samples.is_empty() || sample_rate == 0 {
        return DspFeatures::default();
    }
    let rate = f64::from(sample_rate);
    let mut total_energy = 0.0_f64;
    let mut diff_energy = 0.0_f64;
    let mut bass_energy = 0.0_f64;
    let low_alpha = 1.0 - (-2.0 * std::f64::consts::PI * 180.0 / rate).exp();
    let mut low_state = 0.0_f64;
    let mut previous = 0.0_f64;
    for &sample in samples {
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
    let (bpm, bpm_confidence) = estimate_bpm(samples, sample_rate);
    DspFeatures {
        duration_secs: count / rate,
        energy,
        low_band_energy,
        brightness,
        bpm,
        bpm_confidence,
    }
}

fn estimate_bpm(samples: &[f32], sample_rate: u32) -> (Option<f64>, f32) {
    let hop = (sample_rate as usize / 50).max(1); // 20 ms at 50 Hz frames
    if samples.len() < hop * 100 {
        return (None, 0.0);
    }
    let mut envelope: Vec<f64> = Vec::new();
    let mut frame_energy = 0.0_f64;
    let mut frame_count = 0_usize;
    for &sample in samples {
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
    if envelope.len() < 50 {
        return (None, 0.0);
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
        return (None, 0.0);
    }
    let mut best_lag = 0_usize;
    let mut best_score = 0.0_f64;
    let mut scores = Vec::new();
    for lag in min_lag..=max_lag.min(onset.len() / 2) {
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
        return (None, 0.0);
    }
    let mean = scores.iter().sum::<f64>() / scores.len().max(1) as f64;
    let confidence = ((best_score / (mean * 3.0).max(1e-12)) as f32).clamp(0.0, 1.0);
    let mut bpm = frame_rate * 60.0 / best_lag as f64;
    if bpm < 80.0 {
        bpm *= 2.0;
    } else if bpm > 180.0 {
        bpm /= 2.0;
    }
    if bpm.is_finite() && (50.0..=220.0).contains(&bpm) && confidence > 0.05 {
        (Some(bpm), confidence)
    } else {
        (None, confidence)
    }
}

/// Energy envelope sampled at 50 Hz used for intro/outro cue heuristics.
#[must_use]
pub fn energy_envelope(samples: &[f32], sample_rate: u32) -> Vec<f32> {
    let hop = ((sample_rate as f64 / 50.0).round() as usize).max(1);
    let mut env = Vec::new();
    let mut energy = 0.0_f64;
    let mut count = 0_usize;
    for &sample in samples {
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
    env
}

/// Returns heuristic intro/outro cue times (seconds) from an energy envelope.
#[must_use]
pub fn heuristic_cues(samples: &[f32], sample_rate: u32) -> (Option<f64>, Option<f64>) {
    let env = energy_envelope(samples, sample_rate);
    if env.len() < 100 {
        return (None, None);
    }
    let mut sorted = env.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let reference = sorted[(sorted.len() * 95 / 100).min(sorted.len() - 1)].max(0.02);
    let threshold = reference * 0.55;
    let sustain_frames = 25; // 0.5 s at 50 Hz
    let mut run = 0_usize;
    let mut intro = None;
    for (index, &value) in env.iter().enumerate() {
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
    (intro, outro)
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
}
