//! Pure-Rust musical key estimation.
//!
//! A lightweight chroma extractor computes Goertzel magnitudes at equal-tempered pitch
//! frequencies, folds them into 12 pitch classes, and correlates the resulting vector with
//! Krumhansl-Schmuckler major/minor key profiles. No external dependencies are required.

const MIN_KEY_CONFIDENCE: f32 = 0.45;

const PITCH_CLASSES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

const KRUMHANSL_MAJOR: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const KRUMHANSL_MINOR: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// Camelot wheel codes for major keys indexed by pitch class (C = 0).
const CAMELOT_MAJOR: [&str; 12] = [
    "8B", "3B", "10B", "5B", "12B", "7B", "2B", "9B", "4B", "11B", "6B", "1B",
];
/// Camelot wheel codes for minor keys indexed by pitch class (C = 0).
const CAMELOT_MINOR: [&str; 12] = [
    "5A", "12A", "7A", "2A", "9A", "4A", "11A", "6A", "1A", "8A", "3A", "10A",
];

/// Estimated key with names and confidence in `0.0..=1.0`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeyEstimate {
    pub key_name: String,
    pub camelot: String,
    pub confidence: f32,
}

/// Returns the Camelot wheel code for a pitch-class root and major/minor mode.
pub(crate) fn camelot_code(root: usize, minor: bool) -> &'static str {
    let index = root % 12;
    if minor {
        CAMELOT_MINOR[index]
    } else {
        CAMELOT_MAJOR[index]
    }
}

/// Returns a human-readable key name such as `A minor` or `C major`.
pub(crate) fn key_name(root: usize, minor: bool) -> String {
    format!(
        "{} {}",
        PITCH_CLASSES[root % 12],
        if minor { "minor" } else { "major" }
    )
}

/// Estimates the musical key from one or more mono analysis windows.
///
/// Returns `None` when no usable window exists or the best profile correlation is below the
/// confidence threshold, so ambiguous tracks do not receive a misleading key.
pub(crate) fn detect_key(windows: &[Vec<f32>], sample_rate: u32) -> Option<KeyEstimate> {
    if windows.is_empty() || sample_rate == 0 {
        return None;
    }
    let mut chroma = [0.0_f64; 12];
    let mut used = 0_usize;
    for window in windows {
        // Ignore very short fragments; they do not give enough frequency resolution.
        if window.len() < (sample_rate as usize / 4).max(256) {
            continue;
        }
        let Some(window_chroma) = chroma_for_window(window, sample_rate) else {
            continue;
        };
        let sum: f64 = window_chroma.iter().sum();
        if !sum.is_finite() || sum <= 0.0 {
            continue;
        }
        for (accumulator, value) in chroma.iter_mut().zip(window_chroma) {
            *accumulator += value / sum;
        }
        used += 1;
    }
    if used == 0 {
        return None;
    }
    let sum: f64 = chroma.iter().sum();
    if sum <= 0.0 {
        return None;
    }
    for value in &mut chroma {
        *value /= sum;
    }

    let mut best: Option<(f64, usize, bool)> = None;
    for root in 0..12 {
        for minor in [false, true] {
            let profile = if minor {
                &KRUMHANSL_MINOR
            } else {
                &KRUMHANSL_MAJOR
            };
            let correlation = profile_correlation(&chroma, profile, root);
            if correlation.is_finite()
                && best
                    .as_ref()
                    .is_none_or(|(current, _, _)| correlation > *current)
            {
                best = Some((correlation, root, minor));
            }
        }
    }
    let (correlation, root, minor) = best?;
    let confidence = correlation.clamp(0.0, 1.0) as f32;
    if confidence < MIN_KEY_CONFIDENCE {
        return None;
    }
    Some(KeyEstimate {
        key_name: key_name(root, minor),
        camelot: camelot_code(root, minor).to_owned(),
        confidence,
    })
}

fn profile_correlation(chroma: &[f64; 12], profile: &[f64; 12], root: usize) -> f64 {
    let chroma_mean = chroma.iter().sum::<f64>() / 12.0;
    let profile_mean = profile.iter().sum::<f64>() / 12.0;
    let mut numerator = 0.0_f64;
    let mut chroma_var = 0.0_f64;
    let mut profile_var = 0.0_f64;
    for (pitch_class, &chroma_value) in chroma.iter().enumerate() {
        // Rotate the profile so its first entry is the candidate tonic.
        let profile_index = (pitch_class + 12 - root % 12) % 12;
        let a = chroma_value - chroma_mean;
        let b = profile[profile_index] - profile_mean;
        numerator += a * b;
        chroma_var += a * a;
        profile_var += b * b;
    }
    let denominator = (chroma_var * profile_var).sqrt();
    if denominator <= f64::EPSILON {
        0.0
    } else {
        numerator / denominator
    }
}

fn chroma_for_window(samples: &[f32], sample_rate: u32) -> Option<[f64; 12]> {
    // Decimate to roughly 8 kHz by block averaging. This keeps the Goertzel pass cheap while
    // retaining enough bandwidth for chord tones and their low harmonics.
    let target_rate = 8_000_usize;
    let decimation = (sample_rate as usize / target_rate).max(1);
    let effective_rate = f64::from(sample_rate) / decimation as f64;
    let frame_count = samples.len() / decimation;
    if frame_count < 256 {
        return None;
    }
    let mut mono = Vec::with_capacity(frame_count);
    for frame in samples.chunks_exact(decimation).take(frame_count) {
        let mut sum = 0.0_f64;
        for &sample in frame {
            if sample.is_finite() {
                sum += f64::from(sample);
            }
        }
        mono.push(sum / decimation as f64);
    }
    if mono.iter().all(|value| value.abs() <= 1.0e-9) {
        return None;
    }
    // Hann window reduces spectral leakage between neighbouring semitones.
    let last_index = mono.len().saturating_sub(1).max(1) as f64;
    for (index, value) in mono.iter_mut().enumerate() {
        let phase = 2.0 * std::f64::consts::PI * index as f64 / last_index;
        let window = 0.5 - 0.5 * phase.cos();
        *value *= window;
    }

    let mut chroma = [0.0_f64; 12];
    // Cover A2 (110 Hz) through C6 (~1046 Hz), i.e. midi notes 45..=84.
    for midi in 45_u32..=84 {
        let frequency = 440.0 * 2.0_f64.powf((f64::from(midi) - 69.0) / 12.0);
        if frequency >= effective_rate * 0.45 {
            continue;
        }
        let omega = 2.0 * std::f64::consts::PI * frequency / effective_rate;
        let coefficient = 2.0 * omega.cos();
        let mut s_prev = 0.0_f64;
        let mut s_prev2 = 0.0_f64;
        for &sample in &mono {
            let s = sample + coefficient * s_prev - s_prev2;
            s_prev2 = s_prev;
            s_prev = s;
        }
        let power = s_prev * s_prev + s_prev2 * s_prev2 - coefficient * s_prev * s_prev2;
        if power.is_finite() && power > 0.0 {
            chroma[(midi % 12) as usize] += power.sqrt();
        }
    }
    Some(chroma)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(frequencies: &[f32], seconds: f32, sample_rate: u32) -> Vec<f32> {
        let len = (seconds * sample_rate as f32) as usize;
        (0..len)
            .map(|index| {
                let t = index as f32 / sample_rate as f32;
                frequencies
                    .iter()
                    .map(|frequency| 0.25 * (2.0 * std::f32::consts::PI * frequency * t).sin())
                    .sum()
            })
            .collect()
    }

    #[test]
    fn camelot_and_key_names_match_standard_wheel() {
        assert_eq!(camelot_code(0, false), "8B");
        assert_eq!(key_name(0, false), "C major");
        assert_eq!(camelot_code(9, true), "8A");
        assert_eq!(key_name(9, true), "A minor");
        assert_eq!(camelot_code(11, false), "1B");
        assert_eq!(camelot_code(8, true), "1A");
        assert_eq!(camelot_code(3, false), "5B");
        assert_eq!(camelot_code(0, true), "5A");
    }

    #[test]
    fn detects_synthetic_major_and_minor_chords() {
        let sample_rate = 32_000;
        // C major triad: C4, E4, G4.
        let c_major = chord(&[261.63, 329.63, 392.0], 2.0, sample_rate);
        let estimate = detect_key(std::slice::from_ref(&c_major), sample_rate)
            .expect("C major triad should be detected");
        assert_eq!(estimate.key_name, "C major");
        assert_eq!(estimate.camelot, "8B");
        assert!(estimate.confidence >= MIN_KEY_CONFIDENCE);

        // A minor triad: A3, C4, E4.
        let a_minor = chord(&[220.0, 261.63, 329.63], 2.0, sample_rate);
        let estimate = detect_key(std::slice::from_ref(&a_minor), sample_rate)
            .expect("A minor triad should be detected");
        assert_eq!(estimate.key_name, "A minor");
        assert_eq!(estimate.camelot, "8A");

        let silent = vec![0.0_f32; sample_rate as usize];
        assert!(detect_key(std::slice::from_ref(&silent), sample_rate).is_none());
    }
}
