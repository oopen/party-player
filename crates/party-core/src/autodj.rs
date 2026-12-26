//! Deterministic Auto-DJ transition director.
//!
//! The director is pure and hardware-free: it consumes cached track analyses and settings and
//! returns an explainable [`TransitionDecision`] describing timing, overlap, fades and DSP
//! effects. The playback layer executes the decision; it never invents timing rules itself.
//!
//! Candidate strategies (validated scope, no time-stretch):
//! - [`TransitionStyle::FadeOutIn`] — always-available sequential fallback;
//! - [`TransitionStyle::BeatAlignedFade`] — sequential fades ending on a downbeat;
//! - [`TransitionStyle::CrossfadeBarAligned`] — equal-power overlap on a bar boundary;
//! - [`TransitionStyle::BassSwapCrossfade`] — bar crossfade + low-shelf swap;
//! - [`TransitionStyle::FilterSweepCrossfade`] — bar crossfade + outgoing low-pass sweep;
//! - [`TransitionStyle::DownbeatCut`] — short fade ending on an energetic downbeat.

use crate::autodj::AutoDjProfile::{Off, Smart};
use serde::{Deserialize, Serialize};

/// Default fade-in duration for incoming tracks (seconds).
pub const DEFAULT_FADE_IN_SECS: f64 = 1.5;
/// Default fade-out duration at the end of a track (seconds).
pub const DEFAULT_FADE_OUT_SECS: f64 = 2.0;
/// Default crossfade length in bars (one bar = four beats).
pub const DEFAULT_CROSSFADE_BARS: u8 = 1;
/// Default relative BPM tolerance for overlapping transitions (percent).
pub const DEFAULT_BPM_TOLERANCE_PCT: f64 = 4.0;
/// Default minimum `BeatGrid` confidence for any beat-aligned or overlapping candidate.
pub const DEFAULT_MIN_GRID_CONFIDENCE: f64 = 0.70;
/// Default minimum confidence for an intro cut cue.
pub const DEFAULT_MIN_INTRO_CUE_CONFIDENCE: f64 = 0.80;
/// Default maximum amount of outgoing tail that Auto-DJ may cut early (seconds).
pub const DEFAULT_MAX_EARLY_CUT_SECS: f64 = 60.0;

/// Lower bound of a computed crossfade duration (seconds).
pub const MIN_CROSSFADE_SECS: f64 = 2.0;
/// Upper bound of a computed crossfade duration (seconds).
pub const MAX_CROSSFADE_SECS: f64 = 6.0;
/// Maximum intro cut in seconds.
pub const MAX_INTRO_CUT_SECS: f64 = 60.0;
/// Maximum intro cut as a fraction of the incoming track duration.
pub const MAX_INTRO_CUT_FRACTION: f64 = 0.40;
/// Maximum outro cut as a fraction of the outgoing track duration.
pub const MAX_OUTRO_CUT_FRACTION: f64 = 0.40;
/// Minimum low-band energy (0..=1) on both tracks for a bass swap.
pub const LOW_BAND_THRESHOLD: f64 = 0.35;
/// Minimum outgoing outro energy (0..=1) for filter sweep and downbeat cut.
pub const ENERGETIC_OUTRO_THRESHOLD: f64 = 0.65;
/// Minimum incoming intro energy (0..=1) for a downbeat cut.
pub const ENERGETIC_INTRO_THRESHOLD: f64 = 0.50;
/// Outgoing fade-out duration for a downbeat cut (seconds).
pub const DOWNBEAT_CUT_FADE_OUT_SECS: f64 = 0.60;
/// Incoming fade-in duration for a downbeat cut (seconds).
pub const DOWNBEAT_CUT_FADE_IN_SECS: f64 = 0.30;

/// Bass swap low-shelf cutoff (Hz).
pub const BASS_SWAP_LOW_SHELF_HZ: f32 = 200.0;
/// Bass swap low-shelf gain (dB).
pub const BASS_SWAP_CUT_DB: f32 = -12.0;
/// Bass swap midpoint (fraction of the crossfade).
pub const BASS_SWAP_AT_FRACTION: f32 = 0.5;
/// Filter sweep starting cutoff (Hz).
pub const FILTER_SWEEP_START_HZ: u32 = 20_000;
/// Filter sweep ending cutoff (Hz).
pub const FILTER_SWEEP_END_HZ: u32 = 1_000;

const EPSILON: f64 = 1e-9;

/// Auto-DJ aggressiveness profile selected by the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoDjProfile {
    /// Always use sequential fades; no beat-aligned or overlapping transition.
    Off,
    /// Fades and plain bar-aligned crossfades only (no EQ effects, no downbeat cut).
    Smooth,
    /// Default: all candidates gated by analysis confidence and musical compatibility.
    #[default]
    Smart,
}

/// Auto-DJ configuration. Invalid numeric values are replaced by documented defaults at plan
/// time so the director never fails or panics on settings input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoDjSettings {
    /// Aggressiveness profile (default [`AutoDjProfile::Smart`]).
    pub profile: AutoDjProfile,
    /// Whether a trusted intro cue may skip the incoming intro (default `false`).
    pub intro_cut_enabled: bool,
    /// Requested crossfade length in bars (default 1, clamped to 1..=4).
    pub crossfade_bars: u8,
    /// Relative BPM tolerance in percent (default 4.0).
    pub bpm_tolerance_pct: f64,
    /// Incoming fade-in duration in seconds (default 1.5).
    pub fade_in_secs: f64,
    /// Outgoing fade-out duration in seconds (default 2.0).
    pub fade_out_secs: f64,
    /// Minimum grid confidence for beat-aligned candidates (default 0.70).
    pub min_grid_confidence: f64,
    /// Minimum intro cue confidence (default 0.80).
    pub min_intro_cue_confidence: f64,
    /// Maximum outgoing tail cut early by Auto-DJ in seconds (default 8.0).
    pub max_early_cut_secs: f64,
}

impl Default for AutoDjSettings {
    fn default() -> Self {
        Self {
            profile: AutoDjProfile::default(),
            intro_cut_enabled: true,
            crossfade_bars: DEFAULT_CROSSFADE_BARS,
            bpm_tolerance_pct: DEFAULT_BPM_TOLERANCE_PCT,
            fade_in_secs: DEFAULT_FADE_IN_SECS,
            fade_out_secs: DEFAULT_FADE_OUT_SECS,
            min_grid_confidence: DEFAULT_MIN_GRID_CONFIDENCE,
            min_intro_cue_confidence: DEFAULT_MIN_INTRO_CUE_CONFIDENCE,
            max_early_cut_secs: DEFAULT_MAX_EARLY_CUT_SECS,
        }
    }
}

/// Cached rhythmic grid produced by the media analysis pipeline (`beat-this`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BeatGrid {
    /// Estimated tempo in beats per minute.
    pub bpm: f64,
    /// Beat timestamps in seconds.
    pub beats: Vec<f64>,
    /// Downbeat (bar boundary) timestamps in seconds.
    pub downbeats: Vec<f64>,
    /// Analyzer confidence in `0.0..=1.0`.
    pub confidence: f64,
}

/// A candidate point inside a track with an explicit confidence.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuePoint {
    /// Position inside the track in seconds.
    pub time_secs: f64,
    /// Confidence in `0.0..=1.0`.
    pub confidence: f64,
}

/// Analysis features required by the Auto-DJ Director. Energy values are normalized to
/// `0.0..=1.0`; out-of-range or non-finite values are treated as zero.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackAnalysis {
    /// Track duration in seconds.
    pub duration_secs: f64,
    /// Optional rhythmic grid; missing or low-confidence grids disable beat-aligned candidates.
    pub grid: Option<BeatGrid>,
    /// Optional estimated end of the intro (must be downbeat-quantized when used).
    pub intro_cue: Option<CuePoint>,
    /// Energy of the beginning of the track (0..=1).
    pub intro_energy: f32,
    /// Energy of the end of the track (0..=1).
    pub outro_energy: f32,
    /// Relative low-frequency (bass) energy of the track (0..=1).
    pub low_band_energy: f32,
}

/// Strategy selected for one transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionStyle {
    /// Sequential timed fade-out then fade-in (always feasible).
    FadeOutIn,
    /// Sequential fades aligned to an outgoing downbeat.
    BeatAlignedFade,
    /// Equal-power overlap starting on an outgoing downbeat.
    CrossfadeBarAligned,
    /// Bar-aligned crossfade with a low-shelf bass swap.
    BassSwapCrossfade,
    /// Bar-aligned crossfade with an outgoing low-pass sweep.
    FilterSweepCrossfade,
    /// Short fade-out ending on an outgoing downbeat, energetic cut.
    DownbeatCut,
}

/// DSP effect attached to a transition decision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TransitionEffect {
    /// Cut lows on the incoming deck during the first half, then swap at the midpoint.
    BassSwap {
        /// Low-shelf cutoff frequency in Hz.
        low_shelf_hz: f32,
        /// Low-shelf gain in dB (negative = cut).
        cut_db: f32,
        /// Fraction of the overlap at which the bass roles swap.
        swap_at_fraction: f32,
    },
    /// Sweep the outgoing deck's low-pass cutoff from start to end during the overlap.
    FilterSweep {
        /// Starting low-pass cutoff in Hz.
        low_pass_start_hz: u32,
        /// Ending low-pass cutoff in Hz.
        low_pass_end_hz: u32,
    },
}

/// Complete, explainable Auto-DJ decision for one pair of tracks.
///
/// Timing is expressed on the outgoing track's timeline: `incoming_play_at_secs` is when the
/// incoming deck starts playing; `overlap_secs` is greater than zero only for crossfade styles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransitionDecision {
    /// Selected strategy.
    pub style: TransitionStyle,
    /// When the outgoing deck's fade-out begins (seconds from outgoing track start).
    pub outgoing_start_secs: f64,
    /// When the outgoing deck reaches silence (seconds from outgoing track start).
    pub outgoing_end_secs: f64,
    /// When the incoming deck starts (seconds on the outgoing timeline).
    pub incoming_play_at_secs: f64,
    /// Cue position inside the incoming track where playback starts.
    pub incoming_start_secs: f64,
    /// Overlap between outgoing and incoming decks in seconds (0 for sequential styles).
    pub overlap_secs: f64,
    /// Incoming fade-in duration in seconds.
    pub fade_in_secs: f64,
    /// Outgoing fade-out duration in seconds.
    pub fade_out_secs: f64,
    /// Crossfade length in bars for crossfade styles.
    pub crossfade_bars: Option<u8>,
    /// DSP effects to apply on the decks.
    pub effects: Vec<TransitionEffect>,
    /// Integer heuristic score used to rank candidates.
    pub score: i32,
    /// Human-readable explanation of the decision.
    pub reasons: Vec<String>,
}

/// Pure Auto-DJ transition planner.
#[derive(Clone, Copy, Debug, Default)]
pub struct AutoDjDirector;

#[derive(Clone, Debug)]
struct Resolved {
    profile: AutoDjProfile,
    intro_cut_enabled: bool,
    bars: u8,
    tolerance_pct: f64,
    fade_in: f64,
    fade_out: f64,
    min_grid_confidence: f64,
    min_intro_confidence: f64,
    max_early_cut: f64,
}

impl Resolved {
    fn from_settings(settings: &AutoDjSettings) -> Self {
        let finite_or = |value: f64, fallback: f64| {
            if value.is_finite() && value >= 0.0 {
                value
            } else {
                fallback
            }
        };
        let finite_positive_or = |value: f64, fallback: f64| {
            if value.is_finite() && value > 0.0 {
                value
            } else {
                fallback
            }
        };
        Self {
            profile: settings.profile,
            intro_cut_enabled: settings.intro_cut_enabled,
            bars: settings.crossfade_bars.clamp(1, 4),
            tolerance_pct: finite_positive_or(
                settings.bpm_tolerance_pct,
                DEFAULT_BPM_TOLERANCE_PCT,
            ),
            fade_in: finite_or(settings.fade_in_secs, DEFAULT_FADE_IN_SECS),
            fade_out: finite_or(settings.fade_out_secs, DEFAULT_FADE_OUT_SECS),
            min_grid_confidence: finite_or(
                settings.min_grid_confidence,
                DEFAULT_MIN_GRID_CONFIDENCE,
            ),
            min_intro_confidence: finite_or(
                settings.min_intro_cue_confidence,
                DEFAULT_MIN_INTRO_CUE_CONFIDENCE,
            ),
            max_early_cut: finite_positive_or(
                settings.max_early_cut_secs,
                DEFAULT_MAX_EARLY_CUT_SECS,
            ),
        }
    }
}

struct Candidate {
    decision: TransitionDecision,
    priority: u8,
}

impl AutoDjDirector {
    /// Plans the transition between `outgoing` and `incoming`.
    ///
    /// This function is deterministic, never fails and always returns a valid decision. When no
    /// beat-aligned candidate is feasible it returns [`TransitionStyle::FadeOutIn`].
    #[must_use]
    pub fn plan(
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        settings: &AutoDjSettings,
    ) -> TransitionDecision {
        let resolved = Resolved::from_settings(settings);
        let duration_out = valid_duration(outgoing.duration_secs);
        let (incoming_start, cue_reason) = effective_incoming_start(incoming, &resolved);

        let fallback = fade_out_in(&resolved, duration_out, incoming_start, &cue_reason);
        if resolved.profile == Off {
            return fallback;
        }

        let mut candidates: Vec<Candidate> = Vec::new();
        candidates.push(Candidate {
            decision: fallback.clone(),
            priority: 0,
        });

        if let Some(candidate) = beat_aligned_fade(
            outgoing,
            &resolved,
            duration_out,
            incoming_start,
            &cue_reason,
        ) {
            candidates.push(candidate);
        }

        if let Some(crossfade) = CrossfadeContext::evaluate(
            outgoing,
            incoming,
            &resolved,
            duration_out,
            incoming_start,
            &cue_reason,
        ) {
            candidates.push(crossfade.plain());
            if resolved.profile == Smart {
                if let Some(candidate) = crossfade.bass_swap(outgoing, incoming) {
                    candidates.push(candidate);
                }
                if let Some(candidate) = crossfade.filter_sweep(outgoing) {
                    candidates.push(candidate);
                }
            }
        }

        if resolved.profile == Smart
            && let Some(candidate) = downbeat_cut(
                outgoing,
                incoming,
                &resolved,
                duration_out,
                incoming_start,
                &cue_reason,
            )
        {
            candidates.push(candidate);
        }

        candidates
            .into_iter()
            .max_by_key(|candidate| (candidate.decision.score, candidate.priority))
            .map_or(fallback, |candidate| candidate.decision)
    }
}

fn valid_duration(duration: f64) -> f64 {
    if duration.is_finite() && duration > 0.0 {
        duration
    } else {
        0.0
    }
}

fn clamp01(value: f32) -> f64 {
    if value.is_finite() {
        f64::from(value).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn valid_downbeats(grid: &BeatGrid, max_time: f64) -> Vec<(usize, f64)> {
    let mut downbeats: Vec<(usize, f64)> = grid
        .downbeats
        .iter()
        .enumerate()
        .filter_map(|(index, time)| {
            if time.is_finite() && *time >= 0.0 && *time <= max_time + EPSILON {
                Some((index, *time))
            } else {
                None
            }
        })
        .collect();
    downbeats.sort_by(|left, right| {
        left.1
            .partial_cmp(&right.1)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    downbeats
}

fn usable_grid(track: &TrackAnalysis, min_confidence: f64) -> Option<&BeatGrid> {
    let grid = track.grid.as_ref()?;
    let duration = valid_duration(track.duration_secs);
    if !grid.bpm.is_finite() || grid.bpm <= 0.0 {
        return None;
    }
    if !grid.confidence.is_finite() || grid.confidence < min_confidence {
        return None;
    }
    if valid_downbeats(grid, duration).is_empty() {
        return None;
    }
    Some(grid)
}

fn is_phrase_boundary(sorted_index: usize) -> bool {
    sorted_index.is_multiple_of(4)
}

fn allowed_outro_cut(resolved: &Resolved, duration_out: f64) -> f64 {
    resolved
        .max_early_cut
        .min(valid_duration(duration_out) * MAX_OUTRO_CUT_FRACTION)
}

fn effective_incoming_start(incoming: &TrackAnalysis, resolved: &Resolved) -> (f64, String) {
    if !resolved.intro_cut_enabled {
        return (
            0.0,
            "intro cut disabled; incoming starts at 0.00s".to_owned(),
        );
    }
    let duration = valid_duration(incoming.duration_secs);
    let max_cut = MAX_INTRO_CUT_SECS.min(duration * MAX_INTRO_CUT_FRACTION);
    if let Some(cue) = incoming.intro_cue
        && cue.time_secs.is_finite()
        && cue.time_secs > 0.0
        && cue.time_secs <= max_cut + EPSILON
        && cue.confidence.is_finite()
        && cue.confidence >= resolved.min_intro_confidence
    {
        let quantized = usable_grid(incoming, 0.0).is_some_and(|grid| {
            valid_downbeats(grid, duration)
                .iter()
                .any(|(_, downbeat)| (downbeat - cue.time_secs).abs() <= 0.05)
        });
        if quantized {
            return (
                cue.time_secs,
                format!(
                    "intro cut at {:.2}s (confidence {:.2}, limit {:.2}s)",
                    cue.time_secs, cue.confidence, max_cut
                ),
            );
        }
        return (
            0.0,
            "intro cue ignored: not quantized to a downbeat".to_owned(),
        );
    }
    (
        0.0,
        "intro cue ignored: missing, too long or low confidence; start at 0.00s".to_owned(),
    )
}

fn fade_out_in(
    resolved: &Resolved,
    duration_out: f64,
    incoming_start: f64,
    cue_reason: &str,
) -> TransitionDecision {
    let fade_out = resolved.fade_out.min(duration_out);
    let outgoing_start = (duration_out - fade_out).max(0.0);
    let actual_fade_out = duration_out - outgoing_start;
    let intro_note = if resolved.intro_cut_enabled {
        format!("; {cue_reason}")
    } else {
        String::new()
    };
    TransitionDecision {
        style: TransitionStyle::FadeOutIn,
        outgoing_start_secs: outgoing_start,
        outgoing_end_secs: duration_out,
        incoming_play_at_secs: duration_out,
        incoming_start_secs: incoming_start,
        overlap_secs: 0.0,
        fade_in_secs: resolved.fade_in,
        fade_out_secs: actual_fade_out,
        crossfade_bars: None,
        effects: Vec::new(),
        score: 0,
        reasons: vec![format!(
            "fallback timed fades: fade-out {:.2}s then fade-in {:.2}s{intro_note}",
            actual_fade_out, resolved.fade_in
        )],
    }
}

fn beat_aligned_fade(
    outgoing: &TrackAnalysis,
    resolved: &Resolved,
    duration_out: f64,
    incoming_start: f64,
    cue_reason: &str,
) -> Option<Candidate> {
    let grid = usable_grid(outgoing, resolved.min_grid_confidence)?;
    let downbeats = valid_downbeats(grid, duration_out);
    let (index, downbeat) = *downbeats.last()?;
    if downbeat <= EPSILON {
        return None;
    }
    let early_cut = duration_out - downbeat;
    if early_cut > allowed_outro_cut(resolved, duration_out) + EPSILON {
        return None;
    }

    let outgoing_start = (downbeat - resolved.fade_out).max(0.0);
    let fade_out = downbeat - outgoing_start;
    if fade_out <= EPSILON {
        return None;
    }

    let mut score = 40;
    let mut reasons = vec![format!(
        "beat-aligned fade: outgoing fades out over {:.2}s ending on downbeat {:.2}s (tail cut {:.2}s)",
        fade_out, downbeat, early_cut
    )];
    score += (grid.confidence.clamp(0.0, 1.0) * 10.0).round() as i32;
    if is_phrase_boundary(index) {
        score += 8;
        reasons.push("outgoing downbeat is a phrase boundary".to_owned());
    }
    reasons.push(cue_reason.to_owned());

    Some(Candidate {
        decision: TransitionDecision {
            style: TransitionStyle::BeatAlignedFade,
            outgoing_start_secs: outgoing_start,
            outgoing_end_secs: downbeat,
            incoming_play_at_secs: downbeat,
            incoming_start_secs: incoming_start,
            overlap_secs: 0.0,
            fade_in_secs: resolved.fade_in,
            fade_out_secs: fade_out,
            crossfade_bars: None,
            effects: Vec::new(),
            score,
            reasons,
        },
        priority: 1,
    })
}

struct CrossfadeContext {
    handoff: f64,
    phrase_boundary: bool,
    crossfade_secs: f64,
    bars: u8,
    average_confidence: f64,
    incoming_start: f64,
    cue_reason: String,
    bpm_reason: String,
    base_score: i32,
}

impl CrossfadeContext {
    fn evaluate(
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        resolved: &Resolved,
        duration_out: f64,
        incoming_start: f64,
        cue_reason: &str,
    ) -> Option<Self> {
        let out_grid = usable_grid(outgoing, resolved.min_grid_confidence)?;
        let in_grid = usable_grid(incoming, resolved.min_grid_confidence)?;
        if !in_grid.bpm.is_finite() || in_grid.bpm <= 0.0 {
            return None;
        }

        let bpm_diff_pct = ((out_grid.bpm - in_grid.bpm).abs() / out_grid.bpm) * 100.0;
        if !bpm_diff_pct.is_finite() || bpm_diff_pct > resolved.tolerance_pct + EPSILON {
            return None;
        }

        let raw_crossfade_secs = f64::from(resolved.bars) * 4.0 * 60.0 / out_grid.bpm;
        if !raw_crossfade_secs.is_finite() || raw_crossfade_secs <= 0.0 {
            return None;
        }
        let crossfade_secs = raw_crossfade_secs.clamp(MIN_CROSSFADE_SECS, MAX_CROSSFADE_SECS);
        let limit = duration_out - crossfade_secs;
        if limit < 0.0 {
            return None;
        }

        let downbeats = valid_downbeats(out_grid, limit);
        let (index, handoff) = *downbeats.last()?;
        let early_cut = duration_out - (handoff + crossfade_secs);
        if early_cut < -EPSILON || early_cut > allowed_outro_cut(resolved, duration_out) + EPSILON {
            return None;
        }

        let phrase_boundary = is_phrase_boundary(index);
        let average_confidence =
            (out_grid.confidence.clamp(0.0, 1.0) + in_grid.confidence.clamp(0.0, 1.0)) / 2.0;

        let bpm_bonus = (((resolved.tolerance_pct - bpm_diff_pct) / resolved.tolerance_pct) * 15.0)
            .round() as i32;
        let confidence_bonus = (average_confidence * 10.0).round() as i32;
        let phrase_bonus = if phrase_boundary { 8 } else { 0 };
        let base_score = 60 + bpm_bonus + confidence_bonus + phrase_bonus;

        let bpm_reason = format!(
            "BPM {:.1} -> {:.1} ({:.2}% diff <= {:.2}% tolerance); crossfade {:.2}s over {} bar(s)",
            out_grid.bpm,
            in_grid.bpm,
            bpm_diff_pct,
            resolved.tolerance_pct,
            crossfade_secs,
            resolved.bars
        );

        Some(Self {
            handoff,
            phrase_boundary,
            crossfade_secs,
            bars: resolved.bars,
            average_confidence,
            incoming_start,
            cue_reason: cue_reason.to_owned(),
            bpm_reason,
            base_score,
        })
    }

    fn base_reasons(&self) -> Vec<String> {
        let mut reasons = vec![
            self.bpm_reason.clone(),
            format!(
                "handoff downbeat at {:.2}s; overlap {:.2}s; average grid confidence {:.2}",
                self.handoff, self.crossfade_secs, self.average_confidence
            ),
        ];
        if self.phrase_boundary {
            reasons.push("outgoing handoff is a phrase boundary".to_owned());
        }
        reasons.push(self.cue_reason.clone());
        reasons
    }

    fn decision(
        &self,
        style: TransitionStyle,
        effects: Vec<TransitionEffect>,
        extra_score: i32,
        extra_reasons: &[String],
    ) -> TransitionDecision {
        let mut reasons = self.base_reasons();
        reasons.extend(extra_reasons.iter().cloned());
        TransitionDecision {
            style,
            outgoing_start_secs: self.handoff,
            outgoing_end_secs: self.handoff + self.crossfade_secs,
            incoming_play_at_secs: self.handoff,
            incoming_start_secs: self.incoming_start,
            overlap_secs: self.crossfade_secs,
            fade_in_secs: self.crossfade_secs,
            fade_out_secs: self.crossfade_secs,
            crossfade_bars: Some(self.bars),
            effects,
            score: self.base_score + extra_score,
            reasons,
        }
    }

    fn plain(&self) -> Candidate {
        Candidate {
            decision: self.decision(
                TransitionStyle::CrossfadeBarAligned,
                Vec::new(),
                0,
                &["equal-power crossfade".to_owned()],
            ),
            priority: 2,
        }
    }

    fn bass_swap(&self, outgoing: &TrackAnalysis, incoming: &TrackAnalysis) -> Option<Candidate> {
        let outgoing_bass = clamp01(outgoing.low_band_energy);
        let incoming_bass = clamp01(incoming.low_band_energy);
        if outgoing_bass < LOW_BAND_THRESHOLD || incoming_bass < LOW_BAND_THRESHOLD {
            return None;
        }
        Some(Candidate {
            decision: self.decision(
                TransitionStyle::BassSwapCrossfade,
                vec![TransitionEffect::BassSwap {
                    low_shelf_hz: BASS_SWAP_LOW_SHELF_HZ,
                    cut_db: BASS_SWAP_CUT_DB,
                    swap_at_fraction: BASS_SWAP_AT_FRACTION,
                }],
                12,
                &[
                    format!(
                        "bass detected on both tracks ({outgoing_bass:.2}, {incoming_bass:.2}); low-shelf {BASS_SWAP_LOW_SHELF_HZ:.0} Hz {BASS_SWAP_CUT_DB:.0} dB swap at midpoint"
                    ),
                ],
            ),
            priority: 5,
        })
    }

    fn filter_sweep(&self, outgoing: &TrackAnalysis) -> Option<Candidate> {
        let outro_energy = clamp01(outgoing.outro_energy);
        if outro_energy < ENERGETIC_OUTRO_THRESHOLD {
            return None;
        }
        let energy_bonus = (outro_energy * 10.0).round() as i32;
        Some(Candidate {
            decision: self.decision(
                TransitionStyle::FilterSweepCrossfade,
                vec![TransitionEffect::FilterSweep {
                    low_pass_start_hz: FILTER_SWEEP_START_HZ,
                    low_pass_end_hz: FILTER_SWEEP_END_HZ,
                }],
                energy_bonus,
                &[
                    format!("energetic outro ({outro_energy:.2}) allows low-pass sweep"),
                    "outgoing low-pass sweep 20000 -> 1000 Hz".to_owned(),
                ],
            ),
            priority: 3,
        })
    }
}

fn downbeat_cut(
    outgoing: &TrackAnalysis,
    incoming: &TrackAnalysis,
    resolved: &Resolved,
    duration_out: f64,
    incoming_start: f64,
    cue_reason: &str,
) -> Option<Candidate> {
    let out_grid = usable_grid(outgoing, resolved.min_grid_confidence)?;
    let outro_energy = clamp01(outgoing.outro_energy);
    let intro_energy = clamp01(incoming.intro_energy);
    if outro_energy < ENERGETIC_OUTRO_THRESHOLD || intro_energy < ENERGETIC_INTRO_THRESHOLD {
        return None;
    }

    let downbeats = valid_downbeats(out_grid, duration_out);
    let (index, downbeat) = *downbeats.last()?;
    let early_cut = duration_out - downbeat;
    if downbeat <= EPSILON || early_cut > allowed_outro_cut(resolved, duration_out) + EPSILON {
        return None;
    }

    let outgoing_start = (downbeat - DOWNBEAT_CUT_FADE_OUT_SECS).max(0.0);
    let fade_out = downbeat - outgoing_start;
    if fade_out <= EPSILON {
        return None;
    }

    let mut score = 52;
    score += (out_grid.confidence.clamp(0.0, 1.0) * 10.0).round() as i32;
    let mut reasons = vec![format!(
        "downbeat cut: {:.2}s fade-out ending on downbeat {:.2}s (tail cut {:.2}s)",
        fade_out, downbeat, early_cut
    )];
    if is_phrase_boundary(index) {
        score += 8;
        reasons.push("outgoing downbeat is a phrase boundary".to_owned());
    }
    score += (outro_energy * 5.0).round() as i32 + (intro_energy * 5.0).round() as i32;
    reasons.push(format!(
        "energetic outro {:.2} and intro {:.2}",
        outro_energy, intro_energy
    ));
    reasons.push(cue_reason.to_owned());

    Some(Candidate {
        decision: TransitionDecision {
            style: TransitionStyle::DownbeatCut,
            outgoing_start_secs: outgoing_start,
            outgoing_end_secs: downbeat,
            incoming_play_at_secs: downbeat,
            incoming_start_secs: incoming_start,
            overlap_secs: 0.0,
            fade_in_secs: DOWNBEAT_CUT_FADE_IN_SECS,
            fade_out_secs: fade_out,
            crossfade_bars: None,
            effects: Vec::new(),
            score,
            reasons,
        },
        priority: 4,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autodj::AutoDjProfile::{Off, Smart, Smooth};

    fn make_grid(bpm: f64, duration: f64, confidence: f64) -> BeatGrid {
        let bar_len = 4.0 * 60.0 / bpm;
        let mut downbeats = Vec::new();
        let mut time = 0.0;
        while time <= duration + EPSILON {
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
        grid_confidence: f64,
        intro_energy: f32,
        outro_energy: f32,
        low_band_energy: f32,
    ) -> TrackAnalysis {
        TrackAnalysis {
            duration_secs: duration,
            grid: Some(make_grid(bpm, duration, grid_confidence)),
            intro_cue: None,
            intro_energy,
            outro_energy,
            low_band_energy,
        }
    }

    fn outgoing() -> TrackAnalysis {
        track(59.0, 120.0, 0.9, 0.8, 0.8, 0.7)
    }

    fn incoming() -> TrackAnalysis {
        track(180.0, 123.0, 0.9, 0.8, 0.5, 0.7)
    }

    #[test]
    fn smart_selects_bass_swap_with_one_bar_handoff() {
        let decision = AutoDjDirector::plan(&outgoing(), &incoming(), &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::BassSwapCrossfade);
        assert_eq!(decision.crossfade_bars, Some(1));
        assert!((decision.outgoing_start_secs - 56.0).abs() < 1e-9);
        assert!((decision.outgoing_end_secs - 58.0).abs() < 1e-9);
        assert!((decision.incoming_play_at_secs - 56.0).abs() < 1e-9);
        assert!((decision.overlap_secs - 2.0).abs() < 1e-9);
        assert!((decision.fade_in_secs - 2.0).abs() < 1e-9);
        assert!((decision.fade_out_secs - 2.0).abs() < 1e-9);
        assert!((decision.incoming_start_secs - 0.0).abs() < 1e-9);
        assert_eq!(decision.effects.len(), 1);
        assert!(matches!(
            decision.effects[0],
            TransitionEffect::BassSwap {
                low_shelf_hz: 200.0,
                cut_db: -12.0,
                swap_at_fraction: 0.5
            }
        ));
        assert!(decision.score > 0);
        assert!(decision.reasons.iter().any(|reason| reason.contains("BPM")));
        assert!(
            decision
                .reasons
                .iter()
                .any(|reason| reason.contains("phrase boundary"))
        );
    }

    #[test]
    fn smooth_allows_plain_crossfade_only() {
        let settings = AutoDjSettings {
            profile: Smooth,
            ..AutoDjSettings::default()
        };
        let decision = AutoDjDirector::plan(&outgoing(), &incoming(), &settings);
        assert_eq!(decision.style, TransitionStyle::CrossfadeBarAligned);
        assert!((decision.outgoing_start_secs - 56.0).abs() < 1e-9);
        assert!((decision.outgoing_end_secs - 58.0).abs() < 1e-9);
        assert!((decision.overlap_secs - 2.0).abs() < 1e-9);
        assert!(decision.effects.is_empty());
        assert!(decision.crossfade_bars.is_some());
    }

    #[test]
    fn off_always_returns_fade_out_in() {
        let settings = AutoDjSettings {
            profile: Off,
            ..AutoDjSettings::default()
        };
        let decision = AutoDjDirector::plan(&outgoing(), &incoming(), &settings);
        assert_eq!(decision.style, TransitionStyle::FadeOutIn);
        assert!((decision.outgoing_start_secs - 57.0).abs() < 1e-9);
        assert!((decision.outgoing_end_secs - 59.0).abs() < 1e-9);
        assert!((decision.incoming_play_at_secs - 59.0).abs() < 1e-9);
        assert!((decision.fade_out_secs - 2.0).abs() < 1e-9);
        assert!((decision.fade_in_secs - 1.5).abs() < 1e-9);
        assert!((decision.overlap_secs - 0.0).abs() < 1e-9);
        assert_eq!(decision.score, 0);
        assert!(decision.effects.is_empty());
        assert!(decision.crossfade_bars.is_none());
    }

    #[test]
    fn missing_or_low_confidence_grids_fall_back_to_fade_out_in() {
        let mut out = outgoing();
        out.grid = None;
        let mut inc = incoming();
        inc.grid = None;
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::FadeOutIn);
        assert_eq!(decision.overlap_secs, 0.0);

        let mut out = outgoing();
        out.grid.as_mut().expect("grid").confidence = 0.2;
        let mut inc = incoming();
        inc.grid.as_mut().expect("grid").confidence = 0.2;
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::FadeOutIn);
    }

    #[test]
    fn incompatible_bpm_disables_overlapping_styles() {
        let mut inc = incoming();
        inc.grid = Some(make_grid(132.0, 180.0, 0.9));
        // High energies make the downbeat cut attractive; it must not overlap.
        let decision = AutoDjDirector::plan(&outgoing(), &inc, &AutoDjSettings::default());
        assert!(!matches!(
            decision.style,
            TransitionStyle::CrossfadeBarAligned
                | TransitionStyle::BassSwapCrossfade
                | TransitionStyle::FilterSweepCrossfade
        ));
        assert_eq!(decision.overlap_secs, 0.0);
        assert!(matches!(
            decision.style,
            TransitionStyle::DownbeatCut | TransitionStyle::BeatAlignedFade
        ));
        assert!(decision.crossfade_bars.is_none());
    }

    #[test]
    fn smooth_with_incompatible_bpm_uses_beat_aligned_or_fade() {
        let mut inc = incoming();
        inc.grid = Some(make_grid(132.0, 180.0, 0.9));
        let settings = AutoDjSettings {
            profile: Smooth,
            ..AutoDjSettings::default()
        };
        let decision = AutoDjDirector::plan(&outgoing(), &inc, &settings);
        assert!(matches!(
            decision.style,
            TransitionStyle::BeatAlignedFade | TransitionStyle::FadeOutIn
        ));
        assert_eq!(decision.overlap_secs, 0.0);
        assert!(decision.effects.is_empty());
    }

    #[test]
    fn filter_sweep_selected_for_energetic_outro_without_bass() {
        let mut out = outgoing();
        out.low_band_energy = 0.1;
        out.outro_energy = 0.9;
        let mut inc = incoming();
        inc.low_band_energy = 0.1;
        inc.intro_energy = 0.2;

        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::FilterSweepCrossfade);
        assert!(matches!(
            decision.effects.as_slice(),
            [TransitionEffect::FilterSweep {
                low_pass_start_hz: 20_000,
                low_pass_end_hz: 1_000
            }]
        ));
        assert!((decision.overlap_secs - 2.0).abs() < 1e-9);
    }

    #[test]
    fn downbeat_cut_selected_when_overlap_is_infeasible_and_tracks_are_energetic() {
        let mut inc = incoming();
        inc.grid = Some(make_grid(90.0, 180.0, 0.9));
        let mut out = outgoing();
        out.low_band_energy = 0.1;
        out.outro_energy = 0.9;
        inc.low_band_energy = 0.1;
        inc.intro_energy = 0.8;

        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::DownbeatCut);
        assert_eq!(decision.overlap_secs, 0.0);
        assert_eq!(decision.crossfade_bars, None);
        // Latest downbeat is 58.0s; fade-out is 0.6s ending there.
        assert!((decision.outgoing_end_secs - 58.0).abs() < 1e-9);
        assert!((decision.outgoing_start_secs - 57.4).abs() < 1e-9);
        assert!((decision.incoming_play_at_secs - 58.0).abs() < 1e-9);
        assert!((decision.fade_out_secs - 0.6).abs() < 1e-9);
        assert!((decision.fade_in_secs - 0.3).abs() < 1e-9);
        assert!(decision.effects.is_empty());
    }

    #[test]
    fn intro_cut_is_enabled_by_default_and_requires_a_trusted_quantized_cue() {
        let mut inc = track(180.0, 120.0, 0.9, 0.8, 0.5, 0.7);
        inc.intro_cue = Some(CuePoint {
            time_secs: 8.0,
            confidence: 0.95,
        });
        // Incoming grid has downbeats every 2s, so 8.0s is quantized.
        let default = AutoDjSettings::default();
        assert!(default.intro_cut_enabled);
        let decision = AutoDjDirector::plan(&outgoing(), &inc, &default);
        assert_eq!(decision.incoming_start_secs, 8.0);
        assert!(
            decision
                .reasons
                .iter()
                .any(|reason| reason.contains("intro cut at 8.00s"))
        );

        let disabled = AutoDjSettings {
            intro_cut_enabled: false,
            ..AutoDjSettings::default()
        };
        let decision = AutoDjDirector::plan(&outgoing(), &inc, &disabled);
        assert_eq!(decision.incoming_start_secs, 0.0);

        let enabled = default;

        // Low confidence cue is ignored.
        inc.intro_cue = Some(CuePoint {
            time_secs: 8.0,
            confidence: 0.5,
        });
        let decision = AutoDjDirector::plan(&outgoing(), &inc, &enabled);
        assert_eq!(decision.incoming_start_secs, 0.0);

        // Non-quantized cue is ignored.
        inc.intro_cue = Some(CuePoint {
            time_secs: 8.3,
            confidence: 0.95,
        });
        let decision = AutoDjDirector::plan(&outgoing(), &inc, &enabled);
        assert_eq!(decision.incoming_start_secs, 0.0);

        // Cue beyond min(60s, 40% of duration) is ignored.
        let mut short = track(60.0, 120.0, 0.9, 0.8, 0.5, 0.7);
        short.intro_cue = Some(CuePoint {
            time_secs: 30.0,
            confidence: 0.95,
        });
        let decision = AutoDjDirector::plan(&outgoing(), &short, &enabled);
        assert_eq!(decision.incoming_start_secs, 0.0);
    }

    #[test]
    fn crossfade_length_is_clamped() {
        // 60 BPM, 4 bars => raw 16s, clamped to 6s.
        let out = track(60.0, 60.0, 0.9, 0.2, 0.2, 0.1);
        let inc = track(180.0, 60.0, 0.9, 0.2, 0.2, 0.1);
        let settings = AutoDjSettings {
            crossfade_bars: 4,
            ..AutoDjSettings::default()
        };
        let decision = AutoDjDirector::plan(&out, &inc, &settings);
        assert_eq!(decision.style, TransitionStyle::CrossfadeBarAligned);
        assert_eq!(decision.crossfade_bars, Some(4));
        assert!((decision.overlap_secs - 6.0).abs() < 1e-9);

        // 180 BPM, 1 bar => raw 1.33s, clamped to 2s.
        let out = track(60.0, 180.0, 0.9, 0.2, 0.2, 0.1);
        let inc = track(180.0, 180.0, 0.9, 0.2, 0.2, 0.1);
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::CrossfadeBarAligned);
        assert!((decision.overlap_secs - 2.0).abs() < 1e-9);
    }

    #[test]
    fn bpm_tolerance_is_configurable() {
        let mut inc = incoming();
        inc.grid = Some(make_grid(128.0, 180.0, 0.9)); // ~6.7% faster than 120 BPM
        let strict = AutoDjSettings::default();
        let decision = AutoDjDirector::plan(&outgoing(), &inc, &strict);
        assert_eq!(decision.overlap_secs, 0.0);

        let permissive = AutoDjSettings {
            profile: Smooth,
            bpm_tolerance_pct: 8.0,
            ..AutoDjSettings::default()
        };
        let decision = AutoDjDirector::plan(&outgoing(), &inc, &permissive);
        assert_eq!(decision.style, TransitionStyle::CrossfadeBarAligned);
        assert!(decision.overlap_secs > 0.0);
    }

    #[test]
    fn invalid_settings_are_sanitized_without_panic() {
        let settings = AutoDjSettings {
            profile: Smart,
            intro_cut_enabled: true,
            crossfade_bars: 0,
            bpm_tolerance_pct: f64::NAN,
            fade_in_secs: -3.0,
            fade_out_secs: f64::INFINITY,
            min_grid_confidence: f64::NAN,
            min_intro_cue_confidence: -1.0,
            max_early_cut_secs: f64::NAN,
        };
        let decision = AutoDjDirector::plan(&outgoing(), &incoming(), &settings);
        assert!(decision.score >= 0);
        for value in [
            decision.outgoing_start_secs,
            decision.outgoing_end_secs,
            decision.incoming_play_at_secs,
            decision.incoming_start_secs,
            decision.overlap_secs,
            decision.fade_in_secs,
            decision.fade_out_secs,
        ] {
            assert!(value.is_finite(), "timing values must stay finite");
        }
        assert_eq!(decision.crossfade_bars, Some(1));
    }

    #[test]
    fn invalid_track_duration_falls_back_safely() {
        let out = TrackAnalysis {
            duration_secs: -5.0,
            grid: None,
            intro_cue: None,
            intro_energy: 0.0,
            outro_energy: 0.0,
            low_band_energy: 0.0,
        };
        let inc = out.clone();
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::FadeOutIn);
        assert_eq!(decision.outgoing_end_secs, 0.0);
        assert_eq!(decision.fade_out_secs, 0.0);
    }

    #[test]
    fn decision_round_trips_as_json() {
        let decision = AutoDjDirector::plan(&outgoing(), &incoming(), &AutoDjSettings::default());
        let json = serde_json::to_string(&decision).expect("serialize");
        let back: TransitionDecision = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, decision);
    }
}
