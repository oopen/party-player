//! Pure fade envelopes shared by every playback backend (desktop and Android).
//!
//! Party-player always fades: a track starts with a fade-in and ends (naturally, after a skip
//! vote, a host override or an error) with a fade-out. This module computes the gain envelope
//! without touching audio hardware so it can be tested offline.

use serde::{Deserialize, Serialize};

/// Shape of a fade curve on a normalized `0.0..=1.0` progress axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FadeCurve {
    /// Linear amplitude ramp.
    Linear,
    /// Smooth raised-cosine ramp (default for fade-in / fade-out to silence).
    #[default]
    RaisedCosine,
    /// Equal-power ramp (sine quarter-wave), used for crossfades.
    EqualPower,
}

impl FadeCurve {
    /// Returns a gain in `0.0..=1.0` for a normalized progress in `0.0..=1.0`.
    #[must_use]
    pub fn gain(self, progress: f64) -> f64 {
        let progress = progress.clamp(0.0, 1.0);
        match self {
            Self::Linear => progress,
            Self::RaisedCosine => 0.5 - 0.5 * (std::f64::consts::PI * progress).cos(),
            Self::EqualPower => (std::f64::consts::FRAC_PI_2 * progress).sin(),
        }
    }
}

/// Gain envelope for one track of known duration.
///
/// The envelope is the product of an optional fade-in (at the start) and an optional fade-out
/// (at the end). Invalid or negative values are sanitized to zero; a non-positive duration
/// yields silence.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FadeEnvelope {
    /// Total track duration in seconds.
    pub duration_secs: f64,
    /// Fade-in duration in seconds (0 disables the fade-in).
    pub fade_in_secs: f64,
    /// Fade-out duration in seconds (0 disables the fade-out).
    pub fade_out_secs: f64,
    /// Curve applied to both fades.
    pub curve: FadeCurve,
}

impl FadeEnvelope {
    /// Creates a sanitized envelope.
    #[must_use]
    pub fn new(
        duration_secs: f64,
        fade_in_secs: f64,
        fade_out_secs: f64,
        curve: FadeCurve,
    ) -> Self {
        Self {
            duration_secs: sanitize(duration_secs),
            fade_in_secs: sanitize(fade_in_secs),
            fade_out_secs: sanitize(fade_out_secs),
            curve,
        }
    }

    /// Default envelope: 1.5 s fade-in, 2.0 s fade-out, raised-cosine curve.
    #[must_use]
    pub fn default_for(duration_secs: f64) -> Self {
        Self::new(duration_secs, 1.5, 2.0, FadeCurve::RaisedCosine)
    }

    /// Computes the gain at `position_secs` on the track timeline.
    #[must_use]
    pub fn gain_at(&self, position_secs: f64) -> f64 {
        if !position_secs.is_finite() || self.duration_secs <= 0.0 {
            return 0.0;
        }
        let position = position_secs.clamp(0.0, self.duration_secs);
        let mut gain = 1.0;

        let fade_in = self.fade_in_secs.min(self.duration_secs);
        if fade_in > 0.0 && position < fade_in {
            gain *= self.curve.gain(position / fade_in);
        }

        let fade_out = self.fade_out_secs.min(self.duration_secs);
        if fade_out > 0.0 {
            let remaining = self.duration_secs - position;
            if remaining < fade_out {
                gain *= self.curve.gain(remaining / fade_out);
            }
        }

        gain.clamp(0.0, 1.0)
    }

    /// Returns `true` when the envelope reaches full gain (1.0) somewhere in its middle.
    #[must_use]
    pub fn has_full_gain_plateau(&self) -> bool {
        self.duration_secs > 0.0
            && self.fade_in_secs.min(self.duration_secs)
                + self.fade_out_secs.min(self.duration_secs)
                < self.duration_secs
    }
}

fn sanitize(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_endpoints_and_monotonicity() {
        for curve in [
            FadeCurve::Linear,
            FadeCurve::RaisedCosine,
            FadeCurve::EqualPower,
        ] {
            assert!((curve.gain(0.0) - 0.0).abs() < 1e-12);
            assert!((curve.gain(1.0) - 1.0).abs() < 1e-12);
            assert!((curve.gain(-1.0) - 0.0).abs() < 1e-12);
            assert!((curve.gain(2.0) - 1.0).abs() < 1e-12);
            let mut previous = 0.0;
            for step in 0..=100 {
                let current = curve.gain(f64::from(step) / 100.0);
                assert!(current >= previous - 1e-12);
                assert!((0.0..=1.0).contains(&current));
                previous = current;
            }
        }
    }

    #[test]
    fn equal_power_pair_is_complementary() {
        for step in 0..=100 {
            let progress = f64::from(step) / 100.0;
            let up = FadeCurve::EqualPower.gain(progress);
            let down = FadeCurve::EqualPower.gain(1.0 - progress);
            assert!((up * up + down * down - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn track_starts_at_zero_and_ends_at_zero() {
        let envelope = FadeEnvelope::default_for(180.0);
        assert_eq!(envelope.gain_at(0.0), 0.0);
        assert_eq!(envelope.gain_at(180.0), 0.0);
        assert!(envelope.gain_at(90.0) > 0.999);
    }

    #[test]
    fn fade_in_and_out_windows_have_expected_gain() {
        let envelope = FadeEnvelope::new(10.0, 2.0, 4.0, FadeCurve::Linear);
        assert!((envelope.gain_at(1.0) - 0.5).abs() < 1e-12);
        assert!((envelope.gain_at(2.0) - 1.0).abs() < 1e-12);
        assert!((envelope.gain_at(4.0) - 1.0).abs() < 1e-12);
        // Fade-out spans 6..=10s; at 8s there is 2s remaining out of 4s.
        assert!((envelope.gain_at(8.0) - 0.5).abs() < 1e-12);
        assert!((envelope.gain_at(9.0) - 0.25).abs() < 1e-12);
    }

    #[test]
    fn overlapping_fades_multiply_and_never_exceed_one() {
        let envelope = FadeEnvelope::new(4.0, 3.0, 3.0, FadeCurve::RaisedCosine);
        for step in 0..=40 {
            let gain = envelope.gain_at(f64::from(step) / 10.0);
            assert!((0.0..=1.0).contains(&gain));
        }
        assert_eq!(envelope.gain_at(0.0), 0.0);
        assert_eq!(envelope.gain_at(4.0), 0.0);
        assert!(!envelope.has_full_gain_plateau());
        assert!(FadeEnvelope::default_for(180.0).has_full_gain_plateau());
    }

    #[test]
    fn fades_longer_than_track_are_clamped() {
        let envelope = FadeEnvelope::new(3.0, 30.0, 30.0, FadeCurve::Linear);
        assert_eq!(envelope.gain_at(0.0), 0.0);
        assert_eq!(envelope.gain_at(3.0), 0.0);
        assert!((envelope.gain_at(1.5) - 0.25).abs() < 1e-12);
    }

    #[test]
    fn invalid_inputs_are_sanitized() {
        let envelope = FadeEnvelope::new(f64::NAN, -5.0, f64::INFINITY, FadeCurve::Linear);
        assert_eq!(envelope.duration_secs, 0.0);
        assert_eq!(envelope.fade_in_secs, 0.0);
        assert_eq!(envelope.fade_out_secs, 0.0);
        assert_eq!(envelope.gain_at(0.0), 0.0);
        assert_eq!(envelope.gain_at(f64::NAN), 0.0);

        let envelope = FadeEnvelope::new(10.0, 0.0, 0.0, FadeCurve::Linear);
        assert_eq!(envelope.gain_at(5.0), 1.0);
        assert_eq!(envelope.gain_at(-1.0), 1.0);
        assert_eq!(envelope.gain_at(11.0), 1.0);
    }
}
