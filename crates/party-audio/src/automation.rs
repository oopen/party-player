//! Pure Auto-DJ transition automation and biquad DSP.
//!
//! This module turns a [`TransitionDecision`] produced by `party_core::AutoDjDirector` into
//! deterministic, sample-clock-addressable per-deck automation:
//!
//! - outgoing/incoming gain envelopes (raised-cosine fades for sequential styles, equal-power
//!   crossfades for overlapping styles, short raised-cosine fades for `DownbeatCut`);
//! - bass-swap low-shelf automation (`biquad` 0.6.0 `LowShelf`): the incoming deck is cut before
//!   the swap point and the outgoing deck is cut after it;
//! - filter-sweep low-pass automation (`biquad` 0.6.0 `LowPass`): the outgoing deck's cutoff sweeps
//!   logarithmically from `low_pass_start_hz` to `low_pass_end_hz` across the overlap;
//! - high-pass-in automation (`biquad` 0.6.0 `HighPass`): the incoming deck's cutoff sweeps
//!   logarithmically from `high_pass_start_hz` to `high_pass_end_hz` across the overlap;
//! - echo-out automation: a per-channel feedback delay line on the outgoing deck adds a wet echo
//!   to the post-gain/post-filter dry signal, with the wet mix faded out during the last 80 ms
//!   before `outgoing_end_secs`.
//!
//! Time is measured on the outgoing track timeline (seconds from the outgoing track start) so
//! the same schedule can be rendered offline, driven by a desktop backend or driven by a future
//! Android renderer. No audio hardware, threads or clocks are touched here.

use std::sync::Arc;

use biquad::{Biquad, Coefficients, DirectForm1, Hertz, Q_BUTTERWORTH_F32, Type};
use party_core::autodj::{
    BASS_SWAP_AT_FRACTION, BASS_SWAP_CUT_DB, BASS_SWAP_LOW_SHELF_HZ, DELAY_DEFAULT_DAMPING_HZ,
    DELAY_DEFAULT_FEEDBACK, DELAY_DEFAULT_SECS, DELAY_DEFAULT_WET_MIX, DELAY_MAX_DAMPING_HZ,
    DELAY_MAX_FEEDBACK, DELAY_MAX_SECS, DELAY_MIN_DAMPING_HZ, DELAY_MIN_SECS, FILTER_DEFAULT_Q,
    FILTER_MAX_Q, FILTER_MIN_Q, FILTER_SWEEP_END_HZ, FILTER_SWEEP_START_HZ, REVERB_DEFAULT_DAMPING,
    REVERB_DEFAULT_ROOM_SIZE, REVERB_DEFAULT_TAIL_SECS, REVERB_DEFAULT_WET_MIX,
    REVERB_MAX_TAIL_SECS, REVERB_MIN_TAIL_SECS, RISER_DEFAULT_DURATION_SECS, RISER_DEFAULT_END_HZ,
    RISER_DEFAULT_GAIN_DB, RISER_DEFAULT_SEED, RISER_DEFAULT_START_HZ, RISER_MAX_DURATION_SECS,
    RISER_MAX_GAIN_DB, RISER_MAX_HZ, RISER_MIN_DURATION_SECS, RISER_MIN_GAIN_DB, RISER_MIN_HZ,
    SATURATION_DEFAULT_DRIVE_DB, SATURATION_DEFAULT_MIX, SATURATION_MAX_DRIVE_DB,
};
use party_core::{TransitionDecision, TransitionEffect, TransitionStyle};

use crate::control::ControlCurves;
use crate::effects::{
    DelayEffect, EFFECT_WET_FADE_OUT_SECS, ReverbEffect, RiserEffect, SaturationEffect,
};
use crate::fade::FadeCurve;

/// Safety fade used when a hand-crafted decision supplies a zero/negative fade duration, so the
/// engine never hard-cuts a deck. Decisions produced by the Auto-DJ Director already carry
/// explicit fade durations.
pub const MIN_SAFETY_FADE_SECS: f64 = 0.15;
/// Default outgoing deck fade-in when a transition playback starts from the beginning of a track.
pub const DEFAULT_OUTGOING_FADE_IN_SECS: f64 = 1.5;
/// Filter coefficients are retuned every 64 frames (~1.3 ms at 48 kHz) during a filter sweep
/// or high-pass sweep. Gain envelopes, bass-swap steps and echo processing are evaluated every
/// frame.
pub const FILTER_UPDATE_INTERVAL_FRAMES: u32 = 64;
/// Length of the wet-echo fade-out immediately before `outgoing_end_secs` (seconds).
pub const ECHO_WET_FADE_OUT_SECS: f64 = 0.08;

const MIN_CUTOFF_HZ: f32 = 10.0;
const MAX_CUTOFF_HZ: f32 = 24_000.0;
const HIGH_PASS_DEFAULT_START_HZ: f32 = FILTER_SWEEP_END_HZ as f32;
const HIGH_PASS_DEFAULT_END_HZ: f32 = FILTER_SWEEP_START_HZ as f32;
const ECHO_MIN_DELAY_SECS: f32 = 0.05;
const ECHO_MAX_DELAY_SECS: f32 = 2.0;
const ECHO_MAX_DELAY_LINE_SECS: f32 = 2.5;
const ECHO_DEFAULT_DELAY_SECS: f32 = 0.25;
const ECHO_DEFAULT_FEEDBACK: f32 = 0.35;
const ECHO_DEFAULT_WET_MIX: f32 = 0.35;
const ECHO_MAX_FEEDBACK: f32 = 0.9;

/// Identifies one of the two decks in a transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Deck {
    /// The outgoing (currently playing) track.
    Outgoing,
    /// The incoming (next) track.
    Incoming,
}

/// Sanitized bass-swap schedule derived from [`TransitionEffect::BassSwap`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BassSwapSchedule {
    /// Low-shelf cutoff in Hz.
    pub low_shelf_hz: f32,
    /// Low-shelf gain in dB (negative = cut).
    pub cut_db: f32,
    /// Fraction of the overlap at which the bass roles swap (`0.5` = midpoint).
    pub swap_at_fraction: f32,
    /// Start of the overlap window on the outgoing timeline (seconds).
    pub overlap_start_secs: f64,
    /// Length of the overlap window in seconds.
    pub overlap_secs: f64,
}

/// Sanitized filter-sweep schedule derived from [`TransitionEffect::FilterSweep`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilterSweepSchedule {
    /// Low-pass cutoff at the start of the overlap in Hz.
    pub low_pass_start_hz: f32,
    /// Low-pass cutoff at the end of the overlap in Hz.
    pub low_pass_end_hz: f32,
    /// Filter resonance Q (`0.5..=8.0`; Butterworth default preserves legacy behavior).
    pub resonance_q: f32,
    /// Start of the overlap window on the outgoing timeline (seconds).
    pub overlap_start_secs: f64,
    /// Length of the overlap window in seconds.
    pub overlap_secs: f64,
}

/// Sanitized high-pass-in schedule derived from [`TransitionEffect::HighPassIn`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighPassInSchedule {
    /// High-pass cutoff at the start of the overlap in Hz.
    pub high_pass_start_hz: f32,
    /// High-pass cutoff at the end of the overlap in Hz.
    pub high_pass_end_hz: f32,
    /// Filter resonance Q (`0.5..=8.0`; Butterworth default preserves legacy behavior).
    pub resonance_q: f32,
    /// Start of the overlap window on the outgoing timeline (seconds).
    pub overlap_start_secs: f64,
    /// Length of the overlap window in seconds.
    pub overlap_secs: f64,
}

/// Sanitized feedback delay schedule (general delay/ping-pong effect).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DelaySchedule {
    /// Delay time in seconds (`0.05..=2.0`).
    pub delay_secs: f32,
    /// Feedback amount (`0.0..=0.9`).
    pub feedback: f32,
    /// Wet mix (`0.0..=1.0`).
    pub wet_mix: f32,
    /// Stereo ping-pong cross-feed.
    pub ping_pong: bool,
    /// Damping cutoff in Hz.
    pub damping_hz: f32,
    /// Effect window start (outgoing timeline seconds).
    pub window_start_secs: f64,
    /// Effect window end (outgoing timeline seconds).
    pub window_end_secs: f64,
}

/// Sanitized reverb send schedule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbSchedule {
    /// Room size (`0.0..=1.0`).
    pub room_size: f32,
    /// Damping (`0.0..=1.0`).
    pub damping: f32,
    /// Wet mix (`0.0..=1.0`).
    pub wet_mix: f32,
    /// Bounded tail in seconds.
    pub tail_secs: f32,
    /// Effect window start (outgoing timeline seconds).
    pub window_start_secs: f64,
    /// Effect window end (outgoing timeline seconds).
    pub window_end_secs: f64,
}

/// Sanitized saturation schedule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SaturationSchedule {
    /// Drive in dB (`0.0..=18.0`).
    pub drive_db: f32,
    /// Dry/wet mix (`0.0..=1.0`).
    pub mix: f32,
    /// Fixed 2x oversampling.
    pub oversample: bool,
    /// Effect window start (outgoing timeline seconds).
    pub window_start_secs: f64,
    /// Effect window end (outgoing timeline seconds).
    pub window_end_secs: f64,
}

/// Sanitized riser schedule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiserSchedule {
    /// Bounded duration in seconds.
    pub duration_secs: f32,
    /// Start sweep frequency in Hz.
    pub start_hz: f32,
    /// End sweep frequency in Hz.
    pub end_hz: f32,
    /// Gain in dB.
    pub gain_db: f32,
    /// Deterministic seed.
    pub seed: u32,
    /// Effect window start (outgoing timeline seconds).
    pub window_start_secs: f64,
    /// Effect window end (outgoing timeline seconds).
    pub window_end_secs: f64,
}

/// Sanitized echo-out schedule derived from [`TransitionEffect::EchoOut`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EchoOutSchedule {
    /// Delay line length in seconds (`0.05..=2.0`).
    pub delay_secs: f32,
    /// Delay feedback amount (`0.0..=0.9`).
    pub feedback: f32,
    /// Wet echo mix (`0.0..=1.0`).
    pub wet_mix: f32,
    /// Start of the overlap window on the outgoing timeline (seconds).
    pub overlap_start_secs: f64,
    /// Length of the overlap window in seconds.
    pub overlap_secs: f64,
}

/// Deterministic Auto-DJ transition automation for both decks.
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionAutomation {
    style: TransitionStyle,
    outgoing_start_secs: f64,
    outgoing_end_secs: f64,
    incoming_play_at_secs: f64,
    incoming_start_secs: f64,
    overlap_secs: f64,
    fade_in_secs: f64,
    outgoing_fade_in_secs: f64,
    bass_swap: Option<BassSwapSchedule>,
    filter_sweep: Option<FilterSweepSchedule>,
    high_pass_in: Option<HighPassInSchedule>,
    echo_out: Option<EchoOutSchedule>,
    delay: Option<DelaySchedule>,
    reverb: Option<ReverbSchedule>,
    saturation: Option<SaturationSchedule>,
    riser: Option<RiserSchedule>,
    curve: FadeCurve,
}

impl TransitionAutomation {
    /// Builds automation from a Director decision (outgoing fade-in disabled; use
    /// [`Self::with_outgoing_fade_in`] to add a track-start fade).
    ///
    /// Invalid or inconsistent timing is sanitized deterministically:
    /// - non-finite/negative values become zero;
    /// - `outgoing_end_secs` is never before `outgoing_start_secs`;
    /// - sequential styles (`FadeOutIn`, `BeatAlignedFade`, `DownbeatCut`) always have zero
    ///   overlap and start the incoming deck exactly when the outgoing deck reaches silence;
    /// - overlapping styles clamp `incoming_play_at_secs` into the outgoing fade-out window and
    ///   derive the effective overlap from it;
    /// - a zero/negative fade duration is replaced by a safety fade
    ///   ([`MIN_SAFETY_FADE_SECS`], or the full overlap for a crossfade) so playback never
    ///   hard-cuts.
    #[must_use]
    pub fn new(decision: &TransitionDecision) -> Self {
        let style = decision.style;
        let overlapping_style = is_overlapping_style(style);
        let mut outgoing_start_secs = sanitize_secs(decision.outgoing_start_secs);
        let outgoing_end_secs = sanitize_secs(decision.outgoing_end_secs).max(outgoing_start_secs);

        let requested_fade_out = outgoing_end_secs - outgoing_start_secs;
        if outgoing_end_secs > 0.0 && requested_fade_out <= 0.0 {
            let safety = MIN_SAFETY_FADE_SECS.min(outgoing_end_secs);
            outgoing_start_secs = (outgoing_end_secs - safety).max(0.0);
        }

        let (incoming_play_at_secs, overlap_secs) = if overlapping_style {
            let play_at = sanitize_secs(decision.incoming_play_at_secs)
                .clamp(outgoing_start_secs, outgoing_end_secs);
            (play_at, (outgoing_end_secs - play_at).max(0.0))
        } else {
            (outgoing_end_secs, 0.0)
        };

        let raw_fade_in = sanitize_secs(decision.fade_in_secs);
        let fade_in_secs = if raw_fade_in > 0.0 {
            raw_fade_in
        } else if overlap_secs > 0.0 {
            overlap_secs
        } else {
            MIN_SAFETY_FADE_SECS
        };

        let bass_swap = if overlap_secs > 0.0 {
            decision.effects.iter().find_map(|effect| match effect {
                TransitionEffect::BassSwap {
                    low_shelf_hz,
                    cut_db,
                    swap_at_fraction,
                } => Some(sanitize_bass_swap(
                    *low_shelf_hz,
                    *cut_db,
                    *swap_at_fraction,
                    incoming_play_at_secs,
                    overlap_secs,
                )),
                _ => None,
            })
        } else {
            None
        };
        let filter_sweep = if overlap_secs > 0.0 {
            let resonant = decision.effects.iter().find_map(|effect| match effect {
                TransitionEffect::ResonantFilterSweep {
                    low_pass_start_hz,
                    low_pass_end_hz,
                    resonance_q,
                } => Some((
                    *low_pass_start_hz as f32,
                    *low_pass_end_hz as f32,
                    *resonance_q,
                )),
                _ => None,
            });
            let legacy = decision.effects.iter().find_map(|effect| match effect {
                TransitionEffect::FilterSweep {
                    low_pass_start_hz,
                    low_pass_end_hz,
                } => Some((
                    *low_pass_start_hz as f32,
                    *low_pass_end_hz as f32,
                    FILTER_DEFAULT_Q,
                )),
                _ => None,
            });
            resonant.or(legacy).map(|(start, end, q)| {
                sanitize_filter_sweep(start, end, q, incoming_play_at_secs, overlap_secs)
            })
        } else {
            None
        };
        let high_pass_in = if overlap_secs > 0.0 {
            let resonant = decision.effects.iter().find_map(|effect| match effect {
                TransitionEffect::ResonantHighPassIn {
                    high_pass_start_hz,
                    high_pass_end_hz,
                    resonance_q,
                } => Some((
                    *high_pass_start_hz as f32,
                    *high_pass_end_hz as f32,
                    *resonance_q,
                )),
                _ => None,
            });
            let legacy = decision.effects.iter().find_map(|effect| match effect {
                TransitionEffect::HighPassIn {
                    high_pass_start_hz,
                    high_pass_end_hz,
                } => Some((
                    *high_pass_start_hz as f32,
                    *high_pass_end_hz as f32,
                    FILTER_DEFAULT_Q,
                )),
                _ => None,
            });
            resonant.or(legacy).map(|(start, end, q)| {
                sanitize_high_pass_in(start, end, q, incoming_play_at_secs, overlap_secs)
            })
        } else {
            None
        };
        let echo_out = if overlap_secs > 0.0 {
            decision.effects.iter().find_map(|effect| match effect {
                TransitionEffect::EchoOut {
                    delay_secs,
                    feedback,
                    wet_mix,
                } => Some(sanitize_echo_out(
                    *delay_secs,
                    *feedback,
                    *wet_mix,
                    incoming_play_at_secs,
                    overlap_secs,
                )),
                _ => None,
            })
        } else {
            None
        };

        let effect_window_start = if overlap_secs > 0.0 {
            incoming_play_at_secs
        } else {
            outgoing_start_secs
        };
        let outgoing_effect_end = outgoing_end_secs.max(effect_window_start);
        let saturation_window_end = if overlap_secs > 0.0 {
            outgoing_end_secs
        } else {
            outgoing_end_secs + fade_in_secs
        };
        let delay = decision.effects.iter().find_map(|effect| match effect {
            TransitionEffect::Delay {
                delay_secs,
                feedback,
                wet_mix,
                ping_pong,
                damping_hz,
            } => Some(sanitize_delay(
                *delay_secs,
                *feedback,
                *wet_mix,
                *ping_pong,
                *damping_hz,
                effect_window_start,
                outgoing_effect_end,
            )),
            _ => None,
        });
        let reverb = decision.effects.iter().find_map(|effect| match effect {
            TransitionEffect::Reverb {
                room_size,
                damping,
                wet_mix,
                tail_secs,
            } => Some(sanitize_reverb(
                *room_size,
                *damping,
                *wet_mix,
                *tail_secs,
                effect_window_start,
                outgoing_effect_end,
            )),
            _ => None,
        });
        let saturation = decision.effects.iter().find_map(|effect| match effect {
            TransitionEffect::Saturation {
                drive_db,
                mix,
                oversample,
            } => Some(sanitize_saturation(
                *drive_db,
                *mix,
                *oversample,
                effect_window_start,
                saturation_window_end,
            )),
            _ => None,
        });
        let riser = decision.effects.iter().find_map(|effect| match effect {
            TransitionEffect::Riser {
                duration_secs,
                start_hz,
                end_hz,
                gain_db,
                seed,
            } => Some(sanitize_riser(
                *duration_secs,
                *start_hz,
                *end_hz,
                *gain_db,
                *seed,
                effect_window_start,
                outgoing_effect_end,
            )),
            _ => None,
        });

        let curve = if overlapping_style {
            FadeCurve::EqualPower
        } else {
            FadeCurve::RaisedCosine
        };

        Self {
            style,
            outgoing_start_secs,
            outgoing_end_secs,
            incoming_play_at_secs,
            incoming_start_secs: sanitize_secs(decision.incoming_start_secs),
            overlap_secs,
            fade_in_secs,
            outgoing_fade_in_secs: 0.0,
            bass_swap,
            filter_sweep,
            high_pass_in,
            echo_out,
            delay,
            reverb,
            saturation,
            riser,
            curve,
        }
    }

    /// Sets the outgoing deck's start fade-in duration (seconds; 0 disables it).
    #[must_use]
    pub fn with_outgoing_fade_in(mut self, fade_in_secs: f64) -> Self {
        self.outgoing_fade_in_secs = sanitize_secs(fade_in_secs);
        self
    }

    /// Selected transition style.
    #[must_use]
    pub fn style(&self) -> TransitionStyle {
        self.style
    }

    /// Returns `true` for the overlapping crossfade styles.
    #[must_use]
    pub fn is_overlapping(&self) -> bool {
        is_overlapping_style(self.style)
    }

    /// Start of the outgoing fade-out on the outgoing timeline (seconds).
    #[must_use]
    pub fn outgoing_start_secs(&self) -> f64 {
        self.outgoing_start_secs
    }

    /// End of the outgoing fade-out (outgoing silence) on the outgoing timeline (seconds).
    #[must_use]
    pub fn outgoing_end_secs(&self) -> f64 {
        self.outgoing_end_secs
    }

    /// When the incoming deck starts playing on the outgoing timeline (seconds).
    #[must_use]
    pub fn incoming_play_at_secs(&self) -> f64 {
        self.incoming_play_at_secs
    }

    /// Cue position inside the incoming file where playback starts (seconds).
    #[must_use]
    pub fn incoming_start_secs(&self) -> f64 {
        self.incoming_start_secs
    }

    /// Effective overlap between both decks in seconds (always `0` for sequential styles).
    #[must_use]
    pub fn overlap_secs(&self) -> f64 {
        self.overlap_secs
    }

    /// Effective incoming fade-in duration in seconds.
    #[must_use]
    pub fn fade_in_secs(&self) -> f64 {
        self.fade_in_secs
    }

    /// Effective outgoing fade-out duration in seconds.
    #[must_use]
    pub fn fade_out_secs(&self) -> f64 {
        self.outgoing_end_secs - self.outgoing_start_secs
    }

    /// Outgoing track-start fade-in duration in seconds.
    #[must_use]
    pub fn outgoing_fade_in_secs(&self) -> f64 {
        self.outgoing_fade_in_secs
    }

    /// Bass-swap schedule, when the decision carries a `BassSwap` effect during an overlap.
    #[must_use]
    pub fn bass_swap(&self) -> Option<BassSwapSchedule> {
        self.bass_swap
    }

    /// Filter-sweep schedule, when the decision carries a `FilterSweep` effect during an overlap.
    #[must_use]
    pub fn filter_sweep(&self) -> Option<FilterSweepSchedule> {
        self.filter_sweep
    }

    /// High-pass-in schedule, when the decision carries a `HighPassIn` effect during an overlap.
    #[must_use]
    pub fn high_pass_in(&self) -> Option<HighPassInSchedule> {
        self.high_pass_in
    }

    /// Echo-out schedule, when the decision carries an `EchoOut` effect during an overlap.
    #[must_use]
    pub fn echo_out(&self) -> Option<EchoOutSchedule> {
        self.echo_out
    }

    /// Sanitized `(delay_secs, feedback, wet_mix)` echo parameters, if an echo is scheduled.
    #[must_use]
    pub fn echo_out_params(&self) -> Option<(f32, f32, f32)> {
        self.echo_out
            .map(|echo| (echo.delay_secs, echo.feedback, echo.wet_mix))
    }

    /// Feedback delay schedule, if a `Delay` effect is scheduled.
    #[must_use]
    pub fn delay(&self) -> Option<DelaySchedule> {
        self.delay
    }

    /// Reverb schedule, if a `Reverb` effect is scheduled.
    #[must_use]
    pub fn reverb(&self) -> Option<ReverbSchedule> {
        self.reverb
    }

    /// Saturation schedule, if a `Saturation` effect is scheduled.
    #[must_use]
    pub fn saturation(&self) -> Option<SaturationSchedule> {
        self.saturation
    }

    /// Riser schedule, if a `Riser` effect is scheduled.
    #[must_use]
    pub fn riser(&self) -> Option<RiserSchedule> {
        self.riser
    }

    /// Resonance Q used by the outgoing low-pass sweep (Butterworth by default).
    #[must_use]
    pub fn filter_sweep_resonance_q(&self) -> Option<f32> {
        self.filter_sweep.map(|sweep| sweep.resonance_q)
    }

    /// Resonance Q used by the incoming high-pass sweep (Butterworth by default).
    #[must_use]
    pub fn high_pass_resonance_q(&self) -> Option<f32> {
        self.high_pass_in.map(|sweep| sweep.resonance_q)
    }

    /// Gain (`0.0..=1.0`) of `deck` at `timeline_secs` on the outgoing timeline.
    #[must_use]
    pub fn deck_gain(&self, deck: Deck, timeline_secs: f64) -> f32 {
        match deck {
            Deck::Outgoing => self.outgoing_gain_at(timeline_secs),
            Deck::Incoming => self.incoming_gain_at(timeline_secs),
        }
    }

    /// Outgoing deck gain (`0.0..=1.0`) at `timeline_secs` on the outgoing timeline.
    #[must_use]
    pub fn outgoing_gain_at(&self, timeline_secs: f64) -> f32 {
        if !timeline_secs.is_finite()
            || timeline_secs < 0.0
            || timeline_secs >= self.outgoing_end_secs
        {
            return 0.0;
        }
        let mut gain = 1.0;
        if self.outgoing_fade_in_secs > 0.0 && timeline_secs < self.outgoing_fade_in_secs {
            gain *= FadeCurve::RaisedCosine.gain(timeline_secs / self.outgoing_fade_in_secs);
        }
        let fade_window = self.outgoing_end_secs - self.outgoing_start_secs;
        if fade_window > 0.0 && timeline_secs >= self.outgoing_start_secs {
            let progress =
                ((timeline_secs - self.outgoing_start_secs) / fade_window).clamp(0.0, 1.0);
            gain *= self.curve.gain(1.0 - progress);
        }
        gain.clamp(0.0, 1.0) as f32
    }

    /// Incoming deck gain (`0.0..=1.0`) at `timeline_secs` on the outgoing timeline.
    #[must_use]
    pub fn incoming_gain_at(&self, timeline_secs: f64) -> f32 {
        if !timeline_secs.is_finite() || timeline_secs < self.incoming_play_at_secs {
            return 0.0;
        }
        let local = timeline_secs - self.incoming_play_at_secs;
        let gain = if self.fade_in_secs > 0.0 && local < self.fade_in_secs {
            self.curve.gain(local / self.fade_in_secs)
        } else {
            1.0
        };
        gain.clamp(0.0, 1.0) as f32
    }

    /// Low-shelf gain in dB applied to `deck` at `timeline_secs` (`0.0` without a bass swap).
    #[must_use]
    pub fn bass_swap_db(&self, deck: Deck, timeline_secs: f64) -> f32 {
        let Some(swap) = self.bass_swap else {
            return 0.0;
        };
        let progress = self.overlap_progress(timeline_secs);
        // At and after the swap point the roles are swapped: outgoing cut, incoming open.
        let swapped = progress >= f64::from(swap.swap_at_fraction);
        match (deck, swapped) {
            (Deck::Outgoing, true) | (Deck::Incoming, false) => swap.cut_db,
            (Deck::Outgoing, false) | (Deck::Incoming, true) => 0.0,
        }
    }

    /// Low-pass cutoff in Hz for the outgoing deck at `timeline_secs`, if a sweep is scheduled.
    ///
    /// The cutoff is interpolated logarithmically between `low_pass_start_hz` (at the start of the
    /// overlap) and `low_pass_end_hz` (at the end of the overlap), and clamped outside the overlap.
    #[must_use]
    pub fn filter_sweep_cutoff_hz(&self, timeline_secs: f64) -> Option<f32> {
        let sweep = self.filter_sweep?;
        let progress = self.overlap_progress(timeline_secs) as f32;
        let ratio = sweep.low_pass_end_hz / sweep.low_pass_start_hz;
        let cutoff = sweep.low_pass_start_hz * ratio.powf(progress);
        Some(cutoff.clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ))
    }

    /// High-pass cutoff in Hz for the incoming deck at `timeline_secs`, if a high-pass sweep is
    /// scheduled.
    ///
    /// The cutoff is interpolated logarithmically between `high_pass_start_hz` (at the start of
    /// the overlap) and `high_pass_end_hz` (at the end of the overlap), and clamped outside the
    /// overlap. Uses the same outgoing-track timeline semantics as
    /// [`Self::filter_sweep_cutoff_hz`].
    #[must_use]
    pub fn high_pass_cutoff_hz(&self, timeline_secs: f64) -> Option<f32> {
        let high_pass = self.high_pass_in?;
        let progress = self.overlap_progress(timeline_secs) as f32;
        let ratio = high_pass.high_pass_end_hz / high_pass.high_pass_start_hz;
        let cutoff = high_pass.high_pass_start_hz * ratio.powf(progress);
        Some(cutoff.clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ))
    }

    /// Creates a stateful per-deck processor that applies the scheduled gain and biquad filters
    /// frame by frame on `deck`'s rendered sample clock.
    #[must_use]
    pub fn processor(&self, deck: Deck, sample_rate: u32, channels: u16) -> DeckProcessor {
        DeckProcessor::new(self, deck, sample_rate, channels)
    }

    fn overlap_progress(&self, timeline_secs: f64) -> f64 {
        if !timeline_secs.is_finite() || self.overlap_secs <= 0.0 {
            return 1.0;
        }
        ((timeline_secs - self.incoming_play_at_secs) / self.overlap_secs).clamp(0.0, 1.0)
    }
}

/// Returns `true` when `style` overlaps both decks (crossfade styles).
#[must_use]
pub fn is_overlapping_style(style: TransitionStyle) -> bool {
    matches!(
        style,
        TransitionStyle::CrossfadeBarAligned
            | TransitionStyle::BassSwapCrossfade
            | TransitionStyle::FilterSweepCrossfade
            | TransitionStyle::LongBlend
            | TransitionStyle::EchoOut
            | TransitionStyle::ReverbBlend
            | TransitionStyle::RiserBuild
    )
}

/// Per-channel feedback delay line used by `EchoOut` on the outgoing deck.
struct EchoOutDelay {
    buffers: Vec<Vec<f32>>,
    write_index: usize,
    delay_frames: usize,
    feedback: f32,
    wet_mix: f32,
}

impl EchoOutDelay {
    fn new(schedule: EchoOutSchedule, sample_rate: u32, channels: usize) -> Self {
        let max_frames = (f64::from(sample_rate) * f64::from(ECHO_MAX_DELAY_LINE_SECS))
            .ceil()
            .max(1.0) as usize;
        let requested_frames =
            (f64::from(schedule.delay_secs) * f64::from(sample_rate)).round() as usize;
        let delay_frames = requested_frames.clamp(1, max_frames);
        let buffers = (0..channels).map(|_| vec![0.0_f32; delay_frames]).collect();
        Self {
            buffers,
            write_index: 0,
            delay_frames,
            feedback: schedule.feedback,
            wet_mix: schedule.wet_mix,
        }
    }

    fn process_frame(&mut self, frame: &mut [f32], channels: usize, wet_fade: f32) {
        let index = self.write_index.min(self.delay_frames.saturating_sub(1));
        let wet_mix = self.wet_mix;
        let feedback = self.feedback;
        for (channel, sample) in frame.iter_mut().take(channels).enumerate() {
            let dry = *sample;
            let Some(buffer) = self.buffers.get_mut(channel) else {
                continue;
            };
            let delayed = buffer[index];
            *sample = dry + delayed * wet_mix * wet_fade;
            let stored = dry + delayed * feedback;
            buffer[index] = if stored.is_finite() { stored } else { 0.0 };
        }
        self.write_index = if index + 1 >= self.delay_frames {
            0
        } else {
            index + 1
        };
    }

    fn memory_bytes(&self) -> usize {
        self.buffers
            .iter()
            .map(|buffer| buffer.len() * std::mem::size_of::<f32>())
            .sum()
    }
}

/// Stateful per-deck automation processor for offline rendering and streaming playback.
///
/// The processor advances a frame cursor each time [`Self::process_frame`] succeeds, so gain
/// envelopes are evaluated on the deck's own sample clock. The outgoing processor stops returning
/// `true` at `outgoing_end_secs`. Filter coefficients are refreshed per frame for bass-swap steps
/// and every [`FILTER_UPDATE_INTERVAL_FRAMES`] frames for a filter sweep or high-pass sweep.
/// `HighPassIn` processing runs only on the incoming deck; `EchoOut` delay lines run only on the
/// outgoing deck.
pub struct DeckProcessor {
    automation: TransitionAutomation,
    deck: Deck,
    sample_rate: u32,
    channels: usize,
    timeline_origin_secs: f64,
    frame_cursor: u64,
    low_shelf_filters: Vec<DirectForm1<f32>>,
    low_shelf_db: f32,
    low_pass_filters: Vec<DirectForm1<f32>>,
    low_pass_hz: f32,
    high_pass_filters: Vec<DirectForm1<f32>>,
    high_pass_hz: f32,
    echo_delay: Option<EchoOutDelay>,
    delay: Option<DelayEffect>,
    reverb: Option<ReverbEffect>,
    saturation: Option<SaturationEffect>,
    riser: Option<RiserEffect>,
    curves: Option<Arc<ControlCurves>>,
    filter_update_countdown: u32,
}

impl DeckProcessor {
    /// Creates a processor for `deck` at `sample_rate` and interleaved `channels`.
    #[must_use]
    pub fn new(
        automation: &TransitionAutomation,
        deck: Deck,
        sample_rate: u32,
        channels: u16,
    ) -> Self {
        let timeline_origin_secs = match deck {
            Deck::Outgoing => 0.0,
            Deck::Incoming => automation.incoming_play_at_secs,
        };
        Self::new_at_timeline(
            automation,
            deck,
            sample_rate,
            channels,
            timeline_origin_secs,
        )
    }

    /// Creates a processor whose first processed frame maps to `timeline_origin_secs` on the
    /// outgoing-track timeline. Used when outgoing automation is attached to an already playing
    /// deck at its current absolute track position.
    #[must_use]
    pub fn new_at_timeline(
        automation: &TransitionAutomation,
        deck: Deck,
        sample_rate: u32,
        channels: u16,
        timeline_origin_secs: f64,
    ) -> Self {
        let sample_rate = sample_rate.max(1);
        let channel_count = usize::from(channels.max(1)).min(crate::effects::MAX_EFFECT_CHANNELS);
        let timeline_origin_secs =
            if timeline_origin_secs.is_finite() && timeline_origin_secs >= 0.0 {
                timeline_origin_secs
            } else {
                0.0
            };
        let initial_shelf_db = automation.bass_swap_db(deck, timeline_origin_secs);
        let shelf_hz = automation
            .bass_swap
            .map_or(BASS_SWAP_LOW_SHELF_HZ, |swap| swap.low_shelf_hz);
        let shelf_coefficients = low_shelf_coefficients(sample_rate, shelf_hz, initial_shelf_db);
        let low_shelf_filters = if automation.bass_swap.is_some() {
            (0..channel_count)
                .map(|_| DirectForm1::new(shelf_coefficients))
                .collect()
        } else {
            Vec::new()
        };

        let pass_q = automation
            .filter_sweep
            .map_or(Q_BUTTERWORTH_F32, |sweep| sweep.resonance_q);
        let initial_pass_hz = automation
            .filter_sweep_cutoff_hz(timeline_origin_secs)
            .unwrap_or(20_000.0);
        let pass_coefficients = low_pass_coefficients(sample_rate, initial_pass_hz, pass_q);
        let low_pass_filters = if automation.filter_sweep.is_some() && deck == Deck::Outgoing {
            (0..channel_count)
                .map(|_| DirectForm1::new(pass_coefficients))
                .collect()
        } else {
            Vec::new()
        };

        let high_pass_q = automation
            .high_pass_in
            .map_or(Q_BUTTERWORTH_F32, |sweep| sweep.resonance_q);
        let initial_high_pass_hz = automation
            .high_pass_cutoff_hz(timeline_origin_secs)
            .unwrap_or(MAX_CUTOFF_HZ);
        let high_pass_coefficients =
            high_pass_coefficients(sample_rate, initial_high_pass_hz, high_pass_q);
        let high_pass_filters = if automation.high_pass_in.is_some() && deck == Deck::Incoming {
            (0..channel_count)
                .map(|_| DirectForm1::new(high_pass_coefficients))
                .collect()
        } else {
            Vec::new()
        };
        let echo_delay = if deck == Deck::Outgoing {
            automation
                .echo_out
                .map(|schedule| EchoOutDelay::new(schedule, sample_rate, channel_count))
        } else {
            None
        };
        let delay = automation.delay.map(|schedule| {
            DelayEffect::new(
                sample_rate,
                channel_count as u16,
                schedule.delay_secs,
                schedule.feedback,
                schedule.wet_mix,
                schedule.ping_pong,
                schedule.damping_hz,
            )
        });
        let reverb = automation.reverb.map(|schedule| {
            ReverbEffect::new(
                sample_rate,
                channel_count as u16,
                schedule.room_size,
                schedule.damping,
                schedule.wet_mix,
                schedule.tail_secs,
            )
        });
        let saturation = automation.saturation.map(|schedule| {
            SaturationEffect::new(
                sample_rate,
                channel_count as u16,
                schedule.drive_db,
                schedule.mix,
                schedule.oversample,
            )
        });
        let riser = if deck == Deck::Outgoing {
            automation.riser.map(|schedule| {
                RiserEffect::new(
                    sample_rate,
                    channel_count as u16,
                    schedule.duration_secs,
                    schedule.start_hz,
                    schedule.end_hz,
                    schedule.gain_db,
                    schedule.seed,
                )
            })
        } else {
            None
        };

        Self {
            automation: automation.clone(),
            deck,
            sample_rate,
            channels: channel_count,
            timeline_origin_secs,
            frame_cursor: 0,
            low_shelf_filters,
            low_shelf_db: initial_shelf_db,
            low_pass_filters,
            low_pass_hz: initial_pass_hz,
            high_pass_filters,
            high_pass_hz: initial_high_pass_hz,
            echo_delay,
            delay,
            reverb,
            saturation,
            riser,
            curves: None,
            filter_update_countdown: 0,
        }
    }

    /// Creates a processor that consumes shared precomputed control curves instead of
    /// evaluating automation curves per frame. Used by the shared offline/live renderer.
    #[must_use]
    pub fn new_with_curves(
        automation: &TransitionAutomation,
        curves: Arc<ControlCurves>,
        deck: Deck,
        sample_rate: u32,
        channels: u16,
    ) -> Self {
        let timeline_origin_secs = match deck {
            Deck::Outgoing => 0.0,
            Deck::Incoming => automation.incoming_play_at_secs(),
        };
        Self::new_with_curves_at_timeline(
            automation,
            curves,
            deck,
            sample_rate,
            channels,
            timeline_origin_secs,
        )
    }

    /// Creates a curve-consuming processor with an explicit timeline origin.
    #[must_use]
    pub fn new_with_curves_at_timeline(
        automation: &TransitionAutomation,
        curves: Arc<ControlCurves>,
        deck: Deck,
        sample_rate: u32,
        channels: u16,
        timeline_origin_secs: f64,
    ) -> Self {
        let mut processor = Self::new_at_timeline(
            automation,
            deck,
            sample_rate,
            channels,
            timeline_origin_secs,
        );
        processor.curves = Some(curves);
        processor
    }

    /// Priming/setup allocations only: total state bytes of filters/effects (for tests/budgets).
    #[must_use]
    pub fn state_memory_bytes(&self) -> usize {
        let mut bytes = 0;
        if let Some(echo) = &self.echo_delay {
            bytes += echo.memory_bytes();
        }
        if let Some(delay) = &self.delay {
            bytes += delay.memory_bytes();
        }
        if let Some(reverb) = &self.reverb {
            bytes += reverb.memory_bytes();
        }
        if let Some(saturation) = &self.saturation {
            bytes += saturation.memory_bytes();
        }
        if let Some(riser) = &self.riser {
            bytes += riser.memory_bytes();
        }
        if let Some(curves) = &self.curves {
            bytes += curves.memory_bytes;
        }
        bytes
    }

    /// Number of channels this processor expects per frame.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Sample rate in Hz.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Current outgoing-timeline position in seconds for the next frame.
    #[must_use]
    pub fn timeline_secs(&self) -> f64 {
        self.timeline_origin_secs + self.frame_cursor as f64 / f64::from(self.sample_rate)
    }

    /// Returns `true` once the outgoing deck has reached `outgoing_end_secs`.
    ///
    /// The incoming deck is never auto-stopped; it continues until its source ends.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.deck == Deck::Outgoing && self.timeline_secs() >= self.automation.outgoing_end_secs
    }

    /// Processes one interleaved frame in place and advances the cursor.
    ///
    /// Returns `false` without advancing when the frame is shorter than the channel count or when
    /// the outgoing deck has reached silence at `outgoing_end_secs`.
    pub fn process_frame(&mut self, frame: &mut [f32]) -> bool {
        if frame.len() < self.channels {
            return false;
        }
        let timeline = self.timeline_secs();
        if self.deck == Deck::Outgoing && timeline >= self.automation.outgoing_end_secs {
            return false;
        }
        let timeline_frame = (timeline.max(0.0) * f64::from(self.sample_rate)).round() as u64;
        let curve_values = self.curves.as_deref().map(|curves| {
            (
                curves.outgoing_gain_at_frame(timeline_frame),
                curves.incoming_gain_at_frame(timeline_frame),
                curves.sample_at(&curves.bass_swap_out_db, timeline_frame),
                curves.sample_at(&curves.bass_swap_in_db, timeline_frame),
                curves.sample_at(&curves.low_pass_hz, timeline_frame),
                curves.sample_at(&curves.high_pass_hz, timeline_frame),
                curves.sample_at(&curves.saturation_fade, timeline_frame),
                curves.sample_at(&curves.delay_fade, timeline_frame),
                curves.sample_at(&curves.reverb_fade, timeline_frame),
                curves.sample_at(&curves.riser_fade, timeline_frame),
            )
        });

        if !self.low_shelf_filters.is_empty() {
            let target_db = curve_values.map_or_else(
                || self.automation.bass_swap_db(self.deck, timeline),
                |values| match self.deck {
                    Deck::Outgoing => values.2,
                    Deck::Incoming => values.3,
                },
            );
            if (target_db - self.low_shelf_db).abs() > 1e-4 {
                self.low_shelf_db = target_db;
                let shelf_hz = self
                    .automation
                    .bass_swap
                    .map_or(BASS_SWAP_LOW_SHELF_HZ, |swap| swap.low_shelf_hz);
                let coefficients = low_shelf_coefficients(self.sample_rate, shelf_hz, target_db);
                for filter in &mut self.low_shelf_filters {
                    filter.update_coefficients(coefficients);
                }
            }
        }

        let has_sweeping_filters =
            !self.low_pass_filters.is_empty() || !self.high_pass_filters.is_empty();
        if has_sweeping_filters {
            if self.filter_update_countdown == 0 {
                if !self.low_pass_filters.is_empty() {
                    let target_hz = curve_values.map_or_else(
                        || {
                            self.automation
                                .filter_sweep_cutoff_hz(timeline)
                                .unwrap_or(self.low_pass_hz)
                        },
                        |values| values.4,
                    );
                    if (target_hz - self.low_pass_hz).abs() > f32::EPSILON {
                        self.low_pass_hz = target_hz;
                        let q = self
                            .automation
                            .filter_sweep
                            .map_or(Q_BUTTERWORTH_F32, |sweep| sweep.resonance_q);
                        let coefficients = low_pass_coefficients(self.sample_rate, target_hz, q);
                        for filter in &mut self.low_pass_filters {
                            filter.update_coefficients(coefficients);
                        }
                    }
                }
                if !self.high_pass_filters.is_empty() {
                    let target_hz = curve_values.map_or_else(
                        || {
                            self.automation
                                .high_pass_cutoff_hz(timeline)
                                .unwrap_or(self.high_pass_hz)
                        },
                        |values| values.5,
                    );
                    if (target_hz - self.high_pass_hz).abs() > f32::EPSILON {
                        self.high_pass_hz = target_hz;
                        let q = self
                            .automation
                            .high_pass_in
                            .map_or(Q_BUTTERWORTH_F32, |sweep| sweep.resonance_q);
                        let coefficients = high_pass_coefficients(self.sample_rate, target_hz, q);
                        for filter in &mut self.high_pass_filters {
                            filter.update_coefficients(coefficients);
                        }
                    }
                }
                self.filter_update_countdown = FILTER_UPDATE_INTERVAL_FRAMES.saturating_sub(1);
            } else {
                self.filter_update_countdown -= 1;
            }
        }

        // Fixed documented per-deck order: input filters -> saturation -> gain envelope ->
        // echo/delay/reverb/riser sends. Legacy paths have no saturation and are unchanged.
        for (index, sample) in frame.iter_mut().take(self.channels).enumerate() {
            let mut value = *sample;
            if let Some(filter) = self.low_shelf_filters.get_mut(index) {
                value = filter.run(value);
            }
            if let Some(filter) = self.low_pass_filters.get_mut(index) {
                value = filter.run(value);
            }
            if let Some(filter) = self.high_pass_filters.get_mut(index) {
                value = filter.run(value);
            }
            *sample = value;
        }
        let saturation_window = self
            .automation
            .saturation
            .map(|schedule| (schedule.window_start_secs, schedule.window_end_secs));
        if let Some(saturation) = self.saturation.as_mut()
            && let Some((start, end)) = saturation_window
            && let Some(wet_fade) =
                resolve_effect_fade(curve_values.map(|values| values.6), timeline, start, end)
        {
            saturation.process_frame(frame, wet_fade);
        }
        let gain = curve_values.map_or_else(
            || self.automation.deck_gain(self.deck, timeline),
            |values| match self.deck {
                Deck::Outgoing => values.0,
                Deck::Incoming => values.1,
            },
        );
        for sample in frame.iter_mut().take(self.channels) {
            *sample *= gain;
        }
        let riser_window = self
            .automation
            .riser
            .map(|schedule| (schedule.window_start_secs, schedule.window_end_secs));
        if let Some(riser) = self.riser.as_mut()
            && let Some((start, end)) = riser_window
            && let Some(wet_fade) =
                resolve_effect_fade(curve_values.map(|values| values.9), timeline, start, end)
        {
            riser.process_frame(frame, wet_fade);
        }
        let echo_window = self.automation.echo_out.map(|schedule| {
            (
                schedule.overlap_start_secs,
                self.automation.outgoing_end_secs,
            )
        });
        if let Some(echo) = self.echo_delay.as_mut()
            && let Some((overlap_start, outgoing_end)) = echo_window
            && timeline >= overlap_start
        {
            let remaining = outgoing_end - timeline;
            let wet_fade = (remaining / ECHO_WET_FADE_OUT_SECS).clamp(0.0, 1.0) as f32;
            echo.process_frame(frame, self.channels, wet_fade);
        }
        let delay_window = self
            .automation
            .delay
            .map(|schedule| (schedule.window_start_secs, schedule.window_end_secs));
        if let Some(delay) = self.delay.as_mut()
            && let Some((start, end)) = delay_window
            && let Some(wet_fade) =
                resolve_effect_fade(curve_values.map(|values| values.7), timeline, start, end)
        {
            delay.process_frame(frame, wet_fade);
        }
        let reverb_window = self
            .automation
            .reverb
            .map(|schedule| (schedule.window_start_secs, schedule.window_end_secs));
        if let Some(reverb) = self.reverb.as_mut()
            && let Some((start, end)) = reverb_window
            && let Some(wet_fade) =
                resolve_effect_fade(curve_values.map(|values| values.8), timeline, start, end)
        {
            reverb.process_frame(frame, wet_fade);
        }
        self.frame_cursor = self.frame_cursor.saturating_add(1);
        true
    }
}

fn resolve_effect_fade(
    curve_fade: Option<f32>,
    timeline_secs: f64,
    start_secs: f64,
    end_secs: f64,
) -> Option<f32> {
    let window_fade = effect_window_fade(timeline_secs, start_secs, end_secs)?;
    Some(match curve_fade {
        Some(value) if value.is_finite() => value.clamp(0.0, 1.0),
        _ => window_fade,
    })
}

fn effect_window_fade(timeline_secs: f64, start_secs: f64, end_secs: f64) -> Option<f32> {
    if !timeline_secs.is_finite()
        || !start_secs.is_finite()
        || !end_secs.is_finite()
        || timeline_secs < start_secs
        || timeline_secs >= end_secs
    {
        return None;
    }
    let remaining = end_secs - timeline_secs;
    let fade = if EFFECT_WET_FADE_OUT_SECS > 0.0 {
        (remaining / EFFECT_WET_FADE_OUT_SECS).clamp(0.0, 1.0)
    } else {
        1.0
    };
    Some(fade as f32)
}

/// Renders a complete Auto-DJ transition offline from two interleaved PCM buffers.
///
/// `outgoing` must start at the beginning of the outgoing track; `incoming` must start at the
/// beginning of the incoming file (samples before `incoming_start_secs` are skipped). Both buffers
/// use the same `sample_rate` and `channels`. The returned buffer starts at the outgoing track
/// start; the outgoing deck stops at `outgoing_end_secs`, while the incoming deck continues to the
/// end of its buffer. This is a thin wrapper over the shared
/// [`crate::render::TransitionMixRenderer`] with the master true-peak limiter enabled; use
/// [`crate::render::render_transition_pcm_with_config`] with
/// [`crate::render::RendererConfig::unlimited`] for legacy un-limited equivalence checks.
#[must_use]
pub fn render_transition_pcm(
    outgoing: &[f32],
    incoming: &[f32],
    sample_rate: u32,
    channels: u16,
    automation: &TransitionAutomation,
) -> Vec<f32> {
    crate::render::render_transition_pcm_with_config(
        outgoing,
        incoming,
        sample_rate,
        channels,
        automation,
        crate::render::RendererConfig::default(),
    )
}

fn sanitize_secs(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn sanitize_bass_swap(
    low_shelf_hz: f32,
    cut_db: f32,
    swap_at_fraction: f32,
    overlap_start_secs: f64,
    overlap_secs: f64,
) -> BassSwapSchedule {
    BassSwapSchedule {
        low_shelf_hz: if low_shelf_hz.is_finite() && low_shelf_hz > 0.0 {
            low_shelf_hz.clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ)
        } else {
            BASS_SWAP_LOW_SHELF_HZ
        },
        cut_db: if cut_db.is_finite() {
            cut_db.clamp(-60.0, 24.0)
        } else {
            BASS_SWAP_CUT_DB
        },
        swap_at_fraction: if swap_at_fraction.is_finite() {
            swap_at_fraction.clamp(0.0, 1.0)
        } else {
            BASS_SWAP_AT_FRACTION
        },
        overlap_start_secs,
        overlap_secs,
    }
}

fn sanitize_filter_sweep(
    low_pass_start_hz: f32,
    low_pass_end_hz: f32,
    resonance_q: f32,
    overlap_start_secs: f64,
    overlap_secs: f64,
) -> FilterSweepSchedule {
    let start = if low_pass_start_hz.is_finite() && low_pass_start_hz > 0.0 {
        low_pass_start_hz.clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ)
    } else {
        FILTER_SWEEP_START_HZ as f32
    };
    let end = if low_pass_end_hz.is_finite() && low_pass_end_hz > 0.0 {
        low_pass_end_hz.clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ)
    } else {
        FILTER_SWEEP_END_HZ as f32
    };
    let resonance_q = if resonance_q.is_finite() {
        resonance_q.clamp(FILTER_MIN_Q, FILTER_MAX_Q)
    } else {
        FILTER_DEFAULT_Q
    };
    FilterSweepSchedule {
        low_pass_start_hz: start,
        low_pass_end_hz: end,
        resonance_q,
        overlap_start_secs,
        overlap_secs,
    }
}

fn sanitize_high_pass_in(
    high_pass_start_hz: f32,
    high_pass_end_hz: f32,
    resonance_q: f32,
    overlap_start_secs: f64,
    overlap_secs: f64,
) -> HighPassInSchedule {
    let start = if high_pass_start_hz.is_finite() && high_pass_start_hz > 0.0 {
        high_pass_start_hz.clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ)
    } else {
        HIGH_PASS_DEFAULT_START_HZ
    };
    let end = if high_pass_end_hz.is_finite() && high_pass_end_hz > 0.0 {
        high_pass_end_hz.clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ)
    } else {
        HIGH_PASS_DEFAULT_END_HZ
    };
    let resonance_q = if resonance_q.is_finite() {
        resonance_q.clamp(FILTER_MIN_Q, FILTER_MAX_Q)
    } else {
        FILTER_DEFAULT_Q
    };
    HighPassInSchedule {
        high_pass_start_hz: start,
        high_pass_end_hz: end,
        resonance_q,
        overlap_start_secs,
        overlap_secs,
    }
}

fn sanitize_delay(
    delay_secs: f32,
    feedback: f32,
    wet_mix: f32,
    ping_pong: bool,
    damping_hz: f32,
    window_start_secs: f64,
    window_end_secs: f64,
) -> DelaySchedule {
    let clamp = |value: f32, min: f32, max: f32, fallback: f32| {
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            fallback
        }
    };
    let start = if window_start_secs.is_finite() && window_start_secs >= 0.0 {
        window_start_secs
    } else {
        0.0
    };
    let end = if window_end_secs.is_finite() && window_end_secs >= start {
        window_end_secs
    } else {
        start
    };
    DelaySchedule {
        delay_secs: clamp(
            delay_secs,
            DELAY_MIN_SECS,
            DELAY_MAX_SECS,
            DELAY_DEFAULT_SECS,
        ),
        feedback: clamp(feedback, 0.0, DELAY_MAX_FEEDBACK, DELAY_DEFAULT_FEEDBACK),
        wet_mix: clamp(wet_mix, 0.0, 1.0, DELAY_DEFAULT_WET_MIX),
        ping_pong,
        damping_hz: clamp(
            damping_hz,
            DELAY_MIN_DAMPING_HZ,
            DELAY_MAX_DAMPING_HZ,
            DELAY_DEFAULT_DAMPING_HZ,
        ),
        window_start_secs: start,
        window_end_secs: end,
    }
}

fn sanitize_reverb(
    room_size: f32,
    damping: f32,
    wet_mix: f32,
    tail_secs: f32,
    window_start_secs: f64,
    window_end_secs: f64,
) -> ReverbSchedule {
    let clamp = |value: f32, min: f32, max: f32, fallback: f32| {
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            fallback
        }
    };
    let start = if window_start_secs.is_finite() && window_start_secs >= 0.0 {
        window_start_secs
    } else {
        0.0
    };
    let end = if window_end_secs.is_finite() && window_end_secs >= start {
        window_end_secs
    } else {
        start
    };
    ReverbSchedule {
        room_size: clamp(room_size, 0.0, 1.0, REVERB_DEFAULT_ROOM_SIZE),
        damping: clamp(damping, 0.0, 1.0, REVERB_DEFAULT_DAMPING),
        wet_mix: clamp(wet_mix, 0.0, 1.0, REVERB_DEFAULT_WET_MIX),
        tail_secs: clamp(
            tail_secs,
            REVERB_MIN_TAIL_SECS,
            REVERB_MAX_TAIL_SECS,
            REVERB_DEFAULT_TAIL_SECS,
        ),
        window_start_secs: start,
        window_end_secs: end,
    }
}

fn sanitize_saturation(
    drive_db: f32,
    mix: f32,
    oversample: bool,
    window_start_secs: f64,
    window_end_secs: f64,
) -> SaturationSchedule {
    let clamp = |value: f32, min: f32, max: f32, fallback: f32| {
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            fallback
        }
    };
    let start = if window_start_secs.is_finite() && window_start_secs >= 0.0 {
        window_start_secs
    } else {
        0.0
    };
    let end = if window_end_secs.is_finite() && window_end_secs >= start {
        window_end_secs
    } else {
        start
    };
    SaturationSchedule {
        drive_db: clamp(
            drive_db,
            0.0,
            SATURATION_MAX_DRIVE_DB,
            SATURATION_DEFAULT_DRIVE_DB,
        ),
        mix: clamp(mix, 0.0, 1.0, SATURATION_DEFAULT_MIX),
        oversample,
        window_start_secs: start,
        window_end_secs: end,
    }
}

fn sanitize_riser(
    duration_secs: f32,
    start_hz: f32,
    end_hz: f32,
    gain_db: f32,
    seed: u32,
    window_start_secs: f64,
    window_end_secs: f64,
) -> RiserSchedule {
    let clamp = |value: f32, min: f32, max: f32, fallback: f32| {
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            fallback
        }
    };
    let start = if window_start_secs.is_finite() && window_start_secs >= 0.0 {
        window_start_secs
    } else {
        0.0
    };
    let end = if window_end_secs.is_finite() && window_end_secs >= start {
        window_end_secs
    } else {
        start
    };
    let window_secs = (end - start).max(0.0) as f32;
    let duration_secs = clamp(
        duration_secs,
        RISER_MIN_DURATION_SECS,
        RISER_MAX_DURATION_SECS,
        RISER_DEFAULT_DURATION_SECS,
    );
    let duration_secs = if window_secs > 0.0 {
        duration_secs.min(window_secs)
    } else {
        duration_secs
    };
    RiserSchedule {
        duration_secs,
        start_hz: clamp(start_hz, RISER_MIN_HZ, RISER_MAX_HZ, RISER_DEFAULT_START_HZ),
        end_hz: clamp(end_hz, RISER_MIN_HZ, RISER_MAX_HZ, RISER_DEFAULT_END_HZ),
        gain_db: clamp(
            gain_db,
            RISER_MIN_GAIN_DB,
            RISER_MAX_GAIN_DB,
            RISER_DEFAULT_GAIN_DB,
        ),
        seed: if seed == 0 { RISER_DEFAULT_SEED } else { seed },
        window_start_secs: start,
        window_end_secs: end,
    }
}

fn sanitize_echo_out(
    delay_secs: f32,
    feedback: f32,
    wet_mix: f32,
    overlap_start_secs: f64,
    overlap_secs: f64,
) -> EchoOutSchedule {
    let delay_secs = if delay_secs.is_finite() {
        delay_secs.clamp(ECHO_MIN_DELAY_SECS, ECHO_MAX_DELAY_SECS)
    } else {
        ECHO_DEFAULT_DELAY_SECS
    };
    let feedback = if feedback.is_finite() {
        feedback.clamp(0.0, ECHO_MAX_FEEDBACK)
    } else {
        ECHO_DEFAULT_FEEDBACK
    };
    let wet_mix = if wet_mix.is_finite() {
        wet_mix.clamp(0.0, 1.0)
    } else {
        ECHO_DEFAULT_WET_MIX
    };
    EchoOutSchedule {
        delay_secs,
        feedback,
        wet_mix,
        overlap_start_secs,
        overlap_secs,
    }
}

fn identity_coefficients() -> Coefficients<f32> {
    Coefficients {
        a1: 0.0,
        a2: 0.0,
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
    }
}

fn low_shelf_coefficients(sample_rate: u32, frequency_hz: f32, gain_db: f32) -> Coefficients<f32> {
    if sample_rate < 100 {
        return identity_coefficients();
    }
    let fs_hz = sample_rate as f32;
    let max_hz = fs_hz * 0.49;
    let f0_hz = frequency_hz.clamp(MIN_CUTOFF_HZ.min(max_hz * 0.5), max_hz);
    let Ok(fs) = Hertz::<f32>::from_hz(fs_hz) else {
        return identity_coefficients();
    };
    let Ok(f0) = Hertz::<f32>::from_hz(f0_hz) else {
        return identity_coefficients();
    };
    Coefficients::<f32>::from_params(Type::LowShelf(gain_db), fs, f0, Q_BUTTERWORTH_F32)
        .unwrap_or_else(|_| identity_coefficients())
}

fn low_pass_coefficients(sample_rate: u32, cutoff_hz: f32, q: f32) -> Coefficients<f32> {
    if sample_rate < 100 {
        return identity_coefficients();
    }
    let fs_hz = sample_rate as f32;
    let max_hz = fs_hz * 0.49;
    let f0_hz = cutoff_hz.clamp(MIN_CUTOFF_HZ.min(max_hz * 0.5), max_hz);
    let q = if q.is_finite() {
        q.clamp(FILTER_MIN_Q, FILTER_MAX_Q)
    } else {
        Q_BUTTERWORTH_F32
    };
    let Ok(fs) = Hertz::<f32>::from_hz(fs_hz) else {
        return identity_coefficients();
    };
    let Ok(f0) = Hertz::<f32>::from_hz(f0_hz) else {
        return identity_coefficients();
    };
    Coefficients::<f32>::from_params(Type::LowPass, fs, f0, q)
        .unwrap_or_else(|_| identity_coefficients())
}

fn high_pass_coefficients(sample_rate: u32, cutoff_hz: f32, q: f32) -> Coefficients<f32> {
    if sample_rate < 100 {
        return identity_coefficients();
    }
    let fs_hz = sample_rate as f32;
    let max_hz = fs_hz * 0.49;
    let f0_hz = cutoff_hz.clamp(MIN_CUTOFF_HZ.min(max_hz * 0.5), max_hz);
    let q = if q.is_finite() {
        q.clamp(FILTER_MIN_Q, FILTER_MAX_Q)
    } else {
        Q_BUTTERWORTH_F32
    };
    let Ok(fs) = Hertz::<f32>::from_hz(fs_hz) else {
        return identity_coefficients();
    };
    let Ok(f0) = Hertz::<f32>::from_hz(f0_hz) else {
        return identity_coefficients();
    };
    Coefficients::<f32>::from_params(Type::HighPass, fs, f0, q)
        .unwrap_or_else(|_| identity_coefficients())
}

#[cfg(test)]
mod tests {
    use super::*;
    use party_core::autodj::{AutoDjProfile, AutoDjSettings};
    use party_core::{AutoDjDirector, BeatGrid, TrackAnalysis};

    fn grid_for(bpm: f64, duration: f64, confidence: f64) -> BeatGrid {
        let bar_len = 4.0 * 60.0 / bpm;
        let mut downbeats = Vec::new();
        let mut time = 0.0;
        while time <= duration + 1e-9 {
            downbeats.push(time);
            time += bar_len;
        }
        BeatGrid {
            bpm,
            beats: Vec::new(),
            downbeats,
            confidence,
        }
    }

    fn track(
        duration: f64,
        bpm: f64,
        intro_energy: f32,
        outro_energy: f32,
        low_band_energy: f32,
    ) -> TrackAnalysis {
        TrackAnalysis {
            duration_secs: duration,
            grid: Some(grid_for(bpm, duration, 0.9)),
            intro_cue: None,
            outro_cue: None,
            intro_energy,
            outro_energy,
            low_band_energy,
            vocal_score: 0.0,
            key_camelot: None,
            key_confidence: 0.0,
            bpm_alternates: Vec::new(),
        }
    }

    fn decisions_for_all_styles() -> Vec<TransitionDecision> {
        let outgoing = track(59.0, 120.0, 0.8, 0.8, 0.7);
        let incoming = track(180.0, 123.0, 0.8, 0.5, 0.7);
        let smart = AutoDjDirector::plan(&outgoing, &incoming, &AutoDjSettings::default());

        let off = AutoDjDirector::plan(
            &outgoing,
            &incoming,
            &AutoDjSettings {
                profile: AutoDjProfile::Off,
                ..AutoDjSettings::default()
            },
        );

        let mut incoming_without_grid = incoming.clone();
        incoming_without_grid.grid = None;
        let beat_aligned = AutoDjDirector::plan(
            &outgoing,
            &incoming_without_grid,
            &AutoDjSettings {
                profile: AutoDjProfile::Smooth,
                ..AutoDjSettings::default()
            },
        );

        let low_outgoing = track(59.0, 120.0, 0.2, 0.2, 0.1);
        let low_incoming = track(180.0, 123.0, 0.2, 0.2, 0.1);
        let crossfade = AutoDjDirector::plan(
            &low_outgoing,
            &low_incoming,
            &AutoDjSettings {
                profile: AutoDjProfile::Smooth,
                ..AutoDjSettings::default()
            },
        );

        let sweep_outgoing = track(59.0, 120.0, 0.2, 0.9, 0.1);
        let sweep_incoming = track(180.0, 123.0, 0.2, 0.2, 0.1);
        let filter_sweep =
            AutoDjDirector::plan(&sweep_outgoing, &sweep_incoming, &AutoDjSettings::default());

        let cut_outgoing = track(59.0, 120.0, 0.8, 0.9, 0.1);
        let cut_incoming = track(180.0, 90.0, 0.8, 0.2, 0.1);
        let downbeat_cut =
            AutoDjDirector::plan(&cut_outgoing, &cut_incoming, &AutoDjSettings::default());

        let all = vec![
            off,
            beat_aligned,
            crossfade,
            smart,
            filter_sweep,
            downbeat_cut,
        ];
        let mut seen: Vec<TransitionStyle> = all.iter().map(|decision| decision.style).collect();
        seen.sort();
        seen.dedup();
        assert!(
            !seen.is_empty(),
            "Director scenarios must produce transition styles"
        );
        all
    }

    fn close(left: f64, right: f64, tolerance: f64) -> bool {
        (left - right).abs() <= tolerance
    }

    fn manual_decision(
        style: TransitionStyle,
        outgoing_start_secs: f64,
        outgoing_end_secs: f64,
        incoming_play_at_secs: f64,
        fade_in_secs: f64,
        effects: Vec<TransitionEffect>,
    ) -> TransitionDecision {
        TransitionDecision {
            style,
            outgoing_start_secs,
            outgoing_end_secs,
            incoming_play_at_secs,
            incoming_start_secs: 0.0,
            overlap_secs: (outgoing_end_secs - incoming_play_at_secs).max(0.0),
            fade_in_secs,
            fade_out_secs: outgoing_end_secs - outgoing_start_secs,
            crossfade_bars: None,
            effects,
            score: 0,
            reasons: vec!["manual test decision".to_owned()],
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        }
    }

    #[test]
    fn all_director_styles_fade_always_present_and_curves_never_exceed_one() {
        for decision in decisions_for_all_styles() {
            let automation = TransitionAutomation::new(&decision);
            assert!(
                automation.fade_in_secs() > 0.0,
                "{:?} must have an incoming fade-in",
                automation.style()
            );
            assert!(
                automation.fade_out_secs() > 0.0,
                "{:?} must have an outgoing fade-out",
                automation.style()
            );
            assert!(automation.fade_out_secs() <= automation.outgoing_end_secs() + 1e-9);
            assert!(close(
                automation.fade_out_secs(),
                decision.outgoing_end_secs - decision.outgoing_start_secs,
                1e-9
            ));

            let out_start = automation.outgoing_start_secs();
            let out_end = automation.outgoing_end_secs();
            let in_play = automation.incoming_play_at_secs();
            let fade_in = automation.fade_in_secs();
            let overlap = automation.overlap_secs();

            if automation.is_overlapping() {
                assert!(overlap > 0.0, "{:?} must overlap", automation.style());
                assert!(close(in_play, out_start, 1e-9));
                assert!(close(overlap, out_end - out_start, 1e-9));
                assert!(close(fade_in, overlap, 1e-9));
            } else {
                assert_eq!(overlap, 0.0, "sequential styles never overlap");
                assert!(close(in_play, out_end, 1e-9));
                assert!(in_play >= out_end - 1e-9);
            }

            // Outgoing fade-out is present and centered between 0 and 1.
            let for_mid = automation.outgoing_gain_at(out_start + (out_end - out_start) * 0.5);
            assert!(
                for_mid > 0.1 && for_mid < 0.95,
                "{:?} mid fade-out gain {for_mid}",
                automation.style()
            );
            // Incoming fade-in is present and centered between 0 and 1.
            let fin_mid = automation.incoming_gain_at(in_play + fade_in * 0.5);
            assert!(
                fin_mid > 0.1 && fin_mid < 0.95,
                "{:?} mid fade-in gain {fin_mid}",
                automation.style()
            );

            let timeline_end = in_play + fade_in + 1.0;
            let steps = 800;
            for step in 0..=steps {
                let t = timeline_end * f64::from(step) / f64::from(steps);
                let out_gain = automation.outgoing_gain_at(t);
                let in_gain = automation.incoming_gain_at(t);
                assert!(out_gain.is_finite() && in_gain.is_finite());
                assert!((0.0..=1.0).contains(&out_gain), "outgoing gain {out_gain}");
                assert!((0.0..=1.0).contains(&in_gain), "incoming gain {in_gain}");
                if t >= out_end {
                    assert_eq!(out_gain, 0.0);
                }
                if t < in_play {
                    assert_eq!(in_gain, 0.0);
                }
                if t >= in_play + fade_in {
                    assert!((in_gain - 1.0).abs() < 1e-6);
                }
            }
            assert_eq!(automation.outgoing_gain_at(out_end), 0.0);
            assert_eq!(automation.incoming_gain_at(in_play), 0.0);
            assert!((automation.incoming_gain_at(in_play + fade_in) - 1.0).abs() < 1e-6);
            assert_eq!(automation.outgoing_gain_at(f64::NAN), 0.0);
            assert_eq!(automation.incoming_gain_at(f64::NAN), 0.0);
        }
    }

    #[test]
    fn equal_power_crossfade_is_complementary() {
        let decision = decisions_for_all_styles()
            .into_iter()
            .find(|decision| decision.style == TransitionStyle::CrossfadeBarAligned)
            .unwrap_or_else(|| {
                manual_decision(
                    TransitionStyle::CrossfadeBarAligned,
                    2.0,
                    6.0,
                    2.0,
                    4.0,
                    Vec::new(),
                )
            });
        let automation = TransitionAutomation::new(&decision);
        let start = automation.outgoing_start_secs();
        let end = automation.outgoing_end_secs();
        assert!(close(start, automation.incoming_play_at_secs(), 1e-9));
        assert!((automation.outgoing_gain_at(start) - 1.0).abs() < 1e-6);
        assert_eq!(automation.incoming_gain_at(start), 0.0);
        assert_eq!(automation.outgoing_gain_at(end), 0.0);
        assert!((automation.incoming_gain_at(end) - 1.0).abs() < 1e-6);
        let midpoint = (start + end) * 0.5;
        let out_mid = f64::from(automation.outgoing_gain_at(midpoint));
        let in_mid = f64::from(automation.incoming_gain_at(midpoint));
        assert!((out_mid - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-5);
        assert!((in_mid - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-5);
        for step in 0..=200 {
            let t = start + (end - start) * f64::from(step) / 200.0;
            let out_gain = f64::from(automation.outgoing_gain_at(t));
            let in_gain = f64::from(automation.incoming_gain_at(t));
            assert!((out_gain * out_gain + in_gain * in_gain - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn sequential_styles_have_zero_overlap_and_no_simultaneous_audio() {
        for decision in decisions_for_all_styles() {
            if is_overlapping_style(decision.style) {
                continue;
            }
            let automation = TransitionAutomation::new(&decision);
            assert_eq!(automation.overlap_secs(), 0.0);
            assert_eq!(automation.bass_swap(), None);
            assert_eq!(automation.filter_sweep(), None);
            assert!(close(
                automation.incoming_play_at_secs(),
                automation.outgoing_end_secs(),
                1e-9
            ));
            for step in 0..=500 {
                let t = f64::from(step) * 0.13;
                assert!(
                    !(automation.outgoing_gain_at(t) > 0.0 && automation.incoming_gain_at(t) > 0.0),
                    "sequential style {:?} had simultaneous decks at {t}s",
                    automation.style()
                );
            }
        }

        // Even a malformed sequential decision with a bogus overlap is forced sequential.
        let malformed = manual_decision(
            TransitionStyle::FadeOutIn,
            8.0,
            10.0,
            6.0,
            1.0,
            vec![TransitionEffect::BassSwap {
                low_shelf_hz: 200.0,
                cut_db: -12.0,
                swap_at_fraction: 0.5,
            }],
        );
        let automation = TransitionAutomation::new(&malformed);
        assert_eq!(automation.overlap_secs(), 0.0);
        assert!(close(automation.incoming_play_at_secs(), 10.0, 1e-9));
        assert!(automation.bass_swap().is_none());
        assert_eq!(automation.outgoing_gain_at(10.0), 0.0);
        assert_eq!(automation.incoming_gain_at(10.0), 0.0);
    }

    #[test]
    fn bass_swap_occurs_at_the_midpoint() {
        let decision = decisions_for_all_styles()
            .into_iter()
            .find(|decision| decision.style == TransitionStyle::BassSwapCrossfade)
            .unwrap_or_else(|| {
                manual_decision(
                    TransitionStyle::BassSwapCrossfade,
                    0.0,
                    2.0,
                    0.0,
                    2.0,
                    vec![TransitionEffect::BassSwap {
                        low_shelf_hz: 200.0,
                        cut_db: -12.0,
                        swap_at_fraction: 0.5,
                    }],
                )
            });
        let automation = TransitionAutomation::new(&decision);
        let swap = automation.bass_swap().expect("bass swap schedule");
        assert!((swap.cut_db - (-12.0)).abs() < 1e-6);
        assert!((swap.swap_at_fraction - 0.5).abs() < 1e-6);
        assert!(close(
            swap.overlap_start_secs,
            automation.outgoing_start_secs(),
            1e-9
        ));
        assert!(close(swap.overlap_secs, automation.overlap_secs(), 1e-9));

        let start = swap.overlap_start_secs;
        let overlap = swap.overlap_secs;
        let midpoint = start + overlap * f64::from(swap.swap_at_fraction);
        let before = start + overlap * 0.25;
        let after = start + overlap * 0.75;

        // Before the midpoint incoming is cut and outgoing is flat.
        for t in [start, before, midpoint - 1e-4] {
            assert_eq!(automation.bass_swap_db(Deck::Outgoing, t), 0.0);
            assert_eq!(automation.bass_swap_db(Deck::Incoming, t), swap.cut_db);
        }
        // At and after the midpoint the roles are swapped.
        for t in [midpoint, after, start + overlap * 1.5] {
            assert_eq!(automation.bass_swap_db(Deck::Outgoing, t), swap.cut_db);
            assert_eq!(automation.bass_swap_db(Deck::Incoming, t), 0.0);
        }
        // Before the overlap begins, incoming is still scheduled cut and outgoing flat.
        assert_eq!(automation.bass_swap_db(Deck::Outgoing, start - 1.0), 0.0);
        assert_eq!(
            automation.bass_swap_db(Deck::Incoming, start - 1.0),
            swap.cut_db
        );
    }

    #[test]
    fn filter_sweep_is_monotonic_logarithmic_and_clamped() {
        let decision = decisions_for_all_styles()
            .into_iter()
            .find(|decision| decision.style == TransitionStyle::FilterSweepCrossfade)
            .unwrap_or_else(|| {
                manual_decision(
                    TransitionStyle::FilterSweepCrossfade,
                    0.0,
                    2.0,
                    0.0,
                    2.0,
                    vec![TransitionEffect::FilterSweep {
                        low_pass_start_hz: 20_000,
                        low_pass_end_hz: 1_000,
                    }],
                )
            });
        let automation = TransitionAutomation::new(&decision);
        let sweep = automation.filter_sweep().expect("sweep schedule");
        assert!((sweep.low_pass_start_hz - 20_000.0).abs() < 1e-3);
        assert!((sweep.low_pass_end_hz - 1_000.0).abs() < 1e-3);
        let start = sweep.overlap_start_secs;
        let end = start + sweep.overlap_secs;
        let start_cutoff = automation
            .filter_sweep_cutoff_hz(start)
            .expect("cutoff at start");
        let mid_cutoff = automation
            .filter_sweep_cutoff_hz((start + end) * 0.5)
            .expect("cutoff at midpoint");
        let end_cutoff = automation
            .filter_sweep_cutoff_hz(end)
            .expect("cutoff at end");
        assert!((start_cutoff - 20_000.0).abs() < 1e-2);
        assert!((mid_cutoff - (20_000.0_f32 * 1_000.0).sqrt()).abs() < 1.0);
        assert!((end_cutoff - 1_000.0).abs() < 1e-2);
        assert!(
            (automation
                .filter_sweep_cutoff_hz(start - 2.0)
                .expect("before")
                - 20_000.0)
                .abs()
                < 1e-2
        );
        assert!(
            (automation.filter_sweep_cutoff_hz(end + 2.0).expect("after") - 1_000.0).abs() < 1e-2
        );

        let mut previous = f32::INFINITY;
        for step in 0..=400 {
            let t = start + (end - start) * f64::from(step) / 400.0;
            let cutoff = automation.filter_sweep_cutoff_hz(t).expect("cutoff");
            assert!(cutoff.is_finite());
            assert!(cutoff <= previous + 1e-3, "sweep must not increase");
            previous = cutoff;
        }
    }

    fn sine_gain_db(
        automation: &TransitionAutomation,
        deck: Deck,
        frequency_hz: f32,
        measure_start_secs: f64,
        measure_end_secs: f64,
        total_end_secs: f64,
    ) -> f32 {
        let sample_rate = 48_000_u32;
        let mut processor = DeckProcessor::new(automation, deck, sample_rate, 1);
        let total_frames = (total_end_secs * f64::from(sample_rate)).round() as usize;
        let start_frame = (measure_start_secs * f64::from(sample_rate)).round() as usize;
        let end_frame = (measure_end_secs * f64::from(sample_rate)).round() as usize;
        let mut input_energy = 0.0_f64;
        let mut output_energy = 0.0_f64;
        for frame_index in 0..total_frames {
            let t = frame_index as f64 / f64::from(sample_rate);
            let input = (2.0 * std::f64::consts::PI * f64::from(frequency_hz) * t).sin() as f32;
            let mut frame = [input];
            if !processor.process_frame(&mut frame) {
                break;
            }
            if (start_frame..end_frame).contains(&frame_index) {
                let gain = automation.deck_gain(deck, t);
                if gain > 1e-3 {
                    let compensated = f64::from(frame[0] / gain);
                    input_energy += f64::from(input) * f64::from(input);
                    output_energy += compensated * compensated;
                }
            }
        }
        if input_energy <= 0.0 || output_energy <= 0.0 {
            return f32::NEG_INFINITY;
        }
        10.0 * (output_energy / input_energy).log10() as f32
    }

    #[test]
    fn bass_swap_low_shelf_attenuates_lows_and_keeps_highs() {
        let automation = TransitionAutomation::new(&manual_decision(
            TransitionStyle::BassSwapCrossfade,
            0.0,
            2.0,
            0.0,
            0.5,
            vec![TransitionEffect::BassSwap {
                low_shelf_hz: 200.0,
                cut_db: -12.0,
                swap_at_fraction: 0.5,
            }],
        ))
        .with_outgoing_fade_in(0.0);

        // Incoming after its fade-in (0.5s) and before the swap at 1.0s: shelf is cutting -12 dB.
        let low_db = sine_gain_db(&automation, Deck::Incoming, 50.0, 0.55, 0.95, 1.0);
        let high_db = sine_gain_db(&automation, Deck::Incoming, 4_000.0, 0.55, 0.95, 1.0);
        assert!(
            low_db < -10.0 && low_db > -13.5,
            "expected ~-12 dB low shelf cut at 50 Hz, got {low_db} dB"
        );
        assert!(
            high_db.abs() < 1.5,
            "expected ~0 dB at 4 kHz above shelf, got {high_db} dB"
        );

        // Outgoing after the swap at 1.0s: high shelf output? low shelf cut applies to outgoing.
        let outgoing_low_db = sine_gain_db(&automation, Deck::Outgoing, 50.0, 1.05, 1.35, 1.4);
        let outgoing_high_db = sine_gain_db(&automation, Deck::Outgoing, 4_000.0, 1.05, 1.35, 1.4);
        assert!(
            outgoing_low_db < -10.0 && outgoing_low_db > -13.5,
            "expected ~-12 dB outgoing low shelf cut after swap, got {outgoing_low_db} dB"
        );
        assert!(
            outgoing_high_db.abs() < 1.5,
            "expected ~0 dB outgoing highs after swap, got {outgoing_high_db} dB"
        );
    }

    #[test]
    fn filter_sweep_lowpass_attenuates_highs_over_time() {
        let automation = TransitionAutomation::new(&manual_decision(
            TransitionStyle::FilterSweepCrossfade,
            0.0,
            2.0,
            0.0,
            2.0,
            vec![TransitionEffect::FilterSweep {
                low_pass_start_hz: 20_000,
                low_pass_end_hz: 1_000,
            }],
        ));
        // 6 kHz tone: passes at the start (cutoff ~20 kHz) and is strongly cut near the end
        // (cutoff approaching 1 kHz).
        let early_db = sine_gain_db(&automation, Deck::Outgoing, 6_000.0, 0.05, 0.25, 0.3);
        let late_db = sine_gain_db(&automation, Deck::Outgoing, 6_000.0, 1.65, 1.95, 2.0);
        assert!(
            early_db > -3.0,
            "6 kHz should mostly pass at sweep start, got {early_db} dB"
        );
        assert!(
            late_db < -12.0,
            "6 kHz should be strongly attenuated at sweep end, got {late_db} dB"
        );
        assert!(late_db < early_db - 8.0);
    }

    #[test]
    fn long_blend_and_echo_out_are_overlapping_equal_power_styles() {
        for style in [TransitionStyle::LongBlend, TransitionStyle::EchoOut] {
            assert!(is_overlapping_style(style));
            let decision = manual_decision(style, 2.0, 6.0, 2.0, 4.0, Vec::new());
            let automation = TransitionAutomation::new(&decision);
            assert!(automation.is_overlapping());
            assert!(close(automation.overlap_secs(), 4.0, 1e-9));
            assert!(close(automation.incoming_play_at_secs(), 2.0, 1e-9));
            assert!(close(automation.fade_in_secs(), 4.0, 1e-9));
            let start = automation.outgoing_start_secs();
            let end = automation.outgoing_end_secs();
            assert!((automation.outgoing_gain_at(start) - 1.0).abs() < 1e-6);
            assert_eq!(automation.incoming_gain_at(start), 0.0);
            assert_eq!(automation.outgoing_gain_at(end), 0.0);
            assert!((automation.incoming_gain_at(end) - 1.0).abs() < 1e-6);
            let midpoint = (start + end) * 0.5;
            let outgoing = f64::from(automation.outgoing_gain_at(midpoint));
            let incoming = f64::from(automation.incoming_gain_at(midpoint));
            assert!(
                (outgoing - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-5,
                "{style:?} outgoing midpoint {outgoing}"
            );
            assert!(
                (incoming - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-5,
                "{style:?} incoming midpoint {incoming}"
            );
        }
    }

    #[test]
    fn high_pass_in_cutoff_is_logarithmic_monotonic_and_clamped() {
        let automation = TransitionAutomation::new(&manual_decision(
            TransitionStyle::FilterSweepCrossfade,
            0.0,
            2.0,
            0.0,
            2.0,
            vec![
                TransitionEffect::FilterSweep {
                    low_pass_start_hz: 20_000,
                    low_pass_end_hz: 1_000,
                },
                TransitionEffect::HighPassIn {
                    high_pass_start_hz: 200,
                    high_pass_end_hz: 8_000,
                },
            ],
        ));
        let schedule = automation.high_pass_in().expect("high-pass schedule");
        assert!((schedule.high_pass_start_hz - 200.0).abs() < 1e-3);
        assert!((schedule.high_pass_end_hz - 8_000.0).abs() < 1e-3);
        assert!(
            automation.filter_sweep().is_some(),
            "old sweep still scheduled"
        );
        let start = schedule.overlap_start_secs;
        let end = start + schedule.overlap_secs;
        let start_hz = automation
            .high_pass_cutoff_hz(start)
            .expect("cutoff at start");
        let mid_hz = automation
            .high_pass_cutoff_hz((start + end) * 0.5)
            .expect("cutoff at midpoint");
        let end_hz = automation.high_pass_cutoff_hz(end).expect("cutoff at end");
        assert!((start_hz - 200.0).abs() < 1e-2);
        assert!((mid_hz - (200.0_f32 * 8_000.0).sqrt()).abs() < 1.0);
        assert!((end_hz - 8_000.0).abs() < 1e-2);
        assert!(
            (automation.high_pass_cutoff_hz(start - 2.0).expect("before") - 200.0).abs() < 1e-2
        );
        assert!((automation.high_pass_cutoff_hz(end + 2.0).expect("after") - 8_000.0).abs() < 1e-2);

        let mut previous = 0.0_f32;
        for step in 0..=400 {
            let t = start + (end - start) * f64::from(step) / 400.0;
            let cutoff = automation.high_pass_cutoff_hz(t).expect("cutoff");
            assert!(cutoff.is_finite());
            assert!(cutoff >= previous - 1e-3, "sweep must not decrease");
            previous = cutoff;
        }
    }

    #[test]
    fn high_pass_in_filters_incoming_deck_only() {
        let automation = TransitionAutomation::new(&manual_decision(
            TransitionStyle::FilterSweepCrossfade,
            0.0,
            2.0,
            0.0,
            2.0,
            vec![TransitionEffect::HighPassIn {
                high_pass_start_hz: 1_000,
                high_pass_end_hz: 1_000,
            }],
        ));
        let low_db = sine_gain_db(&automation, Deck::Incoming, 100.0, 0.5, 1.5, 2.0);
        let high_db = sine_gain_db(&automation, Deck::Incoming, 6_000.0, 0.5, 1.5, 2.0);
        assert!(
            low_db < -20.0,
            "expected high-pass cut at 100 Hz, got {low_db} dB"
        );
        assert!(
            high_db.abs() < 1.5,
            "expected ~0 dB at 6 kHz, got {high_db} dB"
        );

        // HighPassIn applies to the incoming deck only; the outgoing deck passes lows untouched.
        let outgoing_low_db = sine_gain_db(&automation, Deck::Outgoing, 100.0, 0.1, 0.5, 0.6);
        assert!(
            outgoing_low_db.abs() < 1.0,
            "outgoing deck must not be high-passed, got {outgoing_low_db} dB"
        );

        // Without the effect the incoming deck is not filtered.
        let bypass = TransitionAutomation::new(&manual_decision(
            TransitionStyle::FilterSweepCrossfade,
            0.0,
            2.0,
            0.0,
            2.0,
            Vec::new(),
        ));
        assert!(bypass.high_pass_cutoff_hz(0.0).is_none());
        let bypass_low_db = sine_gain_db(&bypass, Deck::Incoming, 100.0, 0.5, 1.5, 2.0);
        assert!(bypass_low_db.abs() < 0.5, "bypass low {bypass_low_db} dB");
    }

    #[test]
    fn echo_out_delay_line_repeats_decay_and_tail_is_bounded() {
        let sample_rate = 1_000_u32;
        let automation = TransitionAutomation::new(&manual_decision(
            TransitionStyle::EchoOut,
            0.0,
            2.0,
            0.0,
            2.0,
            vec![TransitionEffect::EchoOut {
                delay_secs: 0.1,
                feedback: 0.5,
                wet_mix: 0.5,
            }],
        ));
        assert_eq!(automation.echo_out_params(), Some((0.1, 0.5, 0.5)));
        let mut processor = DeckProcessor::new(&automation, Deck::Outgoing, sample_rate, 2);
        let mut mono_output = Vec::with_capacity(2_000);
        for frame_index in 0..2_000 {
            let input = if frame_index == 0 { 1.0_f32 } else { 0.0 };
            let mut frame = [input, input];
            assert!(processor.process_frame(&mut frame));
            assert!(frame.iter().all(|sample| sample.is_finite()));
            assert!((frame[0] - frame[1]).abs() < 1e-6);
            mono_output.push(frame[0]);
        }
        assert!(processor.is_finished());
        assert!(!processor.process_frame(&mut [1.0, 1.0]));
        assert!((mono_output[0] - 1.0).abs() < 1e-6);
        assert!(mono_output[50].abs() < 1e-6);
        assert!((mono_output[100] - 0.5).abs() < 1e-4);
        assert!((mono_output[200] - 0.25).abs() < 1e-4);
        assert!((mono_output[300] - 0.125).abs() < 1e-4);
        let peak = mono_output
            .iter()
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
        assert!(peak <= 1.5, "echo tail must stay bounded, peak {peak}");

        // The wet echo is faded out during the last 80 ms before outgoing_end_secs.
        let tail = TransitionAutomation::new(&manual_decision(
            TransitionStyle::EchoOut,
            1.8,
            2.0,
            1.8,
            0.2,
            vec![TransitionEffect::EchoOut {
                delay_secs: 0.05,
                feedback: 0.5,
                wet_mix: 0.5,
            }],
        ));
        let mut processor = DeckProcessor::new(&tail, Deck::Outgoing, sample_rate, 1);
        let mut tail_output = Vec::with_capacity(2_000);
        for frame_index in 0..2_000 {
            let input = if frame_index == 1_800 { 1.0_f32 } else { 0.0 };
            let mut frame = [input];
            assert!(processor.process_frame(&mut frame));
            assert!(frame[0].is_finite());
            tail_output.push(frame[0]);
        }
        assert!((tail_output[1_850] - 0.5).abs() < 1e-4);
        assert!((tail_output[1_900] - 0.25).abs() < 1e-4);
        // At t=1.95s the remaining window is 50 ms: wet fade = 0.05/0.08 = 0.625.
        assert!((tail_output[1_950] - 0.078_125).abs() < 1e-3);

        // EchoOut never runs on the incoming deck: output matches the same schedule without echo.
        let plain = TransitionAutomation::new(&manual_decision(
            TransitionStyle::EchoOut,
            0.0,
            2.0,
            0.0,
            2.0,
            Vec::new(),
        ));
        let mut with_echo = DeckProcessor::new(&automation, Deck::Incoming, sample_rate, 1);
        let mut without_echo = DeckProcessor::new(&plain, Deck::Incoming, sample_rate, 1);
        for frame_index in 0..2_000usize {
            let input = if frame_index.is_multiple_of(40) {
                0.5
            } else {
                0.0
            };
            let mut echoed_frame = [input];
            let mut plain_frame = [input];
            assert!(with_echo.process_frame(&mut echoed_frame));
            assert!(without_echo.process_frame(&mut plain_frame));
            assert!((echoed_frame[0] - plain_frame[0]).abs() < 1e-6);
        }
    }

    #[test]
    fn render_transition_pcm_applies_high_pass_in_and_echo_out() {
        let sample_rate = 1_000_u32;
        let frames = 1_000_usize;
        let outgoing_silence = vec![0.0_f32; frames];
        let incoming_tone = constant_sine(frames, sample_rate, 1, 100.0, 0.25);
        let high_pass = TransitionAutomation::new(&manual_decision(
            TransitionStyle::FilterSweepCrossfade,
            0.0,
            1.0,
            0.0,
            1.0,
            vec![
                TransitionEffect::FilterSweep {
                    low_pass_start_hz: 20_000,
                    low_pass_end_hz: 1_000,
                },
                TransitionEffect::HighPassIn {
                    high_pass_start_hz: 2_000,
                    high_pass_end_hz: 2_000,
                },
            ],
        ));
        let bypass = TransitionAutomation::new(&manual_decision(
            TransitionStyle::FilterSweepCrossfade,
            0.0,
            1.0,
            0.0,
            1.0,
            Vec::new(),
        ));
        let high_pass_output = render_transition_pcm(
            &outgoing_silence,
            &incoming_tone,
            sample_rate,
            1,
            &high_pass,
        );
        let bypass_output =
            render_transition_pcm(&outgoing_silence, &incoming_tone, sample_rate, 1, &bypass);
        assert!(!high_pass_output.is_empty());
        assert!(high_pass_output.iter().all(|sample| sample.is_finite()));
        let energy = |samples: &[f32]| {
            samples
                .iter()
                .map(|sample| f64::from(*sample) * f64::from(*sample))
                .sum::<f64>()
        };
        assert!(
            energy(&high_pass_output) < energy(&bypass_output) * 0.25,
            "high-pass render should attenuate the low incoming tone"
        );

        let mut outgoing_impulse = vec![0.0_f32; frames];
        outgoing_impulse[0] = 1.0;
        let incoming_silence = vec![0.0_f32; frames];
        let echo = TransitionAutomation::new(&manual_decision(
            TransitionStyle::EchoOut,
            0.0,
            1.0,
            0.0,
            1.0,
            vec![TransitionEffect::EchoOut {
                delay_secs: 0.1,
                feedback: 0.5,
                wet_mix: 0.5,
            }],
        ));
        let echo_output = crate::render::render_transition_pcm_unlimited(
            &outgoing_impulse,
            &incoming_silence,
            sample_rate,
            1,
            &echo,
        );
        assert_eq!(echo_output.len(), frames);
        assert!(echo_output.iter().all(|sample| sample.is_finite()));
        assert!((echo_output[100] - 0.5).abs() < 1e-4);
        assert!((echo_output[200] - 0.25).abs() < 1e-4);

        let dry = TransitionAutomation::new(&manual_decision(
            TransitionStyle::EchoOut,
            0.0,
            1.0,
            0.0,
            1.0,
            Vec::new(),
        ));
        let dry_output = crate::render::render_transition_pcm_unlimited(
            &outgoing_impulse,
            &incoming_silence,
            sample_rate,
            1,
            &dry,
        );
        assert_eq!(dry_output.len(), frames);
        assert!(dry_output[100].abs() < 1e-6);
    }

    #[test]
    fn invalid_decisions_are_sanitized_without_panics() {
        let decision = TransitionDecision {
            style: TransitionStyle::BassSwapCrossfade,
            outgoing_start_secs: f64::NAN,
            outgoing_end_secs: 10.0,
            incoming_play_at_secs: -4.0,
            incoming_start_secs: f64::NAN,
            overlap_secs: -1.0,
            fade_in_secs: -2.0,
            fade_out_secs: f64::NAN,
            crossfade_bars: Some(1),
            effects: vec![
                TransitionEffect::BassSwap {
                    low_shelf_hz: f32::NAN,
                    cut_db: f32::INFINITY,
                    swap_at_fraction: f32::NAN,
                },
                TransitionEffect::FilterSweep {
                    low_pass_start_hz: 0,
                    low_pass_end_hz: u32::MAX,
                },
                TransitionEffect::HighPassIn {
                    high_pass_start_hz: 0,
                    high_pass_end_hz: u32::MAX,
                },
                TransitionEffect::EchoOut {
                    delay_secs: f32::NAN,
                    feedback: f32::INFINITY,
                    wet_mix: f32::NAN,
                },
            ],
            score: 0,
            reasons: Vec::new(),
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        let automation = TransitionAutomation::new(&decision);
        for value in [
            automation.outgoing_start_secs(),
            automation.outgoing_end_secs(),
            automation.incoming_play_at_secs(),
            automation.incoming_start_secs(),
            automation.overlap_secs(),
            automation.fade_in_secs(),
            automation.fade_out_secs(),
        ] {
            assert!(value.is_finite() && value >= 0.0);
        }
        assert!(automation.outgoing_end_secs() >= automation.outgoing_start_secs());
        assert!(automation.incoming_play_at_secs() >= automation.outgoing_start_secs());
        assert!(automation.incoming_play_at_secs() <= automation.outgoing_end_secs());
        let swap = automation.bass_swap().expect("sanitized swap");
        assert!(swap.low_shelf_hz.is_finite() && swap.low_shelf_hz > 0.0);
        assert!(swap.cut_db.is_finite());
        assert!((0.0..=1.0).contains(&swap.swap_at_fraction));
        let sweep = automation.filter_sweep().expect("sanitized sweep");
        assert!(sweep.low_pass_start_hz.is_finite() && sweep.low_pass_start_hz > 0.0);
        assert!(sweep.low_pass_end_hz.is_finite() && sweep.low_pass_end_hz > 0.0);
        let high_pass = automation
            .high_pass_cutoff_hz(0.0)
            .expect("sanitized high-pass");
        assert!(high_pass.is_finite() && high_pass > 0.0);
        let (delay, feedback, wet_mix) = automation.echo_out_params().expect("sanitized echo");
        assert!((0.05..=2.0).contains(&delay));
        assert!((0.0..=0.9).contains(&feedback));
        assert!((0.0..=1.0).contains(&wet_mix));

        let mut processor = DeckProcessor::new(&automation, Deck::Outgoing, 48_000, 2);
        let mut frame = [0.25_f32, -0.25_f32];
        for _ in 0..1000 {
            if !processor.process_frame(&mut frame) {
                break;
            }
            assert!(frame.iter().all(|sample| sample.is_finite()));
            assert!(frame.iter().all(|sample| sample.abs() <= 0.5));
        }

        // With zero duration there is no overlap, so effects are not scheduled at all.
        let mut no_overlap = decision.clone();
        no_overlap.outgoing_end_secs = 0.0;
        let automation = TransitionAutomation::new(&no_overlap);
        assert_eq!(automation.overlap_secs(), 0.0);
        assert!(automation.bass_swap().is_none());
        assert!(automation.filter_sweep().is_none());
        assert!(automation.high_pass_cutoff_hz(0.0).is_none());
        assert!(automation.echo_out_params().is_none());

        // A zero-fade hand-crafted decision still gets a safety fade, not a hard cut.
        let zero_fade = manual_decision(
            TransitionStyle::DownbeatCut,
            9.8,
            10.0,
            10.0,
            0.0,
            Vec::new(),
        );
        let automation = TransitionAutomation::new(&zero_fade);
        assert!(automation.fade_in_secs() >= MIN_SAFETY_FADE_SECS - 1e-9);
        assert!(automation.fade_out_secs() >= MIN_SAFETY_FADE_SECS - 1e-9);
        let mid = automation.incoming_gain_at(10.0 + MIN_SAFETY_FADE_SECS * 0.5);
        assert!(mid > 0.1 && mid < 0.95);
    }

    fn constant_sine(
        frames: usize,
        sample_rate: u32,
        channels: u16,
        frequency: f32,
        amp: f32,
    ) -> Vec<f32> {
        let channels = usize::from(channels);
        let mut samples = Vec::with_capacity(frames * channels);
        for frame in 0..frames {
            let t = frame as f64 / f64::from(sample_rate);
            let value = (2.0 * std::f64::consts::PI * f64::from(frequency) * t).sin() as f32 * amp;
            for _ in 0..channels {
                samples.push(value);
            }
        }
        samples
    }

    #[test]
    fn render_transition_pcm_follows_gain_schedules_for_all_styles() {
        for decision in decisions_for_all_styles() {
            let automation = TransitionAutomation::new(&decision);
            let sample_rate = 8_000_u32;
            let outgoing_end = automation.outgoing_end_secs();
            let outgoing_frames = ((outgoing_end + 0.1) * f64::from(sample_rate)).ceil() as usize;
            let incoming_secs = automation.incoming_start_secs()
                + automation.incoming_play_at_secs()
                + automation.fade_in_secs()
                + 0.5;
            let incoming_frames = (incoming_secs * f64::from(sample_rate)).ceil() as usize;
            let outgoing_pcm = constant_sine(outgoing_frames, sample_rate, 1, 220.0, 0.2);
            let incoming_pcm = constant_sine(incoming_frames, sample_rate, 1, 330.0, 0.2);
            let output =
                render_transition_pcm(&outgoing_pcm, &incoming_pcm, sample_rate, 1, &automation);
            assert!(
                !output.is_empty(),
                "{:?} render was empty",
                automation.style()
            );
            assert!(output.iter().all(|sample| sample.is_finite()));
            let peak = output
                .iter()
                .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
            assert!(peak > 0.02, "{:?} render is silent", automation.style());
            let peak_limit = if automation.echo_out_params().is_some() {
                1.5
            } else {
                0.6
            };
            assert!(
                peak <= peak_limit,
                "{:?} render peak unexpectedly large: {peak}",
                automation.style()
            );
        }
    }

    #[test]
    fn render_transition_pcm_matches_offline_gain_model_exactly() {
        // Sequential fade-out then fade-in with DC inputs so output == sum of gains.
        let sequential = TransitionAutomation::new(&manual_decision(
            TransitionStyle::FadeOutIn,
            8.0,
            10.0,
            10.0,
            1.0,
            Vec::new(),
        ));
        let sample_rate = 1_000_u32;
        // Keep the DC input below the limiter ceiling so the limiter stays transparent.
        let input_level = 0.4_f32;
        let outgoing_pcm = vec![input_level; 11 * sample_rate as usize];
        let incoming_pcm = vec![input_level; (sample_rate as usize) * 3];
        let output =
            render_transition_pcm(&outgoing_pcm, &incoming_pcm, sample_rate, 1, &sequential);

        for (frame, value) in output.iter().enumerate() {
            let t = frame as f64 / f64::from(sample_rate);
            let expected = f64::from(sequential.outgoing_gain_at(t))
                + f64::from(sequential.incoming_gain_at(t));
            let expected = expected * f64::from(input_level);
            assert!(
                (f64::from(*value) - expected).abs() < 1e-4,
                "frame {frame} t={t}: {value} vs {expected}"
            );
        }
        // At the handoff both decks are silent (fade completes before fade-in starts).
        let handoff = 10 * sample_rate as usize;
        assert!(output[handoff].abs() < 1e-6);
        // Outgoing is silent before handoff once the fade has run; check the fade midpoint.
        let mid_fade_out = output[9 * sample_rate as usize];
        assert!((mid_fade_out - 0.5 * input_level).abs() < 1e-3);
        // Incoming reaches full level after its fade-in.
        let after_fade_in = output[(10 * sample_rate + sample_rate) as usize];
        assert!((after_fade_in - input_level).abs() < 1e-3);

        // Equal-power crossfade with DC inputs.
        let crossfade = TransitionAutomation::new(&manual_decision(
            TransitionStyle::CrossfadeBarAligned,
            8.0,
            10.0,
            8.0,
            2.0,
            Vec::new(),
        ));
        let output =
            render_transition_pcm(&outgoing_pcm, &incoming_pcm, sample_rate, 1, &crossfade);
        for (frame, value) in output.iter().enumerate() {
            let t = frame as f64 / f64::from(sample_rate);
            let expected = (f64::from(crossfade.outgoing_gain_at(t))
                + f64::from(crossfade.incoming_gain_at(t)))
                * f64::from(input_level);
            assert!((f64::from(*value) - expected).abs() < 1e-4);
        }
        let midpoint = output[9 * sample_rate as usize];
        assert!((midpoint - input_level * std::f32::consts::SQRT_2).abs() < 1e-3);
    }

    #[test]
    fn deck_processor_stops_outgoing_at_outgoing_end() {
        let automation = TransitionAutomation::new(&manual_decision(
            TransitionStyle::FadeOutIn,
            1.0,
            2.0,
            2.0,
            1.0,
            Vec::new(),
        ))
        .with_outgoing_fade_in(0.5);
        let sample_rate = 1_000_u32;
        let mut processor = DeckProcessor::new(&automation, Deck::Outgoing, sample_rate, 2);
        let mut frames_processed = 0_u32;
        let mut frame = [0.5_f32, -0.5_f32];
        while processor.process_frame(&mut frame) {
            frames_processed += 1;
            assert!(frames_processed <= 10_000);
        }
        assert_eq!(frames_processed, sample_rate * 2);
        assert!(processor.is_finished());
        // Fade-in is applied at the start of the outgoing deck.
        let mut start_processor = DeckProcessor::new(&automation, Deck::Outgoing, sample_rate, 1);
        let mut first = [1.0_f32];
        assert!(start_processor.process_frame(&mut first));
        assert!(first[0].abs() < 1e-6);
    }

    #[test]
    fn new_effect_schedules_are_sanitized_and_processed_without_panics() {
        let decision = manual_decision(
            TransitionStyle::BassSwapCrossfade,
            0.0,
            2.0,
            0.0,
            2.0,
            vec![
                TransitionEffect::ResonantFilterSweep {
                    low_pass_start_hz: 0,
                    low_pass_end_hz: u32::MAX,
                    resonance_q: f32::NAN,
                },
                TransitionEffect::ResonantHighPassIn {
                    high_pass_start_hz: 0,
                    high_pass_end_hz: u32::MAX,
                    resonance_q: 99.0,
                },
                TransitionEffect::Delay {
                    delay_secs: f32::NAN,
                    feedback: f32::INFINITY,
                    wet_mix: f32::NAN,
                    ping_pong: true,
                    damping_hz: -1.0,
                },
                TransitionEffect::Reverb {
                    room_size: f32::NAN,
                    damping: f32::INFINITY,
                    wet_mix: f32::NAN,
                    tail_secs: 99.0,
                },
                TransitionEffect::Saturation {
                    drive_db: f32::NAN,
                    mix: 99.0,
                    oversample: true,
                },
                TransitionEffect::Riser {
                    duration_secs: f32::NAN,
                    start_hz: -1.0,
                    end_hz: 1_000_000.0,
                    gain_db: f32::NAN,
                    seed: 0,
                },
            ],
        );
        let automation = TransitionAutomation::new(&decision);
        assert!(automation.filter_sweep().is_some());
        assert!(automation.high_pass_in().is_some());
        let sweep_q = automation.filter_sweep().expect("sweep").resonance_q;
        assert!((FILTER_MIN_Q..=FILTER_MAX_Q).contains(&sweep_q));
        let delay = automation.delay().expect("delay schedule");
        assert!((DELAY_MIN_SECS..=DELAY_MAX_SECS).contains(&delay.delay_secs));
        assert!((0.0..=1.0).contains(&delay.wet_mix));
        let reverb = automation.reverb().expect("reverb schedule");
        assert!((0.0..=1.0).contains(&reverb.room_size));
        assert!((REVERB_MIN_TAIL_SECS..=REVERB_MAX_TAIL_SECS).contains(&reverb.tail_secs));
        let saturation = automation.saturation().expect("saturation schedule");
        assert!((0.0..=SATURATION_MAX_DRIVE_DB).contains(&saturation.drive_db));
        assert!((0.0..=1.0).contains(&saturation.mix));
        let riser = automation.riser().expect("riser schedule");
        assert!(riser.duration_secs >= RISER_MIN_DURATION_SECS);
        assert!((RISER_MIN_GAIN_DB..=RISER_MAX_GAIN_DB).contains(&riser.gain_db));

        let sample_rate = 8_000_u32;
        for deck in [Deck::Outgoing, Deck::Incoming] {
            let mut processor = DeckProcessor::new(&automation, deck, sample_rate, 2);
            assert!(processor.state_memory_bytes() > 0);
            let mut frame = [0.2_f32, -0.2_f32];
            let mut processed = 0_u32;
            while processor.process_frame(&mut frame) {
                processed += 1;
                assert!(frame.iter().all(|sample| sample.is_finite()));
                assert!(frame.iter().all(|sample| sample.abs() < 4.0));
                if processed > sample_rate * 4 {
                    break;
                }
            }
            assert!(processed > 0);
        }

        // Curves built from the same automation are consumed identically by the renderer path.
        let curves =
            std::sync::Arc::new(ControlCurves::from_automation(&automation, sample_rate, 2));
        let mut curved =
            DeckProcessor::new_with_curves(&automation, curves, Deck::Outgoing, sample_rate, 2);
        let mut frame = [0.2_f32, -0.2_f32];
        assert!(curved.process_frame(&mut frame));
        assert!(frame.iter().all(|sample| sample.is_finite()));
        assert!(curved.state_memory_bytes() > 0);
    }
}
