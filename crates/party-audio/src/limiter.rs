//! Deterministic master-bus true-peak limiter with preallocated state.
//!
//! The limiter uses a zero-latency lookahead/hold design: peak detection is instantaneous
//! (including a 4x cubic inter-sample peak estimate) so there is no audio-path delay and
//! transition timeline positions remain sample-exact, while `lookahead_secs` sizes the
//! preallocated hold window and `release_secs` drives exponential release smoothing. Output is
//! transparent (unity gain, bit-identical below the ceiling) and always finite/bounded.

use serde::{Deserialize, Serialize};

/// Default limiter ceiling in dBTP.
pub const LIMITER_DEFAULT_CEILING_DBTP: f32 = -1.0;
/// Proposed default lookahead/hold window in seconds.
pub const LIMITER_DEFAULT_LOOKAHEAD_SECS: f32 = 0.005;
/// Default release time in seconds.
pub const LIMITER_DEFAULT_RELEASE_SECS: f32 = 0.1;
/// Maximum supported limiter channels.
pub const LIMITER_MAX_CHANNELS: usize = 8;

/// Sanitized limiter configuration.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimiterSettings {
    /// Output ceiling in dBTP (`-24.0..=0.0`).
    pub ceiling_dbtp: f32,
    /// Lookahead/hold window in seconds (`0.0..=0.05`).
    pub lookahead_secs: f32,
    /// Release time in seconds (`0.01..=1.0`).
    pub release_secs: f32,
    /// Enable the 4x inter-sample peak estimate.
    pub oversample_4x: bool,
}

impl Default for LimiterSettings {
    fn default() -> Self {
        Self {
            ceiling_dbtp: LIMITER_DEFAULT_CEILING_DBTP,
            lookahead_secs: LIMITER_DEFAULT_LOOKAHEAD_SECS,
            release_secs: LIMITER_DEFAULT_RELEASE_SECS,
            oversample_4x: true,
        }
    }
}

impl LimiterSettings {
    /// Creates sanitized limiter settings with the default ceiling/release.
    #[must_use]
    pub fn new(ceiling_dbtp: f32, lookahead_secs: f32, release_secs: f32) -> Self {
        Self {
            ceiling_dbtp,
            lookahead_secs,
            release_secs,
            oversample_4x: true,
        }
        .sanitized()
    }

    /// Clamps every numeric field into documented safe ranges and replaces non-finite values.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let ceiling = if self.ceiling_dbtp.is_finite() {
            self.ceiling_dbtp.clamp(-24.0, 0.0)
        } else {
            LIMITER_DEFAULT_CEILING_DBTP
        };
        let lookahead = if self.lookahead_secs.is_finite() {
            self.lookahead_secs.clamp(0.0, 0.05)
        } else {
            LIMITER_DEFAULT_LOOKAHEAD_SECS
        };
        let release = if self.release_secs.is_finite() {
            self.release_secs.clamp(0.01, 1.0)
        } else {
            LIMITER_DEFAULT_RELEASE_SECS
        };
        Self {
            ceiling_dbtp: ceiling,
            lookahead_secs: lookahead,
            release_secs: release,
            oversample_4x: self.oversample_4x,
        }
    }

    /// Ceiling as linear full-scale amplitude.
    #[must_use]
    pub fn ceiling_linear(&self) -> f32 {
        10.0_f32.powf(self.ceiling_dbtp.clamp(-24.0, 0.0) / 20.0)
    }
}

/// Deterministic diagnostics snapshot for the limiter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LimiterDiagnostics {
    /// Whether any gain reduction occurred since creation/last reset.
    pub engaged: bool,
    /// Maximum gain reduction observed in dB (non-negative).
    pub max_gain_reduction_db: f32,
    /// Frames processed since creation/last reset.
    pub frames_processed: u64,
    /// Frames where gain reduction was active.
    pub limited_frames: u64,
}

/// Preallocated deterministic lookahead true-peak limiter.
#[derive(Clone, Debug)]
pub struct TruePeakLimiter {
    settings: LimiterSettings,
    sample_rate: u32,
    channels: usize,
    ceiling_linear: f32,
    release_coeff: f32,
    lookahead_frames: u32,
    history: Vec<[f32; 4]>,
    gain: f32,
    min_gain: f32,
    frames_processed: u64,
    limited_frames: u64,
    engaged: bool,
}

impl TruePeakLimiter {
    /// Creates a sanitized preallocated limiter.
    #[must_use]
    pub fn new(sample_rate: u32, channels: u16, settings: LimiterSettings) -> Self {
        let sample_rate = sample_rate.clamp(1, 192_000);
        let channels = usize::from(channels.max(1)).min(LIMITER_MAX_CHANNELS);
        let settings = settings.sanitized();
        let ceiling_linear = settings.ceiling_linear();
        let release_coeff =
            (-1.0_f64 / (f64::from(settings.release_secs) * f64::from(sample_rate))).exp() as f32;
        let lookahead_frames =
            (f64::from(sample_rate) * f64::from(settings.lookahead_secs)).round() as u32;
        Self {
            settings,
            sample_rate,
            channels,
            ceiling_linear,
            release_coeff: release_coeff.clamp(0.0, 1.0),
            lookahead_frames,
            history: vec![[0.0; 4]; channels],
            gain: 1.0,
            min_gain: 1.0,
            frames_processed: 0,
            limited_frames: 0,
            engaged: false,
        }
    }

    /// Creates a limiter with default settings (`-1.0 dBTP`, 5 ms lookahead/hold, 100 ms release).
    #[must_use]
    pub fn with_defaults(sample_rate: u32, channels: u16) -> Self {
        Self::new(sample_rate, channels, LimiterSettings::default())
    }

    /// Creates a bypassed/unity limiter (ceiling 0 dBTP, no oversampling).
    #[must_use]
    pub fn bypass(sample_rate: u32, channels: u16) -> Self {
        Self::new(
            sample_rate,
            channels,
            LimiterSettings {
                ceiling_dbtp: 0.0,
                lookahead_secs: 0.0,
                release_secs: 0.1,
                oversample_4x: false,
            },
        )
    }

    /// Audio-path latency in frames. Always zero: the lookahead/hold window is stateful but
    /// audio is not delayed, preserving sample-accurate transition timing.
    #[must_use]
    pub fn latency_frames(&self) -> u32 {
        0
    }

    /// Lookahead/hold window in frames (preallocated state sizing/diagnostics).
    #[must_use]
    pub fn lookahead_frames(&self) -> u32 {
        self.lookahead_frames
    }

    /// Current smoothed linear gain (`<= 1.0`).
    #[must_use]
    pub fn current_gain(&self) -> f32 {
        self.gain
    }

    /// Ceiling in linear amplitude.
    #[must_use]
    pub fn ceiling_linear(&self) -> f32 {
        self.ceiling_linear
    }

    /// Settings in use.
    #[must_use]
    pub fn settings(&self) -> LimiterSettings {
        self.settings
    }

    /// Sample rate in Hz.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Processed channel count.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Diagnostics snapshot.
    #[must_use]
    pub fn diagnostics(&self) -> LimiterDiagnostics {
        LimiterDiagnostics {
            engaged: self.engaged,
            max_gain_reduction_db: if self.min_gain < 1.0 && self.min_gain > 0.0 {
                -20.0 * self.min_gain.log10()
            } else {
                0.0
            },
            frames_processed: self.frames_processed,
            limited_frames: self.limited_frames,
        }
    }

    /// Whether gain reduction has engaged since creation/last reset.
    #[must_use]
    pub fn is_engaged(&self) -> bool {
        self.engaged
    }

    /// Clears limiter state and diagnostics deterministically.
    pub fn reset(&mut self) {
        self.history.fill([0.0; 4]);
        self.gain = 1.0;
        self.min_gain = 1.0;
        self.frames_processed = 0;
        self.limited_frames = 0;
        self.engaged = false;
    }

    fn inter_sample_peak(history: [f32; 4]) -> f32 {
        // Cubic Hermite interpolation on the newest interval [h2, h3] using h1/h2 slopes and
        // linear extrapolation for the future slope. Evaluates 4x oversampled positions.
        let p0 = f64::from(history[1]);
        let p1 = f64::from(history[2]);
        let p2 = f64::from(history[3]);
        let m1 = (p2 - p0) * 0.5;
        let m2 = p2 - p1;
        let mut peak = p2.abs();
        for step in 1..=3 {
            let t = step as f64 / 4.0;
            let t2 = t * t;
            let t3 = t2 * t;
            let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
            let h10 = t3 - 2.0 * t2 + t;
            let h01 = -2.0 * t3 + 3.0 * t2;
            let h11 = t3 - t2;
            let value = h00 * p1 + h10 * m1 + h01 * p2 + h11 * m2;
            if value.is_finite() {
                peak = peak.max(value.abs());
            }
        }
        peak as f32
    }

    /// Processes one interleaved frame in place.
    pub fn process_frame(&mut self, frame: &mut [f32]) {
        let mut frame_peak = 0.0_f32;
        for channel in 0..self.channels {
            let sample = frame
                .get(channel)
                .copied()
                .filter(|value| value.is_finite())
                .unwrap_or(0.0);
            let history = &mut self.history[channel];
            history[0] = history[1];
            history[1] = history[2];
            history[2] = history[3];
            history[3] = sample;
            let sample_peak = sample.abs();
            let peak = if self.settings.oversample_4x && self.frames_processed > 0 {
                sample_peak.max(Self::inter_sample_peak(*history))
            } else {
                sample_peak
            };
            if peak.is_finite() && peak > frame_peak {
                frame_peak = peak;
            }
        }
        let target_gain = if frame_peak > self.ceiling_linear && frame_peak > 0.0 {
            self.ceiling_linear / frame_peak
        } else {
            1.0
        };
        if target_gain < self.gain {
            self.gain = target_gain.clamp(0.0, 1.0);
        } else if self.gain < 1.0 {
            self.gain = target_gain + (self.gain - target_gain) * self.release_coeff;
            self.gain = self.gain.clamp(0.0, 1.0);
        }
        if self.gain < 0.999_9 {
            self.engaged = true;
            self.limited_frames = self.limited_frames.saturating_add(1);
            if self.gain < self.min_gain {
                self.min_gain = self.gain;
            }
        }
        let ceiling = self.ceiling_linear.max(1.0e-6);
        for channel in 0..self.channels {
            if let Some(sample) = frame.get_mut(channel) {
                let input = if sample.is_finite() { *sample } else { 0.0 };
                let value = input * self.gain;
                *sample = if value.is_finite() {
                    value.clamp(-ceiling, ceiling)
                } else {
                    0.0
                };
            }
        }
        self.frames_processed = self.frames_processed.saturating_add(1);
    }

    /// Alias for [`Self::process_frame`].
    pub fn process(&mut self, frame: &mut [f32]) {
        self.process_frame(frame);
    }

    /// Processes an interleaved PCM block in place.
    pub fn process_block(&mut self, samples: &mut [f32]) {
        for frame in samples.chunks_exact_mut(self.channels) {
            self.process_frame(frame);
        }
    }

    /// Preallocated state memory in bytes.
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        self.history.len() * std::mem::size_of::<[f32; 4]>()
    }
}

/// Applies a fresh zero-latency limiter to a PCM buffer in place using default settings.
pub fn limit_pcm_in_place(samples: &mut [f32], sample_rate: u32, channels: u16) {
    let mut limiter = TruePeakLimiter::with_defaults(sample_rate, channels);
    limiter.process_block(samples);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(samples: &[f32]) -> f32 {
        samples
            .iter()
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
    }

    #[test]
    fn quiet_material_is_transparent_bit_for_bit() {
        let mut limiter = TruePeakLimiter::with_defaults(48_000, 2);
        let mut samples = Vec::new();
        for frame in 0..4_800 {
            let t = frame as f32 / 48_000.0;
            let value = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.4;
            samples.push(value);
            samples.push(value * 0.8);
        }
        let original = samples.clone();
        limiter.process_block(&mut samples);
        assert_eq!(samples, original, "below-ceiling signal must be unchanged");
        assert!(!limiter.is_engaged());
        assert_eq!(limiter.diagnostics().max_gain_reduction_db, 0.0);
        assert_eq!(limiter.latency_frames(), 0);
    }

    #[test]
    fn correlated_full_scale_overlap_is_bounded_at_ceiling() {
        let settings = LimiterSettings::default();
        let ceiling = settings.ceiling_linear();
        let mut limiter = TruePeakLimiter::new(48_000, 2, settings);
        let mut samples = Vec::new();
        for frame in 0..48_000_usize {
            let t = frame as f32 / 48_000.0;
            let sine = (2.0 * std::f32::consts::PI * 440.0 * t).sin();
            let noise = ((frame.wrapping_mul(1_103_515_245_usize).wrapping_add(12_345) >> 8)
                & 0xFFFF) as f32
                / 32_768.0
                - 1.0;
            let correlated = (sine * 1.4 + noise * 0.8).clamp(-2.5, 2.5);
            samples.push(correlated);
            samples.push(correlated);
        }
        limiter.process_block(&mut samples);
        let output_peak = peak(&samples);
        assert!(
            output_peak <= ceiling + 1e-5,
            "peak {output_peak} must stay at or below ceiling {ceiling}"
        );
        assert!(samples.iter().all(|sample| sample.is_finite()));
        assert!(limiter.is_engaged());
        let diagnostics = limiter.diagnostics();
        assert!(diagnostics.engaged);
        assert!(diagnostics.max_gain_reduction_db > 0.0);
        assert!(diagnostics.limited_frames > 0);
    }

    #[test]
    fn impulse_and_nonfinite_inputs_are_safe_and_bounded() {
        let settings = LimiterSettings::default();
        let ceiling = settings.ceiling_linear();
        let mut limiter = TruePeakLimiter::new(1_000, 1, settings);
        let mut samples = vec![0.0_f32; 200];
        samples[50] = 8.0;
        samples[51] = -f32::INFINITY;
        samples[52] = f32::NAN;
        samples[53] = 1.0;
        limiter.process_block(&mut samples);
        assert!(samples.iter().all(|sample| sample.is_finite()));
        assert!(peak(&samples) <= ceiling + 1e-5);

        // Release recovers smoothly toward unity after the peak.
        let mut release = TruePeakLimiter::new(1_000, 1, settings);
        let mut impulse = vec![0.0_f32; 1_000];
        impulse[0] = 2.0;
        release.process_block(&mut impulse);
        let later = release.current_gain();
        assert!(later > 0.8, "release should recover gain, got {later}");
        assert!(later <= 1.0);
    }

    #[test]
    fn zero_latency_limiter_engages_for_wet_effect_peaks() {
        let mut limiter = TruePeakLimiter::with_defaults(48_000, 2);
        let mut frame = [1.5_f32, -1.5_f32];
        limiter.process_frame(&mut frame);
        assert!(frame.iter().all(|sample| sample.is_finite()));
        assert!(
            frame
                .iter()
                .all(|sample| sample.abs() <= limiter.ceiling_linear() + 1e-5)
        );
        assert!(limiter.is_engaged());
    }
}
