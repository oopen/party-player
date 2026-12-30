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
//! - [`TransitionStyle::FilterSweepCrossfade`] — bar crossfade + outgoing low-pass sweep and
//!   incoming high-pass sweep;
//! - [`TransitionStyle::DownbeatCut`] — short fade ending on an energetic downbeat;
//! - [`TransitionStyle::LongBlend`] — extended equal-power blend (8 or 16 bars, no effects);
//! - [`TransitionStyle::EchoOut`] — outgoing echo tail over two beats.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::autodj::AutoDjProfile::{Off, Smooth};
use serde::{Deserialize, Deserializer, Serialize};

/// Algorithm version for the pure transition/DSP renderer and control curves.
pub const DSP_ALGORITHM_VERSION: u32 = 2;
/// Algorithm version for transition effects (delay, reverb, saturation, riser, filters).
pub const EFFECTS_VERSION: u32 = 2;
/// Algorithm version for the EBU R128 loudness and true-peak measurement.
pub const LOUDNESS_ALGORITHM_VERSION: u32 = 1;
/// Algorithm version for the deterministic Auto-DJ planner/scoring model.
pub const DIRECTOR_ALGORITHM_VERSION: u32 = 2;
/// Algorithm version for normalized-gain calculation and cache keys.
pub const GAIN_ALGORITHM_VERSION: u32 = 1;
/// Schema version for optional persisted loudness/gain cache files.
pub const GAIN_CACHE_SCHEMA_VERSION: u32 = 1;
/// Schema version for plan/automation cache keys.
pub const PLAN_CACHE_SCHEMA_VERSION: u32 = 1;
/// Default bounded plan-cache capacity.
pub const PLAN_CACHE_DEFAULT_CAPACITY: usize = 256;

/// Documented sanitization bounds for additive transition effects.
pub const DELAY_MIN_SECS: f32 = 0.05;
/// Maximum feedback delay length in seconds.
pub const DELAY_MAX_SECS: f32 = 2.0;
/// Default feedback delay length in seconds.
pub const DELAY_DEFAULT_SECS: f32 = 0.25;
/// Maximum delay feedback amount.
pub const DELAY_MAX_FEEDBACK: f32 = 0.9;
/// Default delay feedback amount.
pub const DELAY_DEFAULT_FEEDBACK: f32 = 0.35;
/// Default delay wet mix.
pub const DELAY_DEFAULT_WET_MIX: f32 = 0.35;
/// Minimum delay damping cutoff in Hz.
pub const DELAY_MIN_DAMPING_HZ: f32 = 200.0;
/// Maximum delay damping cutoff in Hz.
pub const DELAY_MAX_DAMPING_HZ: f32 = 20_000.0;
/// Default delay damping cutoff in Hz.
pub const DELAY_DEFAULT_DAMPING_HZ: f32 = 8_000.0;
/// Default reverb room size (0..=1).
pub const REVERB_DEFAULT_ROOM_SIZE: f32 = 0.5;
/// Default reverb damping (0..=1).
pub const REVERB_DEFAULT_DAMPING: f32 = 0.4;
/// Default reverb wet mix.
pub const REVERB_DEFAULT_WET_MIX: f32 = 0.25;
/// Minimum bounded reverb tail in seconds.
pub const REVERB_MIN_TAIL_SECS: f32 = 0.1;
/// Maximum bounded reverb tail in seconds.
pub const REVERB_MAX_TAIL_SECS: f32 = 4.0;
/// Default reverb tail in seconds.
pub const REVERB_DEFAULT_TAIL_SECS: f32 = 1.5;
/// Maximum saturation drive in dB.
pub const SATURATION_MAX_DRIVE_DB: f32 = 18.0;
/// Default saturation drive in dB.
pub const SATURATION_DEFAULT_DRIVE_DB: f32 = 6.0;
/// Default saturation dry/wet mix.
pub const SATURATION_DEFAULT_MIX: f32 = 0.3;
/// Minimum riser duration in seconds.
pub const RISER_MIN_DURATION_SECS: f32 = 0.1;
/// Maximum riser duration in seconds.
pub const RISER_MAX_DURATION_SECS: f32 = 8.0;
/// Default riser duration in seconds.
pub const RISER_DEFAULT_DURATION_SECS: f32 = 2.0;
/// Minimum riser sweep frequency in Hz.
pub const RISER_MIN_HZ: f32 = 50.0;
/// Maximum riser sweep frequency in Hz.
pub const RISER_MAX_HZ: f32 = 16_000.0;
/// Default riser start frequency in Hz.
pub const RISER_DEFAULT_START_HZ: f32 = 250.0;
/// Default riser end frequency in Hz.
pub const RISER_DEFAULT_END_HZ: f32 = 6_000.0;
/// Minimum riser gain in dB.
pub const RISER_MIN_GAIN_DB: f32 = -36.0;
/// Maximum riser gain in dB.
pub const RISER_MAX_GAIN_DB: f32 = 0.0;
/// Default riser gain in dB.
pub const RISER_DEFAULT_GAIN_DB: f32 = -10.0;
/// Default riser deterministic seed.
pub const RISER_DEFAULT_SEED: u32 = 0x5EED_1234;
/// Minimum resonant filter Q.
pub const FILTER_MIN_Q: f32 = 0.5;
/// Maximum resonant filter Q.
pub const FILTER_MAX_Q: f32 = 8.0;
/// Butterworth / legacy default filter Q.
pub const FILTER_DEFAULT_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

fn default_delay_secs() -> f32 {
    DELAY_DEFAULT_SECS
}
fn default_delay_feedback() -> f32 {
    DELAY_DEFAULT_FEEDBACK
}
fn default_delay_wet_mix() -> f32 {
    DELAY_DEFAULT_WET_MIX
}
fn default_delay_damping_hz() -> f32 {
    DELAY_DEFAULT_DAMPING_HZ
}
fn default_reverb_room_size() -> f32 {
    REVERB_DEFAULT_ROOM_SIZE
}
fn default_reverb_damping() -> f32 {
    REVERB_DEFAULT_DAMPING
}
fn default_reverb_wet_mix() -> f32 {
    REVERB_DEFAULT_WET_MIX
}
fn default_reverb_tail_secs() -> f32 {
    REVERB_DEFAULT_TAIL_SECS
}
fn default_saturation_drive_db() -> f32 {
    SATURATION_DEFAULT_DRIVE_DB
}
fn default_saturation_mix() -> f32 {
    SATURATION_DEFAULT_MIX
}
fn default_riser_duration_secs() -> f32 {
    RISER_DEFAULT_DURATION_SECS
}
fn default_riser_start_hz() -> f32 {
    RISER_DEFAULT_START_HZ
}
fn default_riser_end_hz() -> f32 {
    RISER_DEFAULT_END_HZ
}
fn default_riser_gain_db() -> f32 {
    RISER_DEFAULT_GAIN_DB
}
fn default_riser_seed() -> u32 {
    RISER_DEFAULT_SEED
}
fn default_filter_q() -> f32 {
    FILTER_DEFAULT_Q
}

/// Clamps a finite-or-default effect parameter into `[min, max]`.
fn clamp_or(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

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
/// Default maximum amount of outgoing tail that Auto-DJ may cut early in fallback paths
/// (seconds). Smart cue-driven cuts use [`SMART_MAX_OUTRO_CUT_SECS`] instead.
pub const DEFAULT_MAX_EARLY_CUT_SECS: f64 = 60.0;
/// Default maximum tolerated BPM drift over an overlapping transition (seconds).
pub const DEFAULT_MAX_BPM_DRIFT_SECS: f64 = 0.12;
/// Default vocal-overlap threshold (both tracks at or above this disable long overlaps).
pub const DEFAULT_VOCAL_OVERLAP_THRESHOLD: f32 = 0.35;
/// Minimum key confidence required before the Camelot key gate applies.
pub const KEY_CONFIDENCE_THRESHOLD: f64 = 0.5;

/// Lower bound of a computed crossfade duration (seconds).
pub const MIN_CROSSFADE_SECS: f64 = 2.0;
/// Upper bound of a computed crossfade duration (seconds).
pub const MAX_CROSSFADE_SECS: f64 = 6.0;
/// Maximum intro cut in seconds.
pub const MAX_INTRO_CUT_SECS: f64 = 60.0;
/// Maximum intro cut as a fraction of the incoming track duration.
pub const MAX_INTRO_CUT_FRACTION: f64 = 0.40;
/// Maximum outro cut as a fraction of the outgoing track duration in fallback paths.
pub const MAX_OUTRO_CUT_FRACTION: f64 = 0.40;
/// Maximum Smart cue-driven early outro cut in seconds.
pub const SMART_MAX_OUTRO_CUT_SECS: f64 = 90.0;
/// Maximum Smart cue-driven early outro cut as a fraction of the outgoing duration.
pub const SMART_MAX_OUTRO_CUT_FRACTION: f64 = 0.50;
/// Maximum Smart intro cut in seconds.
pub const SMART_MAX_INTRO_CUT_SECS: f64 = MAX_INTRO_CUT_SECS;
/// Maximum Smart intro cut as a fraction of the incoming duration.
pub const SMART_MAX_INTRO_CUT_FRACTION: f64 = MAX_INTRO_CUT_FRACTION;
/// Smart minimum-played floor in seconds: outgoing handoffs never cut the main body earlier
/// than `max(90 s, 55% of duration)` (clamped to the track duration).
pub const SMART_MIN_PLAYED_FLOOR_SECS: f64 = 90.0;
/// Smart minimum-played fraction of the outgoing duration.
pub const SMART_MIN_PLAYED_FRACTION: f64 = 0.55;
/// Default minimum confidence for an outro cut cue (reuses the intro cue threshold).
pub const DEFAULT_MIN_OUTRO_CUE_CONFIDENCE: f64 = DEFAULT_MIN_INTRO_CUE_CONFIDENCE;
/// Maximum distance between a cue timestamp and an outgoing downbeat for quantization (seconds).
pub const CUE_QUANTIZATION_TOLERANCE_SECS: f64 = 0.05;
/// Bounded search window around a trusted outro cue, expressed in outgoing bars.
pub const OUTRO_CUE_TOLERANCE_BARS: f64 = 1.0;
/// Small lead margin used to keep planned handoffs strictly in the future of the current
/// playback position when planning from a live position.
pub const FUTURE_HANDOFF_MARGIN_SECS: f64 = 0.5;
/// Tie-break score bonus for a phrase-boundary downbeat within the outro cue tolerance window.
const OUTRO_CUE_PHRASE_BONUS: i32 = 2;
/// Base score bonus for a downbeat selected by cue-aware Smart selection. Large enough that a
/// cue-aligned candidate cannot lose to a late phrase-boundary fallback from another style.
const OUTRO_CUE_ALIGNED_BONUS: i32 = 40;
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
/// Incoming high-pass sweep starting cutoff (Hz).
pub const HIGH_PASS_IN_START_HZ: u32 = 1_200;
/// Incoming high-pass sweep ending cutoff (Hz).
pub const HIGH_PASS_IN_END_HZ: u32 = 20;

/// Echo delay length in beats.
pub const ECHO_DELAY_BEATS: f64 = 1.0;
/// Lower clamp for the echo delay (seconds).
pub const ECHO_DELAY_MIN_SECS: f64 = 0.15;
/// Upper clamp for the echo delay (seconds).
pub const ECHO_DELAY_MAX_SECS: f64 = 1.5;
/// Echo feedback amount.
pub const ECHO_FEEDBACK: f32 = 0.35;
/// Echo wet mix amount.
pub const ECHO_WET_MIX: f32 = 0.45;
/// Echo-out overlap in beats.
pub const ECHO_OVERLAP_BEATS: f64 = 2.0;
/// Lower clamp for the echo-out overlap (seconds).
pub const ECHO_OVERLAP_MIN_SECS: f64 = 0.8;
/// Upper clamp for the echo-out overlap (seconds).
pub const ECHO_OVERLAP_MAX_SECS: f64 = 2.5;
/// Long-blend candidate lengths in bars.
pub const LONG_BLEND_BARS: [u8; 2] = [8, 16];
/// Maximum total overlap for a long blend (seconds).
pub const LONG_BLEND_MAX_OVERLAP_SECS: f64 = 48.0;

const EPSILON: f64 = 1e-9;

/// Auto-DJ aggressiveness profile selected by the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

/// Mix-mode flavour for Smart Auto-DJ. `Off` and `Smooth` ignore this setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoDjMixMode {
    /// Default: effect recipes gated conservatively when musical fit supports them.
    #[default]
    Balanced,
    /// Prefer higher-impact effect recipes when all safety gates pass.
    Bold,
}

impl AutoDjMixMode {
    /// Stable snake_case key matching the serde representation.
    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Bold => "bold",
        }
    }

    /// Parses a mode key; unknown or invalid values fall back to [`Self::Balanced`].
    #[must_use]
    pub fn from_key(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "bold" => Self::Bold,
            _ => Self::Balanced,
        }
    }

    /// Human-readable label (English source locale).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Balanced => "Balanced",
            Self::Bold => "Bold",
        }
    }
}

struct AutoDjMixModeVisitor;

impl<'de> serde::de::Visitor<'de> for AutoDjMixModeVisitor {
    type Value = AutoDjMixMode;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a mix mode string")
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Ok(AutoDjMixMode::from_key(value))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Ok(AutoDjMixMode::from_key(&value))
    }

    fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Ok(AutoDjMixMode::Balanced)
    }

    fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Ok(AutoDjMixMode::Balanced)
    }

    fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Ok(AutoDjMixMode::Balanced)
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Ok(AutoDjMixMode::Balanced)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Ok(AutoDjMixMode::Balanced)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Ok(AutoDjMixMode::Balanced)
    }

    fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        AutoDjMixMode::deserialize(deserializer)
    }
}

impl<'de> Deserialize<'de> for AutoDjMixMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(AutoDjMixModeVisitor)
    }
}

/// Where the effective mix mode came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MixModeSource {
    /// Profile ignores mode or legacy/default settings were used.
    #[default]
    Default,
    /// Party-level Auto-DJ mix-mode setting.
    PartySetting,
    /// Per-handoff manual mode override.
    ForcedOverride,
}

impl MixModeSource {
    /// Stable snake_case key.
    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::PartySetting => "party_setting",
            Self::ForcedOverride => "forced_override",
        }
    }
}

/// One deterministic score component used to explain candidate ranking.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoreComponent {
    /// Stable component name (for example `bpm`, `energy`, `novelty`, `bold_impact`).
    pub name: String,
    /// Integer score delta contributed by this component.
    pub delta: i32,
}

/// Bounded recent-transition history used for deterministic novelty scoring.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TransitionHistory {
    /// Recently played transition styles, oldest first.
    #[serde(default)]
    pub recent_styles: Vec<TransitionStyle>,
    /// Recently played recipe identifiers, oldest first.
    #[serde(default)]
    pub recent_recipes: Vec<String>,
}

impl TransitionHistory {
    /// Keeps only the most recent [`MAX_RECENT_TRANSITIONS`] entries.
    #[must_use]
    pub fn bounded(mut self) -> Self {
        const MAX: usize = MAX_RECENT_TRANSITIONS;
        if self.recent_styles.len() > MAX {
            let excess = self.recent_styles.len() - MAX;
            self.recent_styles.drain(..excess);
        }
        if self.recent_recipes.len() > MAX {
            let excess = self.recent_recipes.len() - MAX;
            self.recent_recipes.drain(..excess);
        }
        self
    }
}

/// Maximum number of history entries considered by novelty scoring.
pub const MAX_RECENT_TRANSITIONS: usize = 8;
/// Bold mode score bonus applied to high-impact recipes when all gates pass.
pub const BOLD_IMPACT_BONUS: i32 = 8;
/// Score penalty per occurrence of the same style in recent history.
pub const HISTORY_STYLE_PENALTY: i32 = 4;
/// Score penalty for repeating the exact same recipe identifier.
pub const HISTORY_RECIPE_PENALTY: i32 = 3;

fn default_max_bpm_drift_secs() -> f64 {
    DEFAULT_MAX_BPM_DRIFT_SECS
}

fn default_vocal_overlap_threshold() -> f32 {
    DEFAULT_VOCAL_OVERLAP_THRESHOLD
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
    /// Maximum outgoing tail cut early by Auto-DJ in seconds (default 60.0).
    pub max_early_cut_secs: f64,
    /// Maximum tolerated BPM drift over an overlapping transition in seconds (default 0.12).
    #[serde(default = "default_max_bpm_drift_secs")]
    pub max_bpm_drift_secs: f64,
    /// Vocal-overlap threshold: if both tracks meet it, only short overlaps are allowed
    /// (default 0.35).
    #[serde(default = "default_vocal_overlap_threshold")]
    pub vocal_overlap_threshold: f32,
    /// Smart mix-mode flavour (default [`AutoDjMixMode::Balanced`]); ignored by Off/Smooth.
    #[serde(default)]
    pub mix_mode: AutoDjMixMode,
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
            max_bpm_drift_secs: DEFAULT_MAX_BPM_DRIFT_SECS,
            vocal_overlap_threshold: DEFAULT_VOCAL_OVERLAP_THRESHOLD,
            mix_mode: AutoDjMixMode::Balanced,
        }
    }
}

impl AutoDjSettings {
    /// Deterministic settings fingerprint for cache keys (includes mix mode/profile).
    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        let resolved = Resolved::from_settings(self);
        let mut hasher = StableHasher::new();
        hasher.write_u8(match resolved.profile {
            AutoDjProfile::Off => 0,
            AutoDjProfile::Smooth => 1,
            AutoDjProfile::Smart => 2,
        });
        hasher.write_u8(u8::from(resolved.intro_cut_enabled));
        hasher.write_u64(u64::from(resolved.bars));
        hasher.write_f64(resolved.tolerance_pct);
        hasher.write_f64(resolved.fade_in);
        hasher.write_f64(resolved.fade_out);
        hasher.write_f64(resolved.min_grid_confidence);
        hasher.write_f64(resolved.min_intro_confidence);
        hasher.write_f64(resolved.max_early_cut);
        hasher.write_f64(resolved.max_bpm_drift_secs);
        hasher.write_f64(resolved.vocal_overlap_threshold);
        hasher.write_u8(match resolved.mix_mode {
            AutoDjMixMode::Balanced => 0,
            AutoDjMixMode::Bold => 1,
        });
        hasher.finish()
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
    /// Optional estimated start of the outro tail / end of the main body (must be
    /// downbeat-quantized and trusted before Smart uses it for an early handoff).
    #[serde(default)]
    pub outro_cue: Option<CuePoint>,
    /// Energy of the beginning of the track (0..=1).
    pub intro_energy: f32,
    /// Energy of the end of the track (0..=1).
    pub outro_energy: f32,
    /// Relative low-frequency (bass) energy of the track (0..=1).
    pub low_band_energy: f32,
    /// Estimated vocal presence (0..=1).
    #[serde(default)]
    pub vocal_score: f32,
    /// Optional Camelot harmonic key code (e.g. `"8A"` or `"8B"`).
    #[serde(default)]
    pub key_camelot: Option<String>,
    /// Confidence of the Camelot key estimate (0..=1).
    #[serde(default)]
    pub key_confidence: f32,
    /// Alternate plausible BPM octaves (half/double/raw) supplied by analysis.
    #[serde(default)]
    pub bpm_alternates: Vec<f64>,
}

impl TrackAnalysis {
    /// Deterministic fingerprint of all analysis fields affecting transition planning.
    ///
    /// Used by [`PlanCacheKey`] so any analysis update invalidates cached plans.
    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        let mut hasher = StableHasher::new();
        hasher.write_f64(self.duration_secs);
        match &self.grid {
            Some(grid) => {
                hasher.write_u8(1);
                hasher.write_f64(grid.bpm);
                hasher.write_f64(grid.confidence);
                hasher.write_usize(grid.beats.len());
                for beat in &grid.beats {
                    hasher.write_f64(*beat);
                }
                hasher.write_usize(grid.downbeats.len());
                for downbeat in &grid.downbeats {
                    hasher.write_f64(*downbeat);
                }
            }
            None => hasher.write_u8(0),
        }
        match self.intro_cue {
            Some(cue) => {
                hasher.write_u8(1);
                hasher.write_f64(cue.time_secs);
                hasher.write_f64(cue.confidence);
            }
            None => hasher.write_u8(0),
        }
        match self.outro_cue {
            Some(cue) => {
                hasher.write_u8(1);
                hasher.write_f64(cue.time_secs);
                hasher.write_f64(cue.confidence);
            }
            None => hasher.write_u8(0),
        }
        hasher.write_f32(self.intro_energy);
        hasher.write_f32(self.outro_energy);
        hasher.write_f32(self.low_band_energy);
        hasher.write_f32(self.vocal_score);
        match &self.key_camelot {
            Some(key) => {
                hasher.write_u8(1);
                hasher.write_bytes(key.as_bytes());
            }
            None => hasher.write_u8(0),
        }
        hasher.write_f32(self.key_confidence);
        hasher.write_usize(self.bpm_alternates.len());
        for alternate in &self.bpm_alternates {
            hasher.write_f64(*alternate);
        }
        hasher.finish()
    }
}

/// Small deterministic FNV-1a hasher used for cache keys/fingerprints (no random seed).
#[derive(Clone, Debug)]
struct StableHasher(u64);

impl StableHasher {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.write_bytes(&[value]);
    }

    fn write_u64(&mut self, value: u64) {
        self.write_bytes(&value.to_le_bytes());
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    fn write_f32(&mut self, value: f32) {
        let normalized = if value.is_finite() {
            if value == 0.0 { 0.0_f32 } else { value }
        } else {
            0.0_f32
        };
        self.write_bytes(&normalized.to_bits().to_le_bytes());
    }

    fn write_f64(&mut self, value: f64) {
        let normalized = if value.is_finite() {
            if value == 0.0 { 0.0_f64 } else { value }
        } else {
            0.0_f64
        };
        self.write_bytes(&normalized.to_bits().to_le_bytes());
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// Strategy selected for one transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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
    /// Bar-aligned crossfade with filter sweeps on both decks.
    FilterSweepCrossfade,
    /// Short fade-out ending on an outgoing downbeat, energetic cut.
    DownbeatCut,
    /// Extended equal-power blend over 8 or 16 bars.
    LongBlend,
    /// Outgoing echo tail transitioning into the incoming track's intro cue.
    EchoOut,
    /// Equal-power blend with a deterministic reverb send/tail (appended additively).
    ReverbBlend,
    /// Filter/riser build into an energetic incoming intro (appended additively).
    RiserBuild,
}

impl TransitionStyle {
    /// Stable UI order of all transition styles.
    pub const ALL: [TransitionStyle; 10] = [
        TransitionStyle::FadeOutIn,
        TransitionStyle::BeatAlignedFade,
        TransitionStyle::CrossfadeBarAligned,
        TransitionStyle::BassSwapCrossfade,
        TransitionStyle::FilterSweepCrossfade,
        TransitionStyle::DownbeatCut,
        TransitionStyle::LongBlend,
        TransitionStyle::EchoOut,
        TransitionStyle::ReverbBlend,
        TransitionStyle::RiserBuild,
    ];

    /// Stable snake_case key matching the serde representation.
    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            Self::FadeOutIn => "fade_out_in",
            Self::BeatAlignedFade => "beat_aligned_fade",
            Self::CrossfadeBarAligned => "crossfade_bar_aligned",
            Self::BassSwapCrossfade => "bass_swap_crossfade",
            Self::FilterSweepCrossfade => "filter_sweep_crossfade",
            Self::DownbeatCut => "downbeat_cut",
            Self::LongBlend => "long_blend",
            Self::EchoOut => "echo_out",
            Self::ReverbBlend => "reverb_blend",
            Self::RiserBuild => "riser_build",
        }
    }

    /// Parses a style from its stable snake_case key.
    #[must_use]
    pub fn from_key(value: &str) -> Option<Self> {
        match value {
            "fade_out_in" => Some(Self::FadeOutIn),
            "beat_aligned_fade" => Some(Self::BeatAlignedFade),
            "crossfade_bar_aligned" => Some(Self::CrossfadeBarAligned),
            "bass_swap_crossfade" => Some(Self::BassSwapCrossfade),
            "filter_sweep_crossfade" => Some(Self::FilterSweepCrossfade),
            "downbeat_cut" => Some(Self::DownbeatCut),
            "long_blend" => Some(Self::LongBlend),
            "echo_out" => Some(Self::EchoOut),
            "reverb_blend" => Some(Self::ReverbBlend),
            "riser_build" => Some(Self::RiserBuild),
            _ => None,
        }
    }

    /// Human-readable label for UI display.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::FadeOutIn => "Fade out/in",
            Self::BeatAlignedFade => "Beat-aligned fade",
            Self::CrossfadeBarAligned => "Crossfade",
            Self::BassSwapCrossfade => "Bass-swap crossfade",
            Self::FilterSweepCrossfade => "Filter fade",
            Self::DownbeatCut => "Downbeat cut",
            Self::LongBlend => "Long blend",
            Self::EchoOut => "Echo out",
            Self::ReverbBlend => "Reverb blend",
            Self::RiserBuild => "Riser build",
        }
    }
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
    /// Sweep the incoming deck's high-pass cutoff from start to end during the overlap.
    HighPassIn {
        /// Starting high-pass cutoff in Hz.
        high_pass_start_hz: u32,
        /// Ending high-pass cutoff in Hz.
        high_pass_end_hz: u32,
    },
    /// Feedback echo on the outgoing deck while the incoming deck starts.
    EchoOut {
        /// Echo delay in seconds.
        delay_secs: f32,
        /// Feedback amount.
        feedback: f32,
        /// Wet mix amount.
        wet_mix: f32,
    },
    /// General feedback delay (optionally ping-pong and damped) over the transition window.
    Delay {
        /// Delay time in seconds (`0.05..=2.0`).
        #[serde(default = "default_delay_secs")]
        delay_secs: f32,
        /// Feedback amount (`0.0..=0.9`).
        #[serde(default = "default_delay_feedback")]
        feedback: f32,
        /// Wet mix (`0.0..=1.0`).
        #[serde(default = "default_delay_wet_mix")]
        wet_mix: f32,
        /// Cross-feed delay repeats between stereo channels.
        #[serde(default)]
        ping_pong: bool,
        /// One-pole damping cutoff in Hz (`200..=20000`).
        #[serde(default = "default_delay_damping_hz")]
        damping_hz: f32,
    },
    /// Deterministic comb/allpass reverb send with a bounded tail.
    Reverb {
        /// Room size (`0.0..=1.0`).
        #[serde(default = "default_reverb_room_size")]
        room_size: f32,
        /// High-frequency damping (`0.0..=1.0`).
        #[serde(default = "default_reverb_damping")]
        damping: f32,
        /// Wet mix (`0.0..=1.0`).
        #[serde(default = "default_reverb_wet_mix")]
        wet_mix: f32,
        /// Bounded tail duration in seconds (`0.1..=4.0`).
        #[serde(default = "default_reverb_tail_secs")]
        tail_secs: f32,
    },
    /// Soft-clip harmonic saturation with optional fixed 2x oversampling.
    Saturation {
        /// Drive in dB (`0.0..=18.0`).
        #[serde(default = "default_saturation_drive_db")]
        drive_db: f32,
        /// Dry/wet mix (`0.0..=1.0`).
        #[serde(default = "default_saturation_mix")]
        mix: f32,
        /// Use the fixed 2x oversampled waveshaper path.
        #[serde(default)]
        oversample: bool,
    },
    /// Deterministic oscillator/noise band sweep riser.
    Riser {
        /// Duration in seconds (`0.1..=8.0`).
        #[serde(default = "default_riser_duration_secs")]
        duration_secs: f32,
        /// Starting sweep frequency in Hz.
        #[serde(default = "default_riser_start_hz")]
        start_hz: f32,
        /// Ending sweep frequency in Hz.
        #[serde(default = "default_riser_end_hz")]
        end_hz: f32,
        /// Output gain in dB (`-36..=0`).
        #[serde(default = "default_riser_gain_db")]
        gain_db: f32,
        /// Deterministic PRNG seed.
        #[serde(default = "default_riser_seed")]
        seed: u32,
    },
    /// Resonant low-pass sweep on the outgoing deck (additive variant preserving legacy fields).
    ResonantFilterSweep {
        /// Starting low-pass cutoff in Hz.
        low_pass_start_hz: u32,
        /// Ending low-pass cutoff in Hz.
        low_pass_end_hz: u32,
        /// Filter resonance Q (`0.5..=8.0`).
        #[serde(default = "default_filter_q")]
        resonance_q: f32,
    },
    /// Resonant high-pass sweep on the incoming deck (additive variant preserving legacy fields).
    ResonantHighPassIn {
        /// Starting high-pass cutoff in Hz.
        high_pass_start_hz: u32,
        /// Ending high-pass cutoff in Hz.
        high_pass_end_hz: u32,
        /// Filter resonance Q (`0.5..=8.0`).
        #[serde(default = "default_filter_q")]
        resonance_q: f32,
    },
}

impl TransitionEffect {
    /// Returns a deterministically sanitized copy with all parameters in documented ranges.
    ///
    /// Invalid/non-finite numbers resolve to documented defaults; unknown variants cannot be
    /// constructed by callers. No input can panic.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        match self {
            Self::BassSwap {
                low_shelf_hz,
                cut_db,
                swap_at_fraction,
            } => Self::BassSwap {
                low_shelf_hz: if low_shelf_hz.is_finite() && *low_shelf_hz > 0.0 {
                    (*low_shelf_hz).clamp(10.0, 24_000.0)
                } else {
                    BASS_SWAP_LOW_SHELF_HZ
                },
                cut_db: if cut_db.is_finite() {
                    (*cut_db).clamp(-60.0, 24.0)
                } else {
                    BASS_SWAP_CUT_DB
                },
                swap_at_fraction: if swap_at_fraction.is_finite() {
                    (*swap_at_fraction).clamp(0.0, 1.0)
                } else {
                    BASS_SWAP_AT_FRACTION
                },
            },
            Self::FilterSweep {
                low_pass_start_hz,
                low_pass_end_hz,
            } => Self::FilterSweep {
                low_pass_start_hz: if *low_pass_start_hz == 0 {
                    FILTER_SWEEP_START_HZ
                } else {
                    (*low_pass_start_hz).clamp(10, 24_000)
                },
                low_pass_end_hz: if *low_pass_end_hz == 0 {
                    FILTER_SWEEP_END_HZ
                } else {
                    (*low_pass_end_hz).clamp(10, 24_000)
                },
            },
            Self::HighPassIn {
                high_pass_start_hz,
                high_pass_end_hz,
            } => Self::HighPassIn {
                high_pass_start_hz: if *high_pass_start_hz == 0 {
                    HIGH_PASS_IN_START_HZ
                } else {
                    (*high_pass_start_hz).clamp(10, 24_000)
                },
                high_pass_end_hz: if *high_pass_end_hz == 0 {
                    HIGH_PASS_IN_END_HZ
                } else {
                    (*high_pass_end_hz).clamp(10, 24_000)
                },
            },
            Self::EchoOut {
                delay_secs,
                feedback,
                wet_mix,
            } => Self::EchoOut {
                delay_secs: clamp_or(*delay_secs, 0.05, 2.0, 0.25),
                feedback: clamp_or(*feedback, 0.0, DELAY_MAX_FEEDBACK, DELAY_DEFAULT_FEEDBACK),
                wet_mix: clamp_or(*wet_mix, 0.0, 1.0, DELAY_DEFAULT_WET_MIX),
            },
            Self::Delay {
                delay_secs,
                feedback,
                wet_mix,
                ping_pong,
                damping_hz,
            } => Self::Delay {
                delay_secs: clamp_or(
                    *delay_secs,
                    DELAY_MIN_SECS,
                    DELAY_MAX_SECS,
                    DELAY_DEFAULT_SECS,
                ),
                feedback: clamp_or(*feedback, 0.0, DELAY_MAX_FEEDBACK, DELAY_DEFAULT_FEEDBACK),
                wet_mix: clamp_or(*wet_mix, 0.0, 1.0, DELAY_DEFAULT_WET_MIX),
                ping_pong: *ping_pong,
                damping_hz: clamp_or(
                    *damping_hz,
                    DELAY_MIN_DAMPING_HZ,
                    DELAY_MAX_DAMPING_HZ,
                    DELAY_DEFAULT_DAMPING_HZ,
                ),
            },
            Self::Reverb {
                room_size,
                damping,
                wet_mix,
                tail_secs,
            } => Self::Reverb {
                room_size: clamp_or(*room_size, 0.0, 1.0, REVERB_DEFAULT_ROOM_SIZE),
                damping: clamp_or(*damping, 0.0, 1.0, REVERB_DEFAULT_DAMPING),
                wet_mix: clamp_or(*wet_mix, 0.0, 1.0, REVERB_DEFAULT_WET_MIX),
                tail_secs: clamp_or(
                    *tail_secs,
                    REVERB_MIN_TAIL_SECS,
                    REVERB_MAX_TAIL_SECS,
                    REVERB_DEFAULT_TAIL_SECS,
                ),
            },
            Self::Saturation {
                drive_db,
                mix,
                oversample,
            } => Self::Saturation {
                drive_db: clamp_or(
                    *drive_db,
                    0.0,
                    SATURATION_MAX_DRIVE_DB,
                    SATURATION_DEFAULT_DRIVE_DB,
                ),
                mix: clamp_or(*mix, 0.0, 1.0, SATURATION_DEFAULT_MIX),
                oversample: *oversample,
            },
            Self::Riser {
                duration_secs,
                start_hz,
                end_hz,
                gain_db,
                seed,
            } => Self::Riser {
                duration_secs: clamp_or(
                    *duration_secs,
                    RISER_MIN_DURATION_SECS,
                    RISER_MAX_DURATION_SECS,
                    RISER_DEFAULT_DURATION_SECS,
                ),
                start_hz: clamp_or(
                    *start_hz,
                    RISER_MIN_HZ,
                    RISER_MAX_HZ,
                    RISER_DEFAULT_START_HZ,
                ),
                end_hz: clamp_or(*end_hz, RISER_MIN_HZ, RISER_MAX_HZ, RISER_DEFAULT_END_HZ),
                gain_db: clamp_or(
                    *gain_db,
                    RISER_MIN_GAIN_DB,
                    RISER_MAX_GAIN_DB,
                    RISER_DEFAULT_GAIN_DB,
                ),
                seed: *seed,
            },
            Self::ResonantFilterSweep {
                low_pass_start_hz,
                low_pass_end_hz,
                resonance_q,
            } => Self::ResonantFilterSweep {
                low_pass_start_hz: if *low_pass_start_hz == 0 {
                    FILTER_SWEEP_START_HZ
                } else {
                    (*low_pass_start_hz).clamp(10, 24_000)
                },
                low_pass_end_hz: if *low_pass_end_hz == 0 {
                    FILTER_SWEEP_END_HZ
                } else {
                    (*low_pass_end_hz).clamp(10, 24_000)
                },
                resonance_q: clamp_or(*resonance_q, FILTER_MIN_Q, FILTER_MAX_Q, FILTER_DEFAULT_Q),
            },
            Self::ResonantHighPassIn {
                high_pass_start_hz,
                high_pass_end_hz,
                resonance_q,
            } => Self::ResonantHighPassIn {
                high_pass_start_hz: if *high_pass_start_hz == 0 {
                    HIGH_PASS_IN_START_HZ
                } else {
                    (*high_pass_start_hz).clamp(10, 24_000)
                },
                high_pass_end_hz: if *high_pass_end_hz == 0 {
                    HIGH_PASS_IN_END_HZ
                } else {
                    (*high_pass_end_hz).clamp(10, 24_000)
                },
                resonance_q: clamp_or(*resonance_q, FILTER_MIN_Q, FILTER_MAX_Q, FILTER_DEFAULT_Q),
            },
        }
    }

    /// Short human-readable summary used in decision reasons.
    #[must_use]
    pub fn summary(&self) -> String {
        match self.sanitized() {
            Self::BassSwap {
                low_shelf_hz,
                cut_db,
                swap_at_fraction,
            } => format!(
                "bass swap {low_shelf_hz:.0} Hz {cut_db:.1} dB at {:.2}",
                swap_at_fraction
            ),
            Self::FilterSweep {
                low_pass_start_hz,
                low_pass_end_hz,
            } => format!("filter sweep {low_pass_start_hz}->{low_pass_end_hz} Hz"),
            Self::HighPassIn {
                high_pass_start_hz,
                high_pass_end_hz,
            } => format!("high-pass in {high_pass_start_hz}->{high_pass_end_hz} Hz"),
            Self::EchoOut {
                delay_secs,
                feedback,
                wet_mix,
            } => format!("echo {delay_secs:.2}s fb {feedback:.2} wet {wet_mix:.2}"),
            Self::Delay {
                delay_secs,
                feedback,
                wet_mix,
                ping_pong,
                damping_hz,
            } => format!(
                "delay {delay_secs:.2}s fb {feedback:.2} wet {wet_mix:.2}{} damping {damping_hz:.0} Hz",
                if ping_pong { " ping-pong" } else { "" }
            ),
            Self::Reverb {
                room_size,
                damping,
                wet_mix,
                tail_secs,
            } => format!(
                "reverb room {room_size:.2} damping {damping:.2} wet {wet_mix:.2} tail {tail_secs:.2}s"
            ),
            Self::Saturation {
                drive_db,
                mix,
                oversample,
            } => format!(
                "saturation {drive_db:.1} dB mix {mix:.2}{}",
                if oversample { " 2x" } else { "" }
            ),
            Self::Riser {
                duration_secs,
                start_hz,
                end_hz,
                gain_db,
                seed,
            } => format!(
                "riser {duration_secs:.2}s {start_hz:.0}->{end_hz:.0} Hz {gain_db:.1} dB seed {seed:#x}"
            ),
            Self::ResonantFilterSweep {
                low_pass_start_hz,
                low_pass_end_hz,
                resonance_q,
            } => format!(
                "resonant filter sweep {low_pass_start_hz}->{low_pass_end_hz} Hz Q {resonance_q:.2}"
            ),
            Self::ResonantHighPassIn {
                high_pass_start_hz,
                high_pass_end_hz,
                resonance_q,
            } => format!(
                "resonant high-pass {high_pass_start_hz}->{high_pass_end_hz} Hz Q {resonance_q:.2}"
            ),
        }
    }
}

/// Complete, explainable Auto-DJ decision for one pair of tracks.
///
/// Timing is expressed on the outgoing track's timeline: `incoming_play_at_secs` is when the
/// incoming deck starts playing; `overlap_secs` is greater than zero only for overlapping styles.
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
    /// Effective mix mode used to build this decision (additive, serde defaulted).
    #[serde(default)]
    pub effective_mix_mode: AutoDjMixMode,
    /// Source of the effective mix mode (additive, serde defaulted).
    #[serde(default)]
    pub mode_source: MixModeSource,
    /// Selected recipe identifier for explainability/novelty scoring.
    #[serde(default)]
    pub recipe: Option<String>,
    /// Deterministic score breakdown (sum matches `score` for available candidates).
    #[serde(default)]
    pub score_components: Vec<ScoreComponent>,
}

/// Availability and score of one transition style for a given track pair.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransitionOption {
    /// Presented transition style.
    pub style: TransitionStyle,
    /// Human-readable style label.
    pub label: String,
    /// Whether the style could be evaluated successfully.
    pub available: bool,
    /// Explanation (unavailability reason or summary of the candidate decision).
    pub reason: Option<String>,
    /// Candidate score for available options; `None` when unavailable.
    pub score: Option<i32>,
    /// Effects attached to the best candidate for this style (additive defaulted).
    #[serde(default)]
    pub effects: Vec<TransitionEffect>,
    /// Score breakdown for the best candidate (additive defaulted).
    #[serde(default)]
    pub score_components: Vec<ScoreComponent>,
    /// Recipe identifier for the best candidate (additive defaulted).
    #[serde(default)]
    pub recipe: Option<String>,
}

/// Full plan including the selected decision, per-style options and manual override echo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransitionPlan {
    /// Selected decision (forced style when available, otherwise the best available candidate).
    pub decision: TransitionDecision,
    /// One option for every style in [`TransitionStyle::ALL`].
    pub options: Vec<TransitionOption>,
    /// Style requested by the host, if any.
    pub forced_style: Option<TransitionStyle>,
    /// Per-handoff mix-mode override requested by the host, if any.
    #[serde(default)]
    pub forced_mode: Option<AutoDjMixMode>,
    /// Effective mix mode resolved for this plan.
    #[serde(default)]
    pub effective_mix_mode: AutoDjMixMode,
    /// Source of the effective mix mode.
    #[serde(default)]
    pub mode_source: MixModeSource,
}

/// Full planner options preserving backwards-compatible wrapper functions.
#[derive(Clone, Debug, Default)]
pub struct TransitionPlanOptions {
    /// Per-handoff forced style (highest precedence).
    pub forced_style: Option<TransitionStyle>,
    /// Per-handoff mix-mode override.
    pub forced_mode: Option<AutoDjMixMode>,
    /// Current outgoing playback position in seconds (future-safety).
    pub position_secs: Option<f64>,
    /// Bounded recent-transition history for novelty scoring.
    pub history: TransitionHistory,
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
    max_bpm_drift_secs: f64,
    vocal_overlap_threshold: f64,
    mix_mode: AutoDjMixMode,
    mode_source: MixModeSource,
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
        let smart = settings.profile == AutoDjProfile::Smart;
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
            max_bpm_drift_secs: finite_or(settings.max_bpm_drift_secs, DEFAULT_MAX_BPM_DRIFT_SECS),
            vocal_overlap_threshold: finite_or(
                f64::from(settings.vocal_overlap_threshold),
                f64::from(DEFAULT_VOCAL_OVERLAP_THRESHOLD),
            )
            .clamp(0.0, 1.0),
            mix_mode: if smart {
                settings.mix_mode
            } else {
                AutoDjMixMode::Balanced
            },
            mode_source: if smart {
                MixModeSource::PartySetting
            } else {
                MixModeSource::Default
            },
        }
    }

    fn with_forced_mode(mut self, forced_mode: Option<AutoDjMixMode>) -> Self {
        if self.profile == AutoDjProfile::Smart
            && let Some(mode) = forced_mode
        {
            self.mix_mode = mode;
            self.mode_source = MixModeSource::ForcedOverride;
        }
        self
    }

    fn profile_label(&self) -> &'static str {
        match self.profile {
            AutoDjProfile::Off => "off",
            AutoDjProfile::Smooth => "smooth",
            AutoDjProfile::Smart => "smart",
        }
    }
}

struct Candidate {
    decision: TransitionDecision,
    priority: u8,
}

#[derive(Clone, Copy, Debug)]
struct BpmMatch {
    /// Effective outgoing BPM used for bar/overlap timing.
    out_bpm: f64,
    /// Effective incoming BPM after octave normalization.
    effective_in_bpm: f64,
    diff_pct: f64,
    half_double: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum KeyRelation {
    Unknown,
    Compatible { outgoing: String, incoming: String },
    Incompatible { outgoing: String, incoming: String },
}

impl KeyRelation {
    fn score_adjust(&self) -> i32 {
        match self {
            Self::Compatible { .. } => 3,
            Self::Incompatible { .. } => -12,
            Self::Unknown => 0,
        }
    }

    fn reason(&self) -> Option<String> {
        match self {
            Self::Unknown => None,
            Self::Compatible { outgoing, incoming } => {
                Some(format!("Camelot keys compatible: {outgoing} -> {incoming}"))
            }
            Self::Incompatible { outgoing, incoming } => Some(format!(
                "key clash: {outgoing} vs {incoming} (not same/relative/adjacent Camelot; overlap score reduced)"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct DownbeatPick {
    time: f64,
    early_cut: f64,
    phrase_boundary: bool,
    score: i32,
}

impl AutoDjDirector {
    /// Returns the trusted incoming intro cut for single-track playback, matching the
    /// Director's own incoming-start rule (Smart limits `min(60 s, 40%)`, quantized cue and
    /// confidence gate).
    #[must_use]
    pub fn intro_cut_secs(incoming: &TrackAnalysis, settings: &AutoDjSettings) -> f64 {
        let resolved = Resolved::from_settings(settings);
        effective_incoming_start(incoming, &resolved).0
    }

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
        Self::plan_with_options(outgoing, incoming, settings, None).decision
    }

    /// Plans the transition and reports availability/score for every transition style.
    ///
    /// If `forced_style` is available it is returned even when it is not the highest-scoring
    /// candidate, with a reason noting the manual selection. If it is unavailable, the normal
    /// best available decision is returned with a `"Manual selection unavailable: ..."` prefix.
    #[must_use]
    pub fn plan_with_options(
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        settings: &AutoDjSettings,
        forced_style: Option<TransitionStyle>,
    ) -> TransitionPlan {
        Self::plan_with_options_at_position(outgoing, incoming, settings, forced_style, None)
    }

    /// Like [`Self::plan_with_options`], with the current outgoing playback position.
    ///
    /// The planner stays pure: `position_secs` is supplied by the caller (for example the
    /// Master controller) and is only used to keep the planned mix start strictly in the
    /// future. When a cue target or mix window has already started, the planner selects a later
    /// valid downbeat or falls back to a future-safe timed fade.
    #[must_use]
    pub fn plan_with_options_at_position(
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        settings: &AutoDjSettings,
        forced_style: Option<TransitionStyle>,
        position_secs: Option<f64>,
    ) -> TransitionPlan {
        Self::plan_with_options_at_position_mode(
            outgoing,
            incoming,
            settings,
            forced_style,
            None,
            position_secs,
        )
    }

    /// Like [`Self::plan_with_options_at_position`] with an additive per-handoff mix-mode
    /// override. Precedence is forced style > forced mode > party setting; Off/Smooth ignore
    /// both mode inputs and always resolve to Balanced with no effects/new styles.
    #[must_use]
    pub fn plan_with_options_at_position_mode(
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        settings: &AutoDjSettings,
        forced_style: Option<TransitionStyle>,
        forced_mode: Option<AutoDjMixMode>,
        position_secs: Option<f64>,
    ) -> TransitionPlan {
        Self::plan_with_full_options(
            outgoing,
            incoming,
            settings,
            &TransitionPlanOptions {
                forced_style,
                forced_mode,
                position_secs,
                history: TransitionHistory::default(),
            },
        )
    }

    /// Alias for [`Self::plan_with_options_at_position_mode`] used by host integrations.
    #[must_use]
    pub fn plan_with_mode_override_at_position(
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        settings: &AutoDjSettings,
        forced_style: Option<TransitionStyle>,
        forced_mode: Option<AutoDjMixMode>,
        position_secs: Option<f64>,
    ) -> TransitionPlan {
        Self::plan_with_options_at_position_mode(
            outgoing,
            incoming,
            settings,
            forced_style,
            forced_mode,
            position_secs,
        )
    }

    /// Full deterministic planner entry point with optional style/mode overrides, future
    /// position and recent transition history for novelty scoring.
    #[must_use]
    pub fn plan_with_full_options(
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        settings: &AutoDjSettings,
        options: &TransitionPlanOptions,
    ) -> TransitionPlan {
        let resolved = Resolved::from_settings(settings).with_forced_mode(options.forced_mode);
        let forced_style = options.forced_style;
        let history = options.history.clone().bounded();
        let duration_out = valid_duration(outgoing.duration_secs);
        let (incoming_start, cue_reason) = effective_incoming_start(incoming, &resolved);
        let future_floor = options
            .position_secs
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(|value| value + FUTURE_HANDOFF_MARGIN_SECS);

        let fallback = fade_out_in(
            &resolved,
            duration_out,
            incoming_start,
            &cue_reason,
            future_floor,
        );
        let crossfade_context = CrossfadeContext::evaluate(
            outgoing,
            incoming,
            &resolved,
            duration_out,
            incoming_start,
            &cue_reason,
            future_floor,
        );

        let mut outcomes: Vec<(TransitionStyle, Result<Candidate, String>)> =
            Vec::with_capacity(TransitionStyle::ALL.len());
        for style in TransitionStyle::ALL {
            let outcome = if let Err(reason) = style_supported(resolved.profile, style) {
                Err(reason)
            } else {
                match style {
                    TransitionStyle::FadeOutIn => Ok(Candidate {
                        decision: fallback.clone(),
                        priority: 0,
                    }),
                    TransitionStyle::BeatAlignedFade => beat_aligned_fade(
                        outgoing,
                        &resolved,
                        duration_out,
                        incoming_start,
                        &cue_reason,
                        future_floor,
                    ),
                    TransitionStyle::CrossfadeBarAligned => match &crossfade_context {
                        Ok(context) => context.plain(),
                        Err(reason) => Err(reason.clone()),
                    },
                    TransitionStyle::BassSwapCrossfade => match &crossfade_context {
                        Ok(context) => context.bass_swap(outgoing, incoming),
                        Err(reason) => Err(reason.clone()),
                    },
                    TransitionStyle::FilterSweepCrossfade => match &crossfade_context {
                        Ok(context) => context.filter_sweep(outgoing),
                        Err(reason) => Err(reason.clone()),
                    },
                    TransitionStyle::DownbeatCut => downbeat_cut(
                        outgoing,
                        incoming,
                        &resolved,
                        duration_out,
                        incoming_start,
                        &cue_reason,
                        future_floor,
                    ),
                    TransitionStyle::LongBlend => long_blend(
                        outgoing,
                        incoming,
                        &resolved,
                        duration_out,
                        incoming_start,
                        &cue_reason,
                        future_floor,
                    ),
                    TransitionStyle::EchoOut => echo_out(
                        outgoing,
                        &resolved,
                        duration_out,
                        incoming_start,
                        &cue_reason,
                        future_floor,
                    ),
                    TransitionStyle::ReverbBlend => match &crossfade_context {
                        Ok(context) => context.reverb_blend(&resolved),
                        Err(reason) => Err(reason.clone()),
                    },
                    TransitionStyle::RiserBuild => match &crossfade_context {
                        Ok(context) => context.riser_build(outgoing, incoming, &resolved),
                        Err(reason) => Err(reason.clone()),
                    },
                }
            };
            let outcome = outcome.map(|mut candidate| {
                finalize_candidate(
                    &mut candidate,
                    style,
                    &resolved,
                    outgoing,
                    incoming,
                    &history,
                );
                candidate
            });
            outcomes.push((style, outcome));
        }

        let mut options_out = Vec::with_capacity(TransitionStyle::ALL.len());
        let mut best: Option<&Candidate> = None;
        for (style, outcome) in &outcomes {
            match outcome {
                Ok(candidate) => {
                    options_out.push(TransitionOption {
                        style: *style,
                        label: style.label().to_owned(),
                        available: true,
                        reason: Some(candidate.decision.reasons.join("; ")),
                        score: Some(candidate.decision.score),
                        effects: candidate.decision.effects.clone(),
                        score_components: candidate.decision.score_components.clone(),
                        recipe: candidate.decision.recipe.clone(),
                    });
                    let replace = match best {
                        None => true,
                        Some(current) => {
                            (candidate.decision.score, candidate.priority)
                                > (current.decision.score, current.priority)
                        }
                    };
                    if replace {
                        best = Some(candidate);
                    }
                }
                Err(reason) => {
                    options_out.push(TransitionOption {
                        style: *style,
                        label: style.label().to_owned(),
                        available: false,
                        reason: Some(reason.clone()),
                        score: None,
                        effects: Vec::new(),
                        score_components: Vec::new(),
                        recipe: None,
                    });
                }
            }
        }

        let mut decision = best
            .map(|candidate| candidate.decision.clone())
            .unwrap_or_else(|| fallback.clone());

        if let Some(style) = forced_style {
            match outcomes
                .iter()
                .find(|(candidate_style, _)| *candidate_style == style)
            {
                Some((_, Ok(candidate))) => {
                    decision = candidate.decision.clone();
                    decision.reasons.insert(
                        0,
                        format!(
                            "Manual selection: {} (manual selection override)",
                            style.label()
                        ),
                    );
                    if resolved.profile == AutoDjProfile::Smart
                        && let Some(mode) = options.forced_mode
                    {
                        decision.reasons.insert(
                            1,
                            format!(
                                "Manual mode override: {} (style override takes precedence)",
                                mode.label()
                            ),
                        );
                    }
                }
                Some((_, Err(reason))) => {
                    decision
                        .reasons
                        .insert(0, format!("Manual selection unavailable: {reason}"));
                }
                None => {
                    decision.reasons.insert(
                        0,
                        format!(
                            "Manual selection unavailable: {} is not a known style",
                            style.as_key()
                        ),
                    );
                }
            }
        } else if resolved.profile == AutoDjProfile::Smart
            && let Some(mode) = options.forced_mode
        {
            decision.reasons.insert(
                0,
                format!(
                    "Manual mode override: {} (per-handoff override)",
                    mode.label()
                ),
            );
        }

        TransitionPlan {
            decision,
            options: options_out,
            forced_style,
            forced_mode: options.forced_mode,
            effective_mix_mode: resolved.mix_mode,
            mode_source: resolved.mode_source,
        }
    }
}

fn style_supported(profile: AutoDjProfile, style: TransitionStyle) -> Result<(), String> {
    match profile {
        Off if style != TransitionStyle::FadeOutIn => Err("Auto-DJ is off".to_owned()),
        Smooth
            if !matches!(
                style,
                TransitionStyle::FadeOutIn
                    | TransitionStyle::BeatAlignedFade
                    | TransitionStyle::CrossfadeBarAligned
            ) =>
        {
            Err("Requires Smart Auto-DJ".to_owned())
        }
        _ => Ok(()),
    }
}

fn deterministic_riser_seed(outgoing: &TrackAnalysis, incoming: &TrackAnalysis, salt: u32) -> u32 {
    let value = outgoing.fingerprint() ^ incoming.fingerprint().rotate_left(17) ^ u64::from(salt);
    let seed = (value ^ (value >> 32)) as u32;
    if seed == 0 { RISER_DEFAULT_SEED } else { seed }
}

fn finalize_candidate(
    candidate: &mut Candidate,
    style: TransitionStyle,
    resolved: &Resolved,
    outgoing: &TrackAnalysis,
    incoming: &TrackAnalysis,
    history: &TransitionHistory,
) {
    let decision = &mut candidate.decision;
    decision.effective_mix_mode = resolved.mix_mode;
    decision.mode_source = resolved.mode_source;
    decision.effects = decision
        .effects
        .iter()
        .map(TransitionEffect::sanitized)
        .collect();

    if decision.score_components.is_empty() {
        let base = decision.score;
        decision.score_components.push(ScoreComponent {
            name: "base_score".to_owned(),
            delta: base,
        });
    }

    let smart = resolved.profile == AutoDjProfile::Smart;
    if smart && resolved.mix_mode == AutoDjMixMode::Bold {
        let mut bonus = 0_i32;
        let recipe;
        match style {
            TransitionStyle::FadeOutIn => {
                recipe = "balanced_fade_out_in".to_owned();
            }
            TransitionStyle::BeatAlignedFade => {
                if !decision
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, TransitionEffect::Saturation { .. }))
                {
                    decision.effects.push(TransitionEffect::Saturation {
                        drive_db: 3.0,
                        mix: 0.15,
                        oversample: false,
                    });
                }
                bonus = 3;
                recipe = "bold_beat_aligned_saturation".to_owned();
            }
            TransitionStyle::CrossfadeBarAligned => {
                if !decision
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, TransitionEffect::Saturation { .. }))
                {
                    decision.effects.push(TransitionEffect::Saturation {
                        drive_db: 3.0,
                        mix: 0.12,
                        oversample: false,
                    });
                }
                bonus = 2;
                recipe = "bold_crossfade_lift".to_owned();
            }
            TransitionStyle::BassSwapCrossfade => {
                if !decision
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, TransitionEffect::Saturation { .. }))
                {
                    decision.effects.push(TransitionEffect::Saturation {
                        drive_db: 4.5,
                        mix: 0.25,
                        oversample: true,
                    });
                }
                bonus = BOLD_IMPACT_BONUS;
                recipe = "bold_bass_swap_saturation".to_owned();
            }
            TransitionStyle::FilterSweepCrossfade => {
                let mut converted = Vec::with_capacity(decision.effects.len() + 1);
                let mut has_resonant = false;
                for effect in decision.effects.drain(..) {
                    match effect {
                        TransitionEffect::FilterSweep {
                            low_pass_start_hz,
                            low_pass_end_hz,
                        } => {
                            has_resonant = true;
                            converted.push(TransitionEffect::ResonantFilterSweep {
                                low_pass_start_hz,
                                low_pass_end_hz,
                                resonance_q: 2.5,
                            });
                        }
                        other => converted.push(other),
                    }
                }
                if !has_resonant {
                    converted.push(TransitionEffect::ResonantFilterSweep {
                        low_pass_start_hz: FILTER_SWEEP_START_HZ,
                        low_pass_end_hz: FILTER_SWEEP_END_HZ,
                        resonance_q: 2.5,
                    });
                }
                converted.push(TransitionEffect::Riser {
                    duration_secs: decision.overlap_secs.clamp(0.1, 8.0) as f32,
                    start_hz: 180.0,
                    end_hz: 5_000.0,
                    gain_db: -12.0,
                    seed: deterministic_riser_seed(outgoing, incoming, 0x23_01),
                });
                decision.effects = converted;
                bonus = BOLD_IMPACT_BONUS + 2;
                recipe = "bold_resonant_filter_riser".to_owned();
            }
            TransitionStyle::DownbeatCut => {
                if !decision
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, TransitionEffect::Saturation { .. }))
                {
                    decision.effects.push(TransitionEffect::Saturation {
                        drive_db: 4.0,
                        mix: 0.2,
                        oversample: true,
                    });
                }
                decision.effects.push(TransitionEffect::Riser {
                    duration_secs: (decision.outgoing_end_secs - decision.outgoing_start_secs)
                        .clamp(0.1, 8.0) as f32,
                    start_hz: 300.0,
                    end_hz: 6_000.0,
                    gain_db: -14.0,
                    seed: deterministic_riser_seed(outgoing, incoming, 0x23_02),
                });
                bonus = BOLD_IMPACT_BONUS;
                recipe = "bold_downbeat_cut_saturation_riser".to_owned();
            }
            TransitionStyle::LongBlend => {
                if !decision
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, TransitionEffect::Reverb { .. }))
                {
                    decision.effects.push(TransitionEffect::Reverb {
                        room_size: 0.6,
                        damping: 0.45,
                        wet_mix: 0.2,
                        tail_secs: 2.0,
                    });
                }
                bonus = 4;
                recipe = "bold_long_blend_reverb".to_owned();
            }
            TransitionStyle::EchoOut => {
                let echo_params = decision.effects.iter().find_map(|effect| match effect {
                    TransitionEffect::EchoOut {
                        delay_secs,
                        feedback,
                        wet_mix,
                    } => Some((*delay_secs, *feedback, *wet_mix)),
                    _ => None,
                });
                if let Some((delay_secs, feedback, _)) = echo_params {
                    decision.effects.push(TransitionEffect::Delay {
                        delay_secs,
                        feedback: (feedback + 0.1).clamp(0.0, DELAY_MAX_FEEDBACK),
                        wet_mix: 0.28,
                        ping_pong: true,
                        damping_hz: 6_000.0,
                    });
                    decision.effects.push(TransitionEffect::Reverb {
                        room_size: 0.52,
                        damping: 0.4,
                        wet_mix: 0.2,
                        tail_secs: 1.2,
                    });
                }
                bonus = BOLD_IMPACT_BONUS;
                recipe = "bold_echo_delay_reverb".to_owned();
            }
            TransitionStyle::ReverbBlend => {
                if !decision
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, TransitionEffect::Delay { .. }))
                {
                    decision.effects.push(TransitionEffect::Delay {
                        delay_secs: 0.3,
                        feedback: 0.42,
                        wet_mix: 0.22,
                        ping_pong: true,
                        damping_hz: 6_500.0,
                    });
                }
                bonus = BOLD_IMPACT_BONUS + 2;
                recipe = "bold_reverb_blend_delay".to_owned();
            }
            TransitionStyle::RiserBuild => {
                if !decision
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, TransitionEffect::Saturation { .. }))
                {
                    decision.effects.push(TransitionEffect::Saturation {
                        drive_db: 5.0,
                        mix: 0.22,
                        oversample: true,
                    });
                }
                bonus = BOLD_IMPACT_BONUS + 4;
                recipe = "bold_riser_build_saturation".to_owned();
            }
        }
        if bonus > 0 {
            decision.score = decision.score.saturating_add(bonus);
            decision.score_components.push(ScoreComponent {
                name: "bold_impact".to_owned(),
                delta: bonus,
            });
        }
        decision.recipe = Some(recipe);
    } else {
        decision.recipe = Some(format!(
            "{}_{}",
            if smart {
                resolved.mix_mode.as_key()
            } else {
                resolved.profile_label()
            },
            style.as_key()
        ));
    }

    // Deterministic novelty/diversity penalty from the bounded recent history.
    let style_repeats = history
        .recent_styles
        .iter()
        .filter(|recent| **recent == style)
        .count() as i32;
    let recipe_repeats = decision
        .recipe
        .as_ref()
        .is_some_and(|recipe| history.recent_recipes.iter().any(|recent| recent == recipe));
    let penalty = style_repeats.saturating_mul(HISTORY_STYLE_PENALTY)
        + if recipe_repeats {
            HISTORY_RECIPE_PENALTY
        } else {
            0
        };
    if penalty > 0 {
        let previous = decision.score;
        decision.score = (previous - penalty).max(0);
        let applied = previous - decision.score;
        decision.score_components.push(ScoreComponent {
            name: "history_novelty".to_owned(),
            delta: -applied,
        });
    }

    // Keep explainability concise but complete: mode, recipe, effects and score breakdown.
    let mode_note = if smart {
        format!(
            "mix mode {} (source {})",
            resolved.mix_mode.label(),
            resolved.mode_source.as_key()
        )
    } else {
        format!(
            "mix mode Balanced ignored by {} profile (source {})",
            resolved.profile_label(),
            resolved.mode_source.as_key()
        )
    };
    let effects_text = if decision.effects.is_empty() {
        "none".to_owned()
    } else {
        decision
            .effects
            .iter()
            .map(TransitionEffect::summary)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let recipe = decision.recipe.as_deref().unwrap_or("none");
    decision.reasons.push(format!(
        "{mode_note}; recipe {recipe}; effects: {effects_text}"
    ));
    let components_text = decision
        .score_components
        .iter()
        .map(|component| {
            let name = component.name.as_str();
            let delta = component.delta;
            format!("{name}={delta:+}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    decision.reasons.push(format!(
        "score breakdown: {components_text} (total {})",
        decision.score
    ));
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

/// Smart cue-driven early outro cut limit: `min(90 s, 50% of outgoing duration)`.
#[must_use]
pub fn smart_outro_cut_limit(duration_secs: f64) -> f64 {
    SMART_MAX_OUTRO_CUT_SECS.min(valid_duration(duration_secs) * SMART_MAX_OUTRO_CUT_FRACTION)
}

/// Smart minimum played duration before an outgoing handoff:
/// `min(duration, max(90 s, 55% of duration))`.
#[must_use]
pub fn smart_min_played_duration(duration_secs: f64) -> f64 {
    let duration = valid_duration(duration_secs);
    if duration <= 0.0 {
        return 0.0;
    }
    SMART_MIN_PLAYED_FLOOR_SECS
        .max(duration * SMART_MIN_PLAYED_FRACTION)
        .min(duration)
}

fn future_min_handoff(base_min: f64, future_floor: Option<f64>, pre_handoff_lead: f64) -> f64 {
    match future_floor {
        Some(floor) => base_min.max(floor + pre_handoff_lead.max(0.0)),
        None => base_min,
    }
}

fn effective_incoming_start(incoming: &TrackAnalysis, resolved: &Resolved) -> (f64, String) {
    if !resolved.intro_cut_enabled {
        return (
            0.0,
            "intro cut disabled; incoming starts at 0.00s".to_owned(),
        );
    }
    let duration = valid_duration(incoming.duration_secs);
    let max_cut = SMART_MAX_INTRO_CUT_SECS.min(duration * SMART_MAX_INTRO_CUT_FRACTION);
    if let Some(cue) = incoming.intro_cue
        && cue.time_secs.is_finite()
        && cue.time_secs > 0.0
        && cue.time_secs <= max_cut + EPSILON
        && cue.confidence.is_finite()
        && cue.confidence >= resolved.min_intro_confidence - EPSILON
    {
        let quantized = usable_grid(incoming, 0.0).is_some_and(|grid| {
            valid_downbeats(grid, duration).iter().any(|(_, downbeat)| {
                (downbeat - cue.time_secs).abs() <= CUE_QUANTIZATION_TOLERANCE_SECS + EPSILON
            })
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
    future_floor: Option<f64>,
) -> TransitionDecision {
    let fade_out = resolved.fade_out.min(duration_out);
    let normal_start = (duration_out - fade_out).max(0.0);
    // When planning from a live position after the normal fade start, fade from the future
    // floor to the track end instead of scheduling a past/mid-fade window.
    let outgoing_start = match future_floor {
        Some(floor) if floor > normal_start => floor.min(duration_out),
        _ => normal_start,
    };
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
        effective_mix_mode: AutoDjMixMode::Balanced,
        mode_source: MixModeSource::Default,
        recipe: None,
        score_components: Vec::new(),
    }
}

fn bpm_candidates(primary: f64, alternates: &[f64]) -> Vec<f64> {
    let mut values = Vec::new();
    if !primary.is_finite() || primary <= 0.0 {
        return values;
    }
    let mut push = |candidate: f64| {
        if candidate.is_finite()
            && (30.0..=260.0).contains(&candidate)
            && !values
                .iter()
                .any(|existing: &f64| (existing - candidate).abs() < 0.01)
        {
            values.push(candidate);
        }
    };
    push(primary);
    for alternate in alternates {
        push(*alternate);
    }
    push(primary / 2.0);
    push(primary * 2.0);
    values
}

fn best_bpm_pair(
    out_bpm: f64,
    out_alternates: &[f64],
    in_bpm: f64,
    in_alternates: &[f64],
) -> Option<BpmMatch> {
    let out_candidates = bpm_candidates(out_bpm, out_alternates);
    let in_candidates = bpm_candidates(in_bpm, in_alternates);
    if out_candidates.is_empty() || in_candidates.is_empty() {
        return None;
    }
    let mut best: Option<(f64, u8, BpmMatch)> = None;
    for &out_candidate in &out_candidates {
        for &in_candidate in &in_candidates {
            let diff_pct = (out_candidate - in_candidate).abs() / out_candidate * 100.0;
            if !diff_pct.is_finite() {
                continue;
            }
            let shifts = u8::from((out_candidate - out_bpm).abs() > 0.01)
                + u8::from((in_candidate - in_bpm).abs() > 0.01);
            let half_double = shifts > 0;
            let replace = match &best {
                None => true,
                Some((best_diff, best_shifts, _)) => {
                    // Octave equivalents (e.g. 142.9->150 vs 71.4->75) have almost identical
                    // relative differences; prefer the pair needing the fewest octave shifts
                    // (and at equal shifts the smaller diff) within 0.05 percentage points.
                    if (diff_pct - *best_diff).abs() <= 0.05 {
                        shifts < *best_shifts || (shifts == *best_shifts && diff_pct < *best_diff)
                    } else {
                        diff_pct < *best_diff
                    }
                }
            };
            if replace {
                best = Some((
                    diff_pct,
                    shifts,
                    BpmMatch {
                        out_bpm: out_candidate,
                        effective_in_bpm: in_candidate,
                        diff_pct,
                        half_double,
                    },
                ));
            }
        }
    }
    best.map(|(_, _, matched)| matched)
}

fn match_bpm(
    out_bpm: f64,
    out_alternates: &[f64],
    in_bpm: f64,
    in_alternates: &[f64],
    tolerance_pct: f64,
) -> Option<BpmMatch> {
    let matched = best_bpm_pair(out_bpm, out_alternates, in_bpm, in_alternates)?;
    (matched.diff_pct.is_finite() && matched.diff_pct <= tolerance_pct + EPSILON).then_some(matched)
}

fn bpm_mismatch_reason(
    out_bpm: f64,
    out_alternates: &[f64],
    in_bpm: f64,
    in_alternates: &[f64],
    tolerance_pct: f64,
) -> String {
    let Some(best) = best_bpm_pair(out_bpm, out_alternates, in_bpm, in_alternates) else {
        return format!("invalid BPM values ({out_bpm:.1} -> {in_bpm:.1})");
    };
    if best.half_double {
        format!(
            "BPM {:.1} -> {:.1}: nearest octave-normalized match {:.1} -> {:.1} BPM is {:.2}% off, exceeds {:.2}% tolerance",
            out_bpm, in_bpm, best.out_bpm, best.effective_in_bpm, best.diff_pct, tolerance_pct
        )
    } else {
        format!(
            "BPM {:.1} -> {:.1} BPM ({:.2}% diff) exceeds {:.2}% tolerance (even after half/double normalization)",
            best.out_bpm, best.effective_in_bpm, best.diff_pct, tolerance_pct
        )
    }
}

fn bpm_bonus(diff_pct: f64, tolerance_pct: f64) -> i32 {
    if tolerance_pct <= EPSILON {
        return if diff_pct <= EPSILON { 15 } else { 0 };
    }
    ((1.0 - diff_pct / tolerance_pct).clamp(0.0, 1.0) * 15.0).round() as i32
}

fn drift_secs(overlap_secs: f64, diff_pct: f64) -> f64 {
    overlap_secs * diff_pct / 100.0
}

fn confidence_meets(value: f32, threshold: f64) -> bool {
    value.is_finite() && f64::from(value) >= threshold - EPSILON
}

fn parse_camelot(value: &str) -> Option<(u8, char)> {
    let trimmed = value.trim();
    let mut chars = trimmed.chars();
    let letter = match chars.next_back()? {
        'A' | 'a' => 'A',
        'B' | 'b' => 'B',
        _ => return None,
    };
    let number_text = chars.as_str();
    if number_text.is_empty() {
        return None;
    }
    let number: u8 = number_text.parse().ok()?;
    if (1..=12).contains(&number) {
        Some((number, letter))
    } else {
        None
    }
}

fn camelot_compatible(left: (u8, char), right: (u8, char)) -> bool {
    let (left_number, left_letter) = left;
    let (right_number, right_letter) = right;
    if left_number == right_number {
        return true;
    }
    if left_letter != right_letter {
        return false;
    }
    let diff = left_number.abs_diff(right_number);
    let circular = diff.min(12 - diff);
    circular <= 1
}

fn key_relation(outgoing: &TrackAnalysis, incoming: &TrackAnalysis) -> KeyRelation {
    if !confidence_meets(outgoing.key_confidence, KEY_CONFIDENCE_THRESHOLD)
        || !confidence_meets(incoming.key_confidence, KEY_CONFIDENCE_THRESHOLD)
    {
        return KeyRelation::Unknown;
    }
    let (Some(out_key), Some(in_key)) = (
        outgoing.key_camelot.as_deref(),
        incoming.key_camelot.as_deref(),
    ) else {
        return KeyRelation::Unknown;
    };
    let (Some(parsed_out), Some(parsed_in)) = (parse_camelot(out_key), parse_camelot(in_key))
    else {
        return KeyRelation::Unknown;
    };
    if camelot_compatible(parsed_out, parsed_in) {
        KeyRelation::Compatible {
            outgoing: out_key.to_owned(),
            incoming: in_key.to_owned(),
        }
    } else {
        KeyRelation::Incompatible {
            outgoing: out_key.to_owned(),
            incoming: in_key.to_owned(),
        }
    }
}

fn select_best_downbeat(
    grid: &BeatGrid,
    duration_out: f64,
    allowed_cut: f64,
    overlap_secs: f64,
    energy_bonus: i32,
    min_time: f64,
) -> Option<DownbeatPick> {
    let max_handoff = duration_out - overlap_secs;
    if max_handoff < -EPSILON {
        return None;
    }
    let max_handoff = max_handoff.max(0.0);
    let downbeats = valid_downbeats(grid, max_handoff);
    let confidence_bonus = (grid.confidence.clamp(0.0, 1.0) * 10.0).round() as i32;
    let mut best: Option<DownbeatPick> = None;
    for (index, time) in downbeats {
        if time < min_time - EPSILON {
            continue;
        }
        let end = time + overlap_secs;
        let early_cut = duration_out - end;
        if early_cut < -EPSILON {
            continue;
        }
        let early_cut = early_cut.max(0.0);
        if early_cut > allowed_cut + EPSILON {
            continue;
        }
        let phrase_boundary = is_phrase_boundary(index);
        let cut_penalty = if allowed_cut > EPSILON {
            ((early_cut / allowed_cut).clamp(0.0, 1.0) * 10.0).round() as i32
        } else {
            0
        };
        let score =
            confidence_bonus + if phrase_boundary { 12 } else { 0 } + energy_bonus - cut_penalty;
        let candidate = DownbeatPick {
            time,
            early_cut,
            phrase_boundary,
            score,
        };
        let replace = match &best {
            None => true,
            Some(current) => {
                candidate.score > current.score
                    || (candidate.score == current.score
                        && candidate.early_cut < current.early_cut - EPSILON)
            }
        };
        if replace {
            best = Some(candidate);
        }
    }
    best
}

#[derive(Clone, Copy, Debug)]
struct OutroCueWindow {
    time_secs: f64,
    tolerance_secs: f64,
}

fn select_cue_aligned_downbeat(
    grid: &BeatGrid,
    duration_out: f64,
    allowed_cut: f64,
    overlap_secs: f64,
    energy_bonus: i32,
    min_time: f64,
    cue_window: OutroCueWindow,
) -> Option<DownbeatPick> {
    let cue_time = cue_window.time_secs;
    let tolerance_secs = cue_window.tolerance_secs;
    let max_handoff = duration_out - overlap_secs;
    if max_handoff < -EPSILON {
        return None;
    }
    let max_handoff = max_handoff.max(0.0);
    let downbeats = valid_downbeats(grid, max_handoff);
    let confidence_bonus = (grid.confidence.clamp(0.0, 1.0) * 10.0).round() as i32;
    let mut best: Option<(f64, bool, DownbeatPick)> = None;
    for (index, time) in downbeats {
        if time < min_time - EPSILON {
            continue;
        }
        let end = time + overlap_secs;
        let early_cut = duration_out - end;
        if early_cut < -EPSILON {
            continue;
        }
        let early_cut = early_cut.max(0.0);
        if early_cut > allowed_cut + EPSILON {
            continue;
        }
        let distance = (time - cue_time).abs();
        if distance > tolerance_secs + EPSILON {
            continue;
        }
        let before_or_at = time <= cue_time + EPSILON;
        let phrase_boundary = is_phrase_boundary(index);
        let proximity_penalty = ((distance / tolerance_secs).clamp(0.0, 1.0) * 10.0).round() as i32;
        let after_penalty = i32::from(!before_or_at);
        let score = confidence_bonus
            + energy_bonus
            + OUTRO_CUE_ALIGNED_BONUS
            + if phrase_boundary {
                OUTRO_CUE_PHRASE_BONUS
            } else {
                0
            }
            - proximity_penalty
            - after_penalty;
        let candidate = DownbeatPick {
            time,
            early_cut,
            phrase_boundary,
            score,
        };
        let replace = match &best {
            None => true,
            Some((best_distance, best_before_or_at, current)) => {
                let closer = distance < *best_distance - EPSILON;
                let same_distance = (distance - *best_distance).abs() <= EPSILON;
                if closer {
                    true
                } else if same_distance {
                    if before_or_at != *best_before_or_at {
                        before_or_at
                    } else if phrase_boundary != current.phrase_boundary {
                        // Phrase boundaries only break distance ties inside the cue tolerance.
                        phrase_boundary
                    } else {
                        candidate.early_cut < current.early_cut - EPSILON
                    }
                } else {
                    false
                }
            }
        };
        if replace {
            best = Some((distance, before_or_at, candidate));
        }
    }
    best.map(|(_, _, pick)| pick)
}

enum SmartOutroCue {
    Trusted { cue: CuePoint, tolerance_secs: f64 },
    Ignored(String),
}

fn smart_outro_cue(
    outgoing: &TrackAnalysis,
    resolved: &Resolved,
    grid: &BeatGrid,
    duration_out: f64,
) -> SmartOutroCue {
    let Some(cue) = outgoing.outro_cue else {
        return SmartOutroCue::Ignored("missing".to_owned());
    };
    if !cue.time_secs.is_finite() || cue.time_secs <= 0.0 || cue.time_secs > duration_out + EPSILON
    {
        return SmartOutroCue::Ignored(format!("invalid time {:.2}s", cue.time_secs));
    }
    if !cue.confidence.is_finite() || cue.confidence < resolved.min_intro_confidence - EPSILON {
        return SmartOutroCue::Ignored(format!(
            "low confidence {:.2} < {:.2}",
            cue.confidence, resolved.min_intro_confidence
        ));
    }
    let quantized = valid_downbeats(grid, duration_out)
        .iter()
        .any(|(_, downbeat)| {
            (downbeat - cue.time_secs).abs() <= CUE_QUANTIZATION_TOLERANCE_SECS + EPSILON
        });
    if !quantized {
        return SmartOutroCue::Ignored(format!(
            "not quantized to an outgoing downbeat (tolerance {:.2}s)",
            CUE_QUANTIZATION_TOLERANCE_SECS
        ));
    }
    let bar_secs = 4.0 * 60.0 / grid.bpm;
    let tolerance_secs = bar_secs * OUTRO_CUE_TOLERANCE_BARS;
    if !tolerance_secs.is_finite() || tolerance_secs <= 0.0 {
        return SmartOutroCue::Ignored("invalid outgoing grid tempo".to_owned());
    }
    SmartOutroCue::Trusted {
        cue,
        tolerance_secs,
    }
}

struct SelectedOutroDownbeat {
    pick: DownbeatPick,
    cue_note: Option<String>,
}

fn select_outro_downbeat(
    outgoing: &TrackAnalysis,
    resolved: &Resolved,
    grid: &BeatGrid,
    duration_out: f64,
    overlap_secs: f64,
    energy_bonus: i32,
    min_handoff: f64,
) -> Option<SelectedOutroDownbeat> {
    let legacy_allowed_cut = allowed_outro_cut(resolved, duration_out);
    if resolved.profile != AutoDjProfile::Smart {
        return select_best_downbeat(
            grid,
            duration_out,
            legacy_allowed_cut,
            overlap_secs,
            energy_bonus,
            min_handoff,
        )
        .map(|pick| SelectedOutroDownbeat {
            pick,
            cue_note: None,
        });
    }
    match smart_outro_cue(outgoing, resolved, grid, duration_out) {
        SmartOutroCue::Trusted {
            cue,
            tolerance_secs,
        } => {
            let allowed_cut = smart_outro_cut_limit(duration_out);
            let min_play = smart_min_played_duration(duration_out);
            let cue_min_handoff = min_handoff.max(min_play);
            if let Some(pick) = select_cue_aligned_downbeat(
                grid,
                duration_out,
                allowed_cut,
                overlap_secs,
                energy_bonus,
                cue_min_handoff,
                OutroCueWindow {
                    time_secs: cue.time_secs,
                    tolerance_secs,
                },
            ) {
                let cue_note = format!(
                    "outro cue target {:.2}s (confidence {:.2}, downbeat-quantized; tolerance +/-{:.2}s) -> handoff downbeat {:.2}s (early cut {:.2}s <= {:.2}s, min-play guard {:.2}s)",
                    cue.time_secs,
                    cue.confidence,
                    tolerance_secs,
                    pick.time,
                    pick.early_cut,
                    allowed_cut,
                    min_play
                );
                return Some(SelectedOutroDownbeat {
                    pick,
                    cue_note: Some(cue_note),
                });
            }
            // No downbeat satisfies the cue window + Smart limits/guard/future floor: fall back
            // to the legacy 60 s / 40% limits, still respecting the minimum-play guard.
            select_best_downbeat(
                grid,
                duration_out,
                legacy_allowed_cut,
                overlap_secs,
                energy_bonus,
                cue_min_handoff,
            )
            .map(|pick| {
                let cue_note = format!(
                    "outro cue target {:.2}s (confidence {:.2}) has no valid downbeat within +/-{:.2}s, Smart cut limit {:.2}s and min-play guard {:.2}s; using guarded fallback downbeat at {:.2}s (early cut {:.2}s)",
                    cue.time_secs,
                    cue.confidence,
                    tolerance_secs,
                    allowed_cut,
                    min_play,
                    pick.time,
                    pick.early_cut
                );
                SelectedOutroDownbeat {
                    pick,
                    cue_note: Some(cue_note),
                }
            })
        }
        SmartOutroCue::Ignored(reason) => {
            // Preserve the legacy fallback behavior, but honor the Smart minimum-play guard
            // whenever room exists after the guard. Only short tracks whose guard covers the
            // whole track keep the unguarded legacy selection.
            let guard = smart_min_played_duration(duration_out);
            let guarded_min = min_handoff.max(guard);
            let pick = match select_best_downbeat(
                grid,
                duration_out,
                legacy_allowed_cut,
                overlap_secs,
                energy_bonus,
                guarded_min,
            ) {
                Some(pick) => pick,
                None if guard >= duration_out - EPSILON => select_best_downbeat(
                    grid,
                    duration_out,
                    legacy_allowed_cut,
                    overlap_secs,
                    energy_bonus,
                    min_handoff,
                )?,
                None => return None,
            };
            Some(SelectedOutroDownbeat {
                pick,
                cue_note: Some(format!(
                    "outro cue ignored ({reason}); using fallback downbeat selection at {:.2}s (early cut {:.2}s)",
                    pick.time, pick.early_cut
                )),
            })
        }
    }
}

fn beat_aligned_fade(
    outgoing: &TrackAnalysis,
    resolved: &Resolved,
    duration_out: f64,
    incoming_start: f64,
    cue_reason: &str,
    future_floor: Option<f64>,
) -> Result<Candidate, String> {
    let grid = usable_grid(outgoing, resolved.min_grid_confidence).ok_or_else(|| {
        format!(
            "requires a confident outgoing beat grid (confidence >= {:.2})",
            resolved.min_grid_confidence
        )
    })?;
    let allowed_cut = allowed_outro_cut(resolved, duration_out);
    let outro_energy = clamp01(outgoing.outro_energy);
    let energy_fit = (outro_energy * 5.0).round() as i32;
    let min_handoff = future_min_handoff(EPSILON, future_floor, resolved.fade_out);
    let selected = select_outro_downbeat(
        outgoing,
        resolved,
        grid,
        duration_out,
        0.0,
        energy_fit,
        min_handoff,
    )
    .ok_or_else(|| {
        format!("no outgoing downbeat within allowed early-cut tail {allowed_cut:.2}s")
    })?;
    let pick = selected.pick;

    let outgoing_start = (pick.time - resolved.fade_out).max(0.0);
    let fade_out = pick.time - outgoing_start;
    if fade_out <= EPSILON {
        return Err(format!(
            "outgoing downbeat at {:.2}s leaves no fade-out time",
            pick.time
        ));
    }

    let mut reasons = vec![format!(
        "beat-aligned fade: outgoing fades out over {:.2}s ending on downbeat {:.2}s (tail cut {:.2}s)",
        fade_out, pick.time, pick.early_cut
    )];
    if pick.phrase_boundary {
        reasons.push("outgoing downbeat is a phrase boundary".to_owned());
    }
    if let Some(note) = selected.cue_note {
        reasons.push(note);
    }
    reasons.push(format!("outro energy {:.2}", outro_energy));
    reasons.push(cue_reason.to_owned());
    let score = (38 + pick.score).max(0);

    Ok(Candidate {
        decision: TransitionDecision {
            style: TransitionStyle::BeatAlignedFade,
            outgoing_start_secs: outgoing_start,
            outgoing_end_secs: pick.time,
            incoming_play_at_secs: pick.time,
            incoming_start_secs: incoming_start,
            overlap_secs: 0.0,
            fade_in_secs: resolved.fade_in,
            fade_out_secs: fade_out,
            crossfade_bars: None,
            effects: Vec::new(),
            score,
            reasons,
            effective_mix_mode: AutoDjMixMode::Balanced,
            mode_source: MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        },
        priority: 1,
    })
}

struct CrossfadeContext {
    handoff: f64,
    early_cut: f64,
    phrase_boundary: bool,
    cue_note: Option<String>,
    crossfade_secs: f64,
    bars: u8,
    average_confidence: f64,
    incoming_start: f64,
    cue_reason: String,
    bpm_reason: String,
    key_relation: KeyRelation,
    both_vocal: bool,
    outgoing_vocal: f64,
    incoming_vocal: f64,
    vocal_threshold: f64,
    outro_energy: f64,
    intro_energy: f64,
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
        future_floor: Option<f64>,
    ) -> Result<Self, String> {
        let out_grid = usable_grid(outgoing, resolved.min_grid_confidence).ok_or_else(|| {
            format!(
                "requires a confident outgoing beat grid (confidence >= {:.2})",
                resolved.min_grid_confidence
            )
        })?;
        let in_grid = usable_grid(incoming, resolved.min_grid_confidence).ok_or_else(|| {
            format!(
                "requires a confident incoming beat grid (confidence >= {:.2})",
                resolved.min_grid_confidence
            )
        })?;
        let matched = match_bpm(
            out_grid.bpm,
            &outgoing.bpm_alternates,
            in_grid.bpm,
            &incoming.bpm_alternates,
            resolved.tolerance_pct,
        )
        .ok_or_else(|| {
            bpm_mismatch_reason(
                out_grid.bpm,
                &outgoing.bpm_alternates,
                in_grid.bpm,
                &incoming.bpm_alternates,
                resolved.tolerance_pct,
            )
        })?;

        let bars = resolved.bars;
        let raw_crossfade_secs = f64::from(bars) * 4.0 * 60.0 / matched.out_bpm;
        if !raw_crossfade_secs.is_finite() || raw_crossfade_secs <= 0.0 {
            return Err(format!(
                "invalid crossfade duration for {:.1} BPM",
                matched.out_bpm
            ));
        }
        let crossfade_secs = raw_crossfade_secs.clamp(MIN_CROSSFADE_SECS, MAX_CROSSFADE_SECS);
        let drift = drift_secs(crossfade_secs, matched.diff_pct);
        if drift > resolved.max_bpm_drift_secs + EPSILON {
            return Err(format!(
                "BPM drift {:.3}s over {:.2}s overlap exceeds {:.2}s limit (effective BPM diff {:.2}%)",
                drift, crossfade_secs, resolved.max_bpm_drift_secs, matched.diff_pct
            ));
        }

        let allowed_cut = allowed_outro_cut(resolved, duration_out);
        let outro_energy = clamp01(outgoing.outro_energy);
        let intro_energy = clamp01(incoming.intro_energy);
        let energy_fit = (((outro_energy + intro_energy) / 2.0) * 4.0).round() as i32;
        let min_handoff = future_min_handoff(0.0, future_floor, 0.0);
        let selected = select_outro_downbeat(
            outgoing,
            resolved,
            out_grid,
            duration_out,
            crossfade_secs,
            energy_fit,
            min_handoff,
        )
        .ok_or_else(|| {
            format!(
                "no outgoing downbeat fits {:.2}s overlap within allowed early-cut tail {:.2}s",
                crossfade_secs, allowed_cut
            )
        })?;
        let pick = selected.pick;

        let key_relation = key_relation(outgoing, incoming);
        let outgoing_vocal = clamp01(outgoing.vocal_score);
        let incoming_vocal = clamp01(incoming.vocal_score);
        let vocal_threshold = resolved.vocal_overlap_threshold;
        let both_vocal = outgoing_vocal >= vocal_threshold && incoming_vocal >= vocal_threshold;
        let average_confidence =
            (out_grid.confidence.clamp(0.0, 1.0) + in_grid.confidence.clamp(0.0, 1.0)) / 2.0;
        let base_score = 45
            + bpm_bonus(matched.diff_pct, resolved.tolerance_pct)
            + pick.score
            + key_relation.score_adjust();

        let bpm_reason = if matched.half_double {
            format!(
                "BPM {:.1} -> {:.1} (half/double octave-normalized {:.1} -> {:.1} BPM; effective diff {:.2}% <= {:.2}% tolerance; drift {:.3}s <= {:.2}s); crossfade {:.2}s over {} bar(s)",
                out_grid.bpm,
                in_grid.bpm,
                matched.out_bpm,
                matched.effective_in_bpm,
                matched.diff_pct,
                resolved.tolerance_pct,
                drift,
                resolved.max_bpm_drift_secs,
                crossfade_secs,
                bars
            )
        } else {
            format!(
                "BPM {:.1} -> {:.1} ({:.2}% diff <= {:.2}% tolerance; drift {:.3}s <= {:.2}s); crossfade {:.2}s over {} bar(s)",
                out_grid.bpm,
                in_grid.bpm,
                matched.diff_pct,
                resolved.tolerance_pct,
                drift,
                resolved.max_bpm_drift_secs,
                crossfade_secs,
                bars
            )
        };

        Ok(Self {
            handoff: pick.time,
            early_cut: pick.early_cut,
            phrase_boundary: pick.phrase_boundary,
            cue_note: selected.cue_note,
            crossfade_secs,
            bars,
            average_confidence,
            incoming_start,
            cue_reason: cue_reason.to_owned(),
            bpm_reason,
            key_relation,
            both_vocal,
            outgoing_vocal,
            incoming_vocal,
            vocal_threshold,
            outro_energy,
            intro_energy,
            base_score,
        })
    }

    fn base_reasons(&self) -> Vec<String> {
        let mut reasons = vec![
            self.bpm_reason.clone(),
            format!(
                "handoff downbeat at {:.2}s; overlap ends at {:.2}s (early cut {:.2}s); average grid confidence {:.2}",
                self.handoff,
                self.handoff + self.crossfade_secs,
                self.early_cut,
                self.average_confidence
            ),
        ];
        if self.phrase_boundary {
            reasons.push("outgoing handoff is a phrase boundary".to_owned());
        }
        if let Some(note) = &self.cue_note {
            reasons.push(note.clone());
        }
        if let Some(note) = self.key_relation.reason() {
            reasons.push(note);
        }
        if self.both_vocal {
            reasons.push(format!(
                "both tracks vocal-heavy ({:.2}, {:.2} >= {:.2}); overlap limited to {} bar(s) <= 2",
                self.outgoing_vocal,
                self.incoming_vocal,
                self.vocal_threshold,
                self.bars
            ));
        }
        reasons.push(format!(
            "outro energy {:.2}, intro energy {:.2}",
            self.outro_energy, self.intro_energy
        ));
        reasons.push(self.cue_reason.clone());
        reasons
    }

    fn check_overlap_gates(&self, label: &str) -> Result<(), String> {
        if self.both_vocal && self.bars > 2 {
            return Err(format!(
                "both tracks vocal-heavy ({:.2}, {:.2} >= {:.2}); {} over {} bar(s) exceeds 2-bar vocal overlap limit",
                self.outgoing_vocal, self.incoming_vocal, self.vocal_threshold, label, self.bars
            ));
        }
        if let KeyRelation::Incompatible { outgoing, incoming } = &self.key_relation
            && self.bars > 4
        {
            return Err(format!(
                "key clash: {outgoing} vs {incoming}; {label} over {} bar(s) exceeds 4-bar overlap limit",
                self.bars
            ));
        }
        Ok(())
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
            score: (self.base_score + extra_score).max(0),
            reasons,
            effective_mix_mode: AutoDjMixMode::Balanced,
            mode_source: MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        }
    }

    fn plain(&self) -> Result<Candidate, String> {
        self.check_overlap_gates("crossfade")?;
        Ok(Candidate {
            decision: self.decision(
                TransitionStyle::CrossfadeBarAligned,
                Vec::new(),
                0,
                &["equal-power crossfade".to_owned()],
            ),
            priority: 2,
        })
    }

    fn bass_swap(
        &self,
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
    ) -> Result<Candidate, String> {
        self.check_overlap_gates("bass-swap crossfade")?;
        let outgoing_bass = clamp01(outgoing.low_band_energy);
        let incoming_bass = clamp01(incoming.low_band_energy);
        if outgoing_bass < LOW_BAND_THRESHOLD || incoming_bass < LOW_BAND_THRESHOLD {
            return Err(format!(
                "requires bass on both tracks (outgoing {:.2}, incoming {:.2}, threshold {:.2})",
                outgoing_bass, incoming_bass, LOW_BAND_THRESHOLD
            ));
        }
        let average_bass = (outgoing_bass + incoming_bass) / 2.0;
        let extra_score = 2 + (average_bass * 12.0).round() as i32;
        Ok(Candidate {
            decision: self.decision(
                TransitionStyle::BassSwapCrossfade,
                vec![TransitionEffect::BassSwap {
                    low_shelf_hz: BASS_SWAP_LOW_SHELF_HZ,
                    cut_db: BASS_SWAP_CUT_DB,
                    swap_at_fraction: BASS_SWAP_AT_FRACTION,
                }],
                extra_score,
                &[format!(
                    "bass detected on both tracks ({outgoing_bass:.2}, {incoming_bass:.2}); low-shelf {BASS_SWAP_LOW_SHELF_HZ:.0} Hz {BASS_SWAP_CUT_DB:.0} dB swap at midpoint"
                )],
            ),
            priority: 5,
        })
    }

    fn filter_sweep(&self, outgoing: &TrackAnalysis) -> Result<Candidate, String> {
        self.check_overlap_gates("filter fade")?;
        let outro_energy = clamp01(outgoing.outro_energy);
        if outro_energy < ENERGETIC_OUTRO_THRESHOLD {
            return Err(format!(
                "requires energetic outgoing outro ({:.2} < {:.2})",
                outro_energy, ENERGETIC_OUTRO_THRESHOLD
            ));
        }
        let extra_score = 2 + (outro_energy * 6.0).round() as i32;
        Ok(Candidate {
            decision: self.decision(
                TransitionStyle::FilterSweepCrossfade,
                vec![
                    TransitionEffect::FilterSweep {
                        low_pass_start_hz: FILTER_SWEEP_START_HZ,
                        low_pass_end_hz: FILTER_SWEEP_END_HZ,
                    },
                    TransitionEffect::HighPassIn {
                        high_pass_start_hz: HIGH_PASS_IN_START_HZ,
                        high_pass_end_hz: HIGH_PASS_IN_END_HZ,
                    },
                ],
                extra_score,
                &[
                    format!(
                        "energetic outro ({outro_energy:.2} >= {ENERGETIC_OUTRO_THRESHOLD:.2}) allows filter fade"
                    ),
                    format!(
                        "outgoing low-pass sweep {FILTER_SWEEP_START_HZ} -> {FILTER_SWEEP_END_HZ} Hz; incoming high-pass {HIGH_PASS_IN_START_HZ} -> {HIGH_PASS_IN_END_HZ} Hz"
                    ),
                ],
            ),
            priority: 3,
        })
    }

    fn reverb_blend(&self, _resolved: &Resolved) -> Result<Candidate, String> {
        self.check_overlap_gates("reverb blend")?;
        let extra_score = 4;
        Ok(Candidate {
            decision: self.decision(
                TransitionStyle::ReverbBlend,
                vec![TransitionEffect::Reverb {
                    room_size: 0.55,
                    damping: 0.4,
                    wet_mix: 0.28,
                    tail_secs: 1.5,
                }],
                extra_score,
                &["reverb blend: equal-power crossfade with deterministic reverb send".to_owned()],
            ),
            priority: 8,
        })
    }

    fn riser_build(
        &self,
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        _resolved: &Resolved,
    ) -> Result<Candidate, String> {
        self.check_overlap_gates("riser build")?;
        let outro_energy = clamp01(outgoing.outro_energy);
        let intro_energy = clamp01(incoming.intro_energy);
        if outro_energy < ENERGETIC_OUTRO_THRESHOLD {
            return Err(format!(
                "requires energetic outgoing outro ({:.2} < {:.2})",
                outro_energy, ENERGETIC_OUTRO_THRESHOLD
            ));
        }
        if intro_energy < ENERGETIC_INTRO_THRESHOLD {
            return Err(format!(
                "requires energetic incoming intro ({:.2} < {:.2})",
                intro_energy, ENERGETIC_INTRO_THRESHOLD
            ));
        }
        if self.both_vocal {
            return Err(format!(
                "both tracks vocal-heavy ({:.2}, {:.2} >= {:.2}); riser build disallowed",
                self.outgoing_vocal, self.incoming_vocal, self.vocal_threshold
            ));
        }
        let duration_secs = self.crossfade_secs.clamp(0.1, 8.0) as f32;
        Ok(Candidate {
            decision: self.decision(
                TransitionStyle::RiserBuild,
                vec![
                    TransitionEffect::Riser {
                        duration_secs,
                        start_hz: 200.0,
                        end_hz: 6_000.0,
                        gain_db: -11.0,
                        seed: deterministic_riser_seed(outgoing, incoming, 0x23_10),
                    },
                    TransitionEffect::HighPassIn {
                        high_pass_start_hz: HIGH_PASS_IN_START_HZ,
                        high_pass_end_hz: HIGH_PASS_IN_END_HZ,
                    },
                ],
                1,
                &[
                    format!(
                        "energetic outro ({outro_energy:.2}) and intro ({intro_energy:.2}) allow riser build"
                    ),
                    format!(
                        "riser sweep {:.1}s + incoming high-pass build",
                        duration_secs
                    ),
                ],
            ),
            priority: 9,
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
    future_floor: Option<f64>,
) -> Result<Candidate, String> {
    let out_grid = usable_grid(outgoing, resolved.min_grid_confidence).ok_or_else(|| {
        format!(
            "requires a confident outgoing beat grid (confidence >= {:.2})",
            resolved.min_grid_confidence
        )
    })?;
    let outro_energy = clamp01(outgoing.outro_energy);
    let intro_energy = clamp01(incoming.intro_energy);
    if outro_energy < ENERGETIC_OUTRO_THRESHOLD {
        return Err(format!(
            "requires energetic outgoing outro ({:.2} < {:.2})",
            outro_energy, ENERGETIC_OUTRO_THRESHOLD
        ));
    }
    if intro_energy < ENERGETIC_INTRO_THRESHOLD {
        return Err(format!(
            "requires energetic incoming intro ({:.2} < {:.2})",
            intro_energy, ENERGETIC_INTRO_THRESHOLD
        ));
    }

    let allowed_cut = allowed_outro_cut(resolved, duration_out);
    let energy_fit = (outro_energy * 5.0).round() as i32 + (intro_energy * 5.0).round() as i32;
    let min_handoff = future_min_handoff(EPSILON, future_floor, DOWNBEAT_CUT_FADE_OUT_SECS);
    let selected = select_outro_downbeat(
        outgoing,
        resolved,
        out_grid,
        duration_out,
        0.0,
        energy_fit,
        min_handoff,
    )
    .ok_or_else(|| {
        format!("no outgoing downbeat within allowed early-cut tail {allowed_cut:.2}s")
    })?;
    let pick = selected.pick;

    let outgoing_start = (pick.time - DOWNBEAT_CUT_FADE_OUT_SECS).max(0.0);
    let fade_out = pick.time - outgoing_start;
    if fade_out <= EPSILON {
        return Err(format!(
            "outgoing downbeat at {:.2}s leaves no fade-out time",
            pick.time
        ));
    }

    let mut reasons = vec![format!(
        "downbeat cut: {:.2}s fade-out ending on downbeat {:.2}s (tail cut {:.2}s)",
        fade_out, pick.time, pick.early_cut
    )];
    if pick.phrase_boundary {
        reasons.push("outgoing downbeat is a phrase boundary".to_owned());
    }
    if let Some(note) = selected.cue_note {
        reasons.push(note);
    }
    reasons.push(format!(
        "energetic outro {:.2} and intro {:.2}",
        outro_energy, intro_energy
    ));
    reasons.push(cue_reason.to_owned());
    let score = (46 + pick.score).max(0);

    Ok(Candidate {
        decision: TransitionDecision {
            style: TransitionStyle::DownbeatCut,
            outgoing_start_secs: outgoing_start,
            outgoing_end_secs: pick.time,
            incoming_play_at_secs: pick.time,
            incoming_start_secs: incoming_start,
            overlap_secs: 0.0,
            fade_in_secs: DOWNBEAT_CUT_FADE_IN_SECS,
            fade_out_secs: fade_out,
            crossfade_bars: None,
            effects: Vec::new(),
            score,
            reasons,
            effective_mix_mode: AutoDjMixMode::Balanced,
            mode_source: MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        },
        priority: 4,
    })
}

fn echo_out(
    outgoing: &TrackAnalysis,
    resolved: &Resolved,
    duration_out: f64,
    incoming_start: f64,
    cue_reason: &str,
    future_floor: Option<f64>,
) -> Result<Candidate, String> {
    let grid = usable_grid(outgoing, resolved.min_grid_confidence).ok_or_else(|| {
        format!(
            "requires a confident outgoing beat grid (confidence >= {:.2})",
            resolved.min_grid_confidence
        )
    })?;
    let bpm = grid.bpm;
    let delay_secs =
        (ECHO_DELAY_BEATS * 60.0 / bpm).clamp(ECHO_DELAY_MIN_SECS, ECHO_DELAY_MAX_SECS);
    let overlap_secs =
        (ECHO_OVERLAP_BEATS * 60.0 / bpm).clamp(ECHO_OVERLAP_MIN_SECS, ECHO_OVERLAP_MAX_SECS);
    if !delay_secs.is_finite() || !overlap_secs.is_finite() {
        return Err("invalid outgoing BPM for echo out".to_owned());
    }

    let allowed_cut = allowed_outro_cut(resolved, duration_out);
    let outro_energy = clamp01(outgoing.outro_energy);
    let energy_fit = (outro_energy * 8.0).round() as i32;
    let min_handoff = future_min_handoff(EPSILON, future_floor, 0.0);
    let selected = select_outro_downbeat(
        outgoing,
        resolved,
        grid,
        duration_out,
        overlap_secs,
        energy_fit,
        min_handoff,
    )
    .ok_or_else(|| {
        format!(
            "no outgoing downbeat fits echo-out overlap {:.2}s within allowed early-cut tail {:.2}s",
            overlap_secs, allowed_cut
        )
    })?;
    let pick = selected.pick;

    let mut reasons = vec![
        format!(
            "echo out: outgoing delay {:.2}s (one beat at {:.1} BPM), feedback {:.2}, wet mix {:.2}",
            delay_secs, bpm, ECHO_FEEDBACK, ECHO_WET_MIX
        ),
        format!(
            "handoff on outgoing downbeat {:.2}s; incoming plays there; overlap {:.2}s (two beats clamped {:.1}..{:.1}s), outgoing fade covers overlap",
            pick.time, overlap_secs, ECHO_OVERLAP_MIN_SECS, ECHO_OVERLAP_MAX_SECS
        ),
    ];
    if pick.phrase_boundary {
        reasons.push("outgoing handoff is a phrase boundary".to_owned());
    }
    if let Some(note) = selected.cue_note {
        reasons.push(note);
    }
    reasons.push(format!(
        "outro energy {:.2}; key/BPM compatibility not required for echo out",
        outro_energy
    ));
    reasons.push(cue_reason.to_owned());
    let score = (42 + pick.score).max(0);

    Ok(Candidate {
        decision: TransitionDecision {
            style: TransitionStyle::EchoOut,
            outgoing_start_secs: pick.time,
            outgoing_end_secs: pick.time + overlap_secs,
            incoming_play_at_secs: pick.time,
            incoming_start_secs: incoming_start,
            overlap_secs,
            fade_in_secs: overlap_secs,
            fade_out_secs: overlap_secs,
            crossfade_bars: None,
            effects: vec![TransitionEffect::EchoOut {
                delay_secs: delay_secs as f32,
                feedback: ECHO_FEEDBACK,
                wet_mix: ECHO_WET_MIX,
            }],
            score,
            reasons,
            effective_mix_mode: AutoDjMixMode::Balanced,
            mode_source: MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        },
        priority: 7,
    })
}

fn long_blend(
    outgoing: &TrackAnalysis,
    incoming: &TrackAnalysis,
    resolved: &Resolved,
    duration_out: f64,
    incoming_start: f64,
    cue_reason: &str,
    future_floor: Option<f64>,
) -> Result<Candidate, String> {
    let out_grid = usable_grid(outgoing, resolved.min_grid_confidence).ok_or_else(|| {
        format!(
            "requires a confident outgoing beat grid (confidence >= {:.2})",
            resolved.min_grid_confidence
        )
    })?;
    let in_grid = usable_grid(incoming, resolved.min_grid_confidence).ok_or_else(|| {
        format!(
            "requires a confident incoming beat grid (confidence >= {:.2})",
            resolved.min_grid_confidence
        )
    })?;
    let matched = match_bpm(
        out_grid.bpm,
        &outgoing.bpm_alternates,
        in_grid.bpm,
        &incoming.bpm_alternates,
        resolved.tolerance_pct,
    )
    .ok_or_else(|| {
        bpm_mismatch_reason(
            out_grid.bpm,
            &outgoing.bpm_alternates,
            in_grid.bpm,
            &incoming.bpm_alternates,
            resolved.tolerance_pct,
        )
    })?;

    let key_relation = key_relation(outgoing, incoming);
    if let KeyRelation::Incompatible {
        outgoing: out_key,
        incoming: in_key,
    } = &key_relation
    {
        return Err(format!(
            "key clash: {out_key} vs {in_key}; long blend disallowed"
        ));
    }

    let outgoing_vocal = clamp01(outgoing.vocal_score);
    let incoming_vocal = clamp01(incoming.vocal_score);
    let vocal_threshold = resolved.vocal_overlap_threshold;
    if outgoing_vocal >= vocal_threshold && incoming_vocal >= vocal_threshold {
        return Err(format!(
            "both tracks vocal-heavy ({:.2}, {:.2} >= {:.2}); long blend disallowed",
            outgoing_vocal, incoming_vocal, vocal_threshold
        ));
    }

    let allowed_cut = allowed_outro_cut(resolved, duration_out);
    let outro_energy = clamp01(outgoing.outro_energy);
    let intro_energy = clamp01(incoming.intro_energy);
    let average_confidence =
        (out_grid.confidence.clamp(0.0, 1.0) + in_grid.confidence.clamp(0.0, 1.0)) / 2.0;
    let bpm_bonus_score = bpm_bonus(matched.diff_pct, resolved.tolerance_pct);
    let energy_fit = (((outro_energy + intro_energy) / 2.0) * 8.0).round() as i32;

    let mut any_cap_fit = false;
    let mut any_drift_fit = false;
    let mut any_downbeat_fit = false;
    let mut min_drift = f64::INFINITY;
    let mut best: Option<(Candidate, u8)> = None;

    for bars in LONG_BLEND_BARS {
        let overlap_secs = f64::from(bars) * 4.0 * 60.0 / matched.out_bpm;
        if !overlap_secs.is_finite() || overlap_secs <= 0.0 {
            continue;
        }
        if overlap_secs > LONG_BLEND_MAX_OVERLAP_SECS + EPSILON {
            continue;
        }
        any_cap_fit = true;
        let drift = drift_secs(overlap_secs, matched.diff_pct);
        min_drift = min_drift.min(drift);
        if drift > resolved.max_bpm_drift_secs + EPSILON {
            continue;
        }
        any_drift_fit = true;
        let min_handoff = future_min_handoff(0.0, future_floor, 0.0);
        let Some(selected) = select_outro_downbeat(
            outgoing,
            resolved,
            out_grid,
            duration_out,
            overlap_secs,
            energy_fit,
            min_handoff,
        ) else {
            continue;
        };
        any_downbeat_fit = true;
        let pick = selected.pick;

        let bars_bonus = if bars >= 16 { 4 } else { 2 };
        let score =
            (49 + bpm_bonus_score + pick.score + key_relation.score_adjust() + bars_bonus).max(0);
        let mut reasons = vec![format!(
            "long blend: equal-power overlap {:.2}s over {} bar(s) (no DSP effects)",
            overlap_secs, bars
        )];
        if matched.half_double {
            reasons.push(format!(
                "BPM {:.1} -> {:.1} (half/double octave-normalized {:.1} -> {:.1} BPM; effective diff {:.2}% <= {:.2}% tolerance; drift {:.3}s <= {:.2}s)",
                out_grid.bpm,
                in_grid.bpm,
                matched.out_bpm,
                matched.effective_in_bpm,
                matched.diff_pct,
                resolved.tolerance_pct,
                drift,
                resolved.max_bpm_drift_secs
            ));
        } else {
            reasons.push(format!(
                "BPM {:.1} -> {:.1} ({:.2}% diff <= {:.2}% tolerance; drift {:.3}s <= {:.2}s)",
                out_grid.bpm,
                in_grid.bpm,
                matched.diff_pct,
                resolved.tolerance_pct,
                drift,
                resolved.max_bpm_drift_secs
            ));
        }
        reasons.push(format!(
            "handoff downbeat at {:.2}s; overlap ends {:.2}s (early cut {:.2}s <= {:.2}s); average grid confidence {:.2}",
            pick.time,
            pick.time + overlap_secs,
            pick.early_cut,
            allowed_cut,
            average_confidence
        ));
        if pick.phrase_boundary {
            reasons.push("outgoing handoff is a phrase boundary".to_owned());
        }
        if let Some(note) = selected.cue_note {
            reasons.push(note);
        }
        if let Some(note) = key_relation.reason() {
            reasons.push(note);
        }
        reasons.push(format!(
            "outro energy {:.2}, intro energy {:.2}",
            outro_energy, intro_energy
        ));
        reasons.push(cue_reason.to_owned());

        let decision = TransitionDecision {
            style: TransitionStyle::LongBlend,
            outgoing_start_secs: pick.time,
            outgoing_end_secs: pick.time + overlap_secs,
            incoming_play_at_secs: pick.time,
            incoming_start_secs: incoming_start,
            overlap_secs,
            fade_in_secs: overlap_secs,
            fade_out_secs: overlap_secs,
            crossfade_bars: Some(bars),
            effects: Vec::new(),
            score,
            reasons,
            effective_mix_mode: AutoDjMixMode::Balanced,
            mode_source: MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        };
        let replace = match &best {
            None => true,
            Some((current, current_bars)) => {
                decision.score > current.decision.score
                    || (decision.score == current.decision.score && bars > *current_bars)
            }
        };
        if replace {
            best = Some((
                Candidate {
                    decision,
                    priority: 6,
                },
                bars,
            ));
        }
    }

    match best {
        Some((candidate, _)) => Ok(candidate),
        None => {
            if !any_cap_fit {
                Err(format!(
                    "long blend (8 or 16 bars) exceeds {:.1}s overlap cap at {:.1} BPM",
                    LONG_BLEND_MAX_OVERLAP_SECS, matched.out_bpm
                ))
            } else if !any_drift_fit {
                let shortest_drift = if min_drift.is_finite() {
                    min_drift
                } else {
                    0.0
                };
                Err(format!(
                    "BPM drift {:.3}s for the shortest feasible blend exceeds {:.2}s limit (effective BPM diff {:.2}%)",
                    shortest_drift, resolved.max_bpm_drift_secs, matched.diff_pct
                ))
            } else if !any_downbeat_fit {
                Err(format!(
                    "no outgoing downbeat fits long blend within allowed early-cut tail {:.2}s",
                    allowed_cut
                ))
            } else {
                Err("long blend is not feasible for these tracks".to_owned())
            }
        }
    }
}

/// Deterministic cache key for one planned transition.
///
/// Includes both track identities/content digests, both analysis fingerprints, analysis/model
/// versions, resolved settings, mix mode/overrides and the planner algorithm version.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PlanCacheKey {
    /// Stable outgoing track identity (provider/source or local id).
    pub outgoing_track_key: String,
    /// Stable incoming track identity.
    pub incoming_track_key: String,
    /// Outgoing file/content digest (for example sha256 or mtime/size token).
    pub outgoing_content_digest: String,
    /// Incoming file/content digest.
    pub incoming_content_digest: String,
    /// Outgoing file size in bytes (0 when unknown).
    pub outgoing_file_size: u64,
    /// Incoming file size in bytes (0 when unknown).
    pub incoming_file_size: u64,
    /// Deterministic fingerprint of the outgoing analysis affecting planning.
    pub outgoing_analysis: u64,
    /// Deterministic fingerprint of the incoming analysis affecting planning.
    pub incoming_analysis: u64,
    /// Analysis sidecar schema version.
    pub analysis_version: u32,
    /// Analysis models/version tag.
    pub models_version: String,
    /// Fingerprint of the resolved Auto-DJ settings/profile/mode.
    pub settings_fingerprint: u64,
    /// Resolved Auto-DJ profile.
    pub profile: AutoDjProfile,
    /// Effective mix mode used for planning.
    pub effective_mix_mode: AutoDjMixMode,
    /// Forced per-handoff style, if any.
    pub forced_style: Option<TransitionStyle>,
    /// Forced per-handoff mode, if any.
    pub forced_mode: Option<AutoDjMixMode>,
    /// Planner algorithm version (`DIRECTOR_ALGORITHM_VERSION`).
    pub director_version: u32,
    /// Cache key schema version.
    pub schema_version: u32,
}

impl PlanCacheKey {
    /// Builds a cache key from track keys, analyses, resolved settings and overrides.
    #[must_use]
    pub fn new(
        outgoing_track_key: impl Into<String>,
        incoming_track_key: impl Into<String>,
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        settings: &AutoDjSettings,
        forced_style: Option<TransitionStyle>,
        forced_mode: Option<AutoDjMixMode>,
    ) -> Self {
        let resolved = Resolved::from_settings(settings).with_forced_mode(forced_mode);
        Self {
            outgoing_track_key: outgoing_track_key.into(),
            incoming_track_key: incoming_track_key.into(),
            outgoing_content_digest: String::new(),
            incoming_content_digest: String::new(),
            outgoing_file_size: 0,
            incoming_file_size: 0,
            outgoing_analysis: outgoing.fingerprint(),
            incoming_analysis: incoming.fingerprint(),
            analysis_version: 2,
            models_version: String::new(),
            settings_fingerprint: settings.fingerprint(),
            profile: settings.profile,
            effective_mix_mode: resolved.mix_mode,
            forced_style,
            forced_mode,
            director_version: DIRECTOR_ALGORITHM_VERSION,
            schema_version: PLAN_CACHE_SCHEMA_VERSION,
        }
    }

    /// Adds caller-supplied content/size identity to the key.
    #[must_use]
    pub fn with_content(
        mut self,
        outgoing_digest: impl Into<String>,
        outgoing_file_size: u64,
        incoming_digest: impl Into<String>,
        incoming_file_size: u64,
    ) -> Self {
        self.outgoing_content_digest = outgoing_digest.into();
        self.incoming_content_digest = incoming_digest.into();
        self.outgoing_file_size = outgoing_file_size;
        self.incoming_file_size = incoming_file_size;
        self
    }

    /// Adds analysis schema/models versions to the key.
    #[must_use]
    pub fn with_analysis_versions(
        mut self,
        analysis_version: u32,
        models_version: impl Into<String>,
    ) -> Self {
        self.analysis_version = analysis_version;
        self.models_version = models_version.into();
        self
    }
}

/// Deterministic bounded LRU cache for transition plans.
#[derive(Debug)]
pub struct PlanCache {
    inner: Mutex<PlanCacheInner>,
    capacity: usize,
}

#[derive(Debug)]
struct PlanCacheInner {
    entries: HashMap<PlanCacheKey, Arc<TransitionPlan>>,
    order: VecDeque<PlanCacheKey>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

/// Snapshot of plan-cache diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlanCacheStats {
    /// Successful cache lookups.
    pub hits: u64,
    /// Failed cache lookups.
    pub misses: u64,
    /// Entries evicted by the bounded LRU.
    pub evictions: u64,
    /// Current number of entries.
    pub entries: usize,
    /// Maximum entries.
    pub capacity: usize,
}

impl Default for PlanCache {
    fn default() -> Self {
        Self::new(PLAN_CACHE_DEFAULT_CAPACITY)
    }
}

impl PlanCache {
    /// Creates a bounded LRU plan cache (capacity is clamped to at least 1).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(PlanCacheInner {
                entries: HashMap::new(),
                order: VecDeque::new(),
                hits: 0,
                misses: 0,
                evictions: 0,
            }),
            capacity: capacity.max(1),
        }
    }

    /// Returns a cached plan and updates LRU order/hit counters.
    pub fn get(&self, key: &PlanCacheKey) -> Option<Arc<TransitionPlan>> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let value = inner.entries.get(key).cloned();
        match value {
            Some(plan) => {
                inner.hits = inner.hits.saturating_add(1);
                if let Some(index) = inner.order.iter().position(|entry| entry == key) {
                    inner.order.remove(index);
                }
                inner.order.push_back(key.clone());
                Some(plan)
            }
            None => {
                inner.misses = inner.misses.saturating_add(1);
                None
            }
        }
    }

    /// Inserts a plan, evicting the least-recently-used entry beyond capacity.
    pub fn insert(&self, key: PlanCacheKey, plan: Arc<TransitionPlan>) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if inner.entries.contains_key(&key) {
            if let Some(index) = inner.order.iter().position(|entry| entry == &key) {
                inner.order.remove(index);
            }
        } else {
            while inner.entries.len() >= self.capacity {
                let Some(oldest) = inner.order.pop_front() else {
                    break;
                };
                if inner.entries.remove(&oldest).is_some() {
                    inner.evictions = inner.evictions.saturating_add(1);
                }
            }
        }
        inner.entries.insert(key.clone(), plan);
        inner.order.push_back(key);
    }

    /// Returns a cached plan or computes and stores it; deterministic hit/miss counters.
    pub fn get_or_insert_with<F>(&self, key: PlanCacheKey, compute: F) -> Arc<TransitionPlan>
    where
        F: FnOnce() -> TransitionPlan,
    {
        if let Some(plan) = self.get(&key) {
            return plan;
        }
        let plan = Arc::new(compute());
        // Store without double-counting the miss recorded by `get`.
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = inner.entries.get(&key) {
            return Arc::clone(existing);
        }
        if inner.entries.contains_key(&key) {
            if let Some(index) = inner.order.iter().position(|entry| entry == &key) {
                inner.order.remove(index);
            }
        } else {
            while inner.entries.len() >= self.capacity {
                let Some(oldest) = inner.order.pop_front() else {
                    break;
                };
                if inner.entries.remove(&oldest).is_some() {
                    inner.evictions = inner.evictions.saturating_add(1);
                }
            }
        }
        inner.entries.insert(key.clone(), Arc::clone(&plan));
        inner.order.push_back(key);
        plan
    }

    /// Plans a pair through the cache (convenience wrapper with track-key + content identity).
    #[allow(clippy::too_many_arguments)]
    pub fn plan_cached(
        &self,
        outgoing_track_key: &str,
        incoming_track_key: &str,
        outgoing: &TrackAnalysis,
        incoming: &TrackAnalysis,
        settings: &AutoDjSettings,
        options: &TransitionPlanOptions,
    ) -> Arc<TransitionPlan> {
        let key = PlanCacheKey::new(
            outgoing_track_key,
            incoming_track_key,
            outgoing,
            incoming,
            settings,
            options.forced_style,
            options.forced_mode,
        );
        self.get_or_insert_with(key, || {
            AutoDjDirector::plan_with_full_options(outgoing, incoming, settings, options)
        })
    }

    /// Clears all entries (for example on queue/seek lifecycle changes).
    pub fn clear(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.entries.clear();
        inner.order.clear();
    }

    /// Number of cached entries.
    #[must_use]
    pub fn len(&self) -> usize {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.entries.len()
    }

    /// Whether the cache is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns a deterministic snapshot of hit/miss/eviction counters.
    #[must_use]
    pub fn stats(&self) -> PlanCacheStats {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        PlanCacheStats {
            hits: inner.hits,
            misses: inner.misses,
            evictions: inner.evictions,
            entries: inner.entries.len(),
            capacity: self.capacity,
        }
    }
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

    fn outgoing() -> TrackAnalysis {
        track(59.0, 120.0, 0.9, 0.8, 0.8, 0.7)
    }

    fn incoming() -> TrackAnalysis {
        track(180.0, 123.0, 0.9, 0.8, 0.5, 0.7)
    }

    fn with_outro_cue(
        mut analysis: TrackAnalysis,
        time_secs: f64,
        confidence: f64,
    ) -> TrackAnalysis {
        analysis.outro_cue = Some(CuePoint {
            time_secs,
            confidence,
        });
        analysis
    }

    fn secrets_like_outgoing(outro_cue: Option<(f64, f64)>) -> TrackAnalysis {
        let mut analysis = track(219.0, 120.0, 0.9, 0.3, 0.35, 0.2);
        if let Some((time_secs, confidence)) = outro_cue {
            analysis = with_outro_cue(analysis, time_secs, confidence);
        }
        analysis
    }

    fn insomnia_like_incoming() -> TrackAnalysis {
        track(191.0, 128.0, 0.9, 0.2, 0.3, 0.2)
    }

    fn option(plan: &TransitionPlan, style: TransitionStyle) -> &TransitionOption {
        plan.options
            .iter()
            .find(|option| option.style == style)
            .expect("option present")
    }

    fn smooth_settings() -> AutoDjSettings {
        AutoDjSettings {
            profile: Smooth,
            ..AutoDjSettings::default()
        }
    }

    #[test]
    fn style_keys_labels_and_round_trip() {
        let expected = [
            (TransitionStyle::FadeOutIn, "fade_out_in", "Fade out/in"),
            (
                TransitionStyle::BeatAlignedFade,
                "beat_aligned_fade",
                "Beat-aligned fade",
            ),
            (
                TransitionStyle::CrossfadeBarAligned,
                "crossfade_bar_aligned",
                "Crossfade",
            ),
            (
                TransitionStyle::BassSwapCrossfade,
                "bass_swap_crossfade",
                "Bass-swap crossfade",
            ),
            (
                TransitionStyle::FilterSweepCrossfade,
                "filter_sweep_crossfade",
                "Filter fade",
            ),
            (TransitionStyle::DownbeatCut, "downbeat_cut", "Downbeat cut"),
            (TransitionStyle::LongBlend, "long_blend", "Long blend"),
            (TransitionStyle::EchoOut, "echo_out", "Echo out"),
            (TransitionStyle::ReverbBlend, "reverb_blend", "Reverb blend"),
            (TransitionStyle::RiserBuild, "riser_build", "Riser build"),
        ];
        assert_eq!(TransitionStyle::ALL.len(), expected.len());
        for (style, key, label) in expected {
            assert_eq!(style.as_key(), key);
            assert_eq!(TransitionStyle::from_key(key), Some(style));
            assert_eq!(style.label(), label);
            let json = serde_json::to_string(&style).expect("serialize style");
            assert_eq!(json, format!("\"{key}\""));
        }
        assert_eq!(TransitionStyle::from_key("unknown"), None);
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
        let decision = AutoDjDirector::plan(&outgoing(), &incoming(), &smooth_settings());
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
        let decision = AutoDjDirector::plan(&outgoing(), &inc, &smooth_settings());
        assert!(matches!(
            decision.style,
            TransitionStyle::BeatAlignedFade | TransitionStyle::FadeOutIn
        ));
        assert_eq!(decision.overlap_secs, 0.0);
        assert!(decision.effects.is_empty());
    }

    #[test]
    fn filter_fade_selected_for_energetic_outro_without_bass() {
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
            [
                TransitionEffect::FilterSweep {
                    low_pass_start_hz: 20_000,
                    low_pass_end_hz: 1_000
                },
                TransitionEffect::HighPassIn {
                    high_pass_start_hz: 1_200,
                    high_pass_end_hz: 20
                }
            ]
        ));
        assert!(
            decision
                .reasons
                .iter()
                .any(|reason| reason.contains("high-pass"))
        );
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
        // The 56.0s downbeat is a phrase boundary and outscores the later 58.0s downbeat.
        assert!((decision.outgoing_end_secs - 56.0).abs() < 1e-9);
        assert!((decision.outgoing_start_secs - 55.4).abs() < 1e-9);
        assert!((decision.incoming_play_at_secs - 56.0).abs() < 1e-9);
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
        let smooth = smooth_settings();
        // 60 BPM, 4 bars => raw 16s, clamped to 6s.
        let out = track(60.0, 60.0, 0.9, 0.2, 0.2, 0.1);
        let inc = track(180.0, 60.0, 0.9, 0.2, 0.2, 0.1);
        let settings = AutoDjSettings {
            crossfade_bars: 4,
            ..smooth.clone()
        };
        let decision = AutoDjDirector::plan(&out, &inc, &settings);
        assert_eq!(decision.style, TransitionStyle::CrossfadeBarAligned);
        assert_eq!(decision.crossfade_bars, Some(4));
        assert!((decision.overlap_secs - 6.0).abs() < 1e-9);

        // 180 BPM, 1 bar => raw 1.33s, clamped to 2s.
        let out = track(60.0, 180.0, 0.9, 0.2, 0.2, 0.1);
        let inc = track(180.0, 180.0, 0.9, 0.2, 0.2, 0.1);
        let decision = AutoDjDirector::plan(&out, &inc, &smooth);
        assert_eq!(decision.style, TransitionStyle::CrossfadeBarAligned);
        assert!((decision.overlap_secs - 2.0).abs() < 1e-9);
    }

    #[test]
    fn bpm_tolerance_is_configurable() {
        let mut inc = incoming();
        inc.grid = Some(make_grid(126.0, 180.0, 0.9)); // 5% faster than 120 BPM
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
            max_bpm_drift_secs: f64::NAN,
            vocal_overlap_threshold: f32::NAN,
            mix_mode: AutoDjMixMode::Balanced,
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
    fn soundcloud_pair_reports_normalized_bpm_and_plans_near_real_end() {
        let mut out = track(251.0, 142.857, 0.9, 0.34, 0.15, 0.7);
        out.bpm_alternates = vec![71.4286];
        let mut inc = track(214.0, 150.0, 0.9, 1.0, 0.82, 0.7);
        inc.bpm_alternates = vec![75.0];
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &AutoDjSettings::default(), None);
        let crossfade = option(&plan, TransitionStyle::CrossfadeBarAligned);
        assert!(!crossfade.available);
        let reason = crossfade.reason.as_deref().unwrap_or("");
        assert!(reason.contains("150.0 BPM"), "reason was {reason}");
        assert!(reason.contains("5.00%"), "reason was {reason}");
        assert!(!reason.contains("47.5"), "reason was {reason}");
        assert!(matches!(
            plan.decision.style,
            TransitionStyle::EchoOut
                | TransitionStyle::BeatAlignedFade
                | TransitionStyle::FadeOutIn
        ));
        if plan.decision.style != TransitionStyle::FadeOutIn {
            assert!(plan.decision.outgoing_start_secs > 180.0);
        }
    }

    #[test]
    fn bpm_matching_uses_octave_alternates_and_reports_normalized_diff() {
        // Outgoing ~142.9 BPM; incoming detected at 75 BPM but also 150 BPM (x2).
        let out = track(60.0, 142.857, 0.9, 0.7, 0.7, 0.4);
        let mut inc = track(60.0, 75.0, 0.9, 0.7, 0.7, 0.4);
        inc.bpm_alternates = vec![150.0];
        let matched = match_bpm(
            out.grid.as_ref().expect("grid").bpm,
            &out.bpm_alternates,
            inc.grid.as_ref().expect("grid").bpm,
            &inc.bpm_alternates,
            4.0,
        );
        assert!(
            matched.is_none(),
            "5% diff is still too large for the strict 4% rule"
        );
        let reason = bpm_mismatch_reason(
            out.grid.as_ref().expect("grid").bpm,
            &out.bpm_alternates,
            inc.grid.as_ref().expect("grid").bpm,
            &inc.bpm_alternates,
            4.0,
        );
        assert!(reason.contains("150.0 BPM"), "reason was {reason}");
        assert!(reason.contains("5.00%"), "reason was {reason}");
        assert!(!reason.contains("47.50%"), "reason was {reason}");
        // Canonicalized incoming (150 primary with 75 alternate) matches if tolerance allows.
        let mut inc_canonical = track(60.0, 150.0, 0.9, 0.7, 0.7, 0.4);
        inc_canonical.bpm_alternates = vec![75.0];
        let matched = match_bpm(
            out.grid.as_ref().expect("grid").bpm,
            &out.bpm_alternates,
            inc_canonical.grid.as_ref().expect("grid").bpm,
            &inc_canonical.bpm_alternates,
            6.0,
        )
        .expect("5% within a relaxed tolerance");
        assert!((matched.diff_pct - 5.0).abs() < 0.1);
        assert!((matched.effective_in_bpm - 150.0).abs() < 1e-6);
        // Matching via alternates also works when canonical forms differ.
        let matched = match_bpm(75.0, &[150.0], 150.0, &[75.0], 4.0).expect("octave match");
        assert!(matched.half_double);
        assert!(
            (matched.effective_in_bpm - 150.0).abs() < 1e-6
                || (matched.out_bpm - 75.0).abs() < 1e-6
        );
    }

    #[test]
    fn invalid_track_duration_falls_back_safely() {
        let out = TrackAnalysis {
            duration_secs: -5.0,
            grid: None,
            intro_cue: None,
            outro_cue: None,
            intro_energy: 0.0,
            outro_energy: 0.0,
            low_band_energy: 0.0,
            vocal_score: 0.0,
            key_camelot: None,
            key_confidence: 0.0,
            bpm_alternates: Vec::new(),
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

    #[test]
    fn new_track_and_settings_fields_default_from_old_json() {
        let track_json = r#"{
            "duration_secs": 180.0,
            "grid": null,
            "intro_cue": null,
            "intro_energy": 0.5,
            "outro_energy": 0.5,
            "low_band_energy": 0.2
        }"#;
        let parsed: TrackAnalysis = serde_json::from_str(track_json).expect("track");
        assert_eq!(parsed.vocal_score, 0.0);
        assert_eq!(parsed.key_camelot, None);
        assert_eq!(parsed.key_confidence, 0.0);
        assert_eq!(parsed.outro_cue, None);

        let settings_json = r#"{
            "profile": "smart",
            "intro_cut_enabled": true,
            "crossfade_bars": 1,
            "bpm_tolerance_pct": 4.0,
            "fade_in_secs": 1.5,
            "fade_out_secs": 2.0,
            "min_grid_confidence": 0.7,
            "min_intro_cue_confidence": 0.8,
            "max_early_cut_secs": 60.0
        }"#;
        let parsed: AutoDjSettings = serde_json::from_str(settings_json).expect("settings");
        assert_eq!(parsed.max_bpm_drift_secs, DEFAULT_MAX_BPM_DRIFT_SECS);
        assert_eq!(
            parsed.vocal_overlap_threshold,
            DEFAULT_VOCAL_OVERLAP_THRESHOLD
        );
        assert_eq!(parsed.mix_mode, AutoDjMixMode::Balanced);
    }

    #[test]
    fn bpm_drift_guard_rejects_long_crossfades_and_long_blends() {
        let out = outgoing();
        let inc = incoming(); // 123 BPM vs 120 BPM => 2.5% diff
        let long_crossfade = AutoDjSettings {
            profile: Smooth,
            crossfade_bars: 4,
            ..AutoDjSettings::default()
        };
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &long_crossfade, None);
        let crossfade = option(&plan, TransitionStyle::CrossfadeBarAligned);
        assert!(!crossfade.available);
        assert_eq!(crossfade.score, None);
        assert!(
            crossfade
                .reason
                .as_deref()
                .expect("reason")
                .contains("BPM drift")
        );

        let short_crossfade = smooth_settings();
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &short_crossfade, None);
        assert!(option(&plan, TransitionStyle::CrossfadeBarAligned).available);

        let smart = AutoDjSettings::default();
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &smart, None);
        let long_blend = option(&plan, TransitionStyle::LongBlend);
        assert!(!long_blend.available);
        assert!(
            long_blend
                .reason
                .as_deref()
                .expect("reason")
                .contains("BPM drift")
        );

        let permissive_drift = AutoDjSettings {
            max_bpm_drift_secs: 1.0,
            ..AutoDjSettings::default()
        };
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &permissive_drift, None);
        let long_blend = option(&plan, TransitionStyle::LongBlend);
        assert!(long_blend.available);
        assert!(long_blend.score.is_some());
    }

    #[test]
    fn half_double_bpm_is_normalized_for_compatibility_and_overlap() {
        let out = track(59.0, 120.0, 0.9, 0.2, 0.2, 0.1);
        let half_time_in = track(180.0, 60.0, 0.9, 0.2, 0.2, 0.1);
        let double_time_in = track(180.0, 240.0, 0.9, 0.2, 0.2, 0.1);
        let settings = smooth_settings();

        for inc in [&half_time_in, &double_time_in] {
            let decision = AutoDjDirector::plan(&out, inc, &settings);
            assert_eq!(decision.style, TransitionStyle::CrossfadeBarAligned);
            assert!(
                (decision.overlap_secs - 2.0).abs() < 1e-9,
                "overlap must use the effective normalized BPM"
            );
            assert!(
                decision
                    .reasons
                    .iter()
                    .any(|reason| reason.contains("half/double"))
            );
        }
    }

    #[test]
    fn best_downbeat_selection_prefers_phrase_boundary_over_last_downbeat() {
        let mut out = track(34.0, 120.0, 0.9, 0.2, 0.2, 0.1);
        out.grid = Some(BeatGrid {
            bpm: 120.0,
            beats: Vec::new(),
            downbeats: (0..=16)
                .map(|index| index as f64 * 2.0)
                .chain(std::iter::once(33.0))
                .collect(),
            confidence: 0.9,
        });
        let inc = track(180.0, 132.0, 0.9, 0.2, 0.2, 0.1);
        let decision = AutoDjDirector::plan(&out, &inc, &smooth_settings());
        assert_eq!(decision.style, TransitionStyle::BeatAlignedFade);
        // 32.0s is a phrase boundary; 33.0s is closer to the end but not a phrase boundary.
        assert!((decision.outgoing_end_secs - 32.0).abs() < 1e-9);
    }

    #[test]
    fn long_track_with_gapped_intro_outro_grids_uses_late_downbeat() {
        let mut out = track(300.0, 120.0, 0.9, 0.2, 0.2, 0.1);
        let mut downbeats: Vec<f64> = (0..=8).map(|index| index as f64 * 2.0).collect();
        downbeats.extend((0..=13).map(|index| 272.0 + index as f64 * 2.0));
        out.grid = Some(BeatGrid {
            bpm: 120.0,
            beats: Vec::new(),
            downbeats,
            confidence: 0.9,
        });
        let inc = track(180.0, 123.0, 0.9, 0.2, 0.2, 0.1);
        let decision = AutoDjDirector::plan(&out, &inc, &smooth_settings());
        assert_eq!(decision.style, TransitionStyle::CrossfadeBarAligned);
        assert!(decision.outgoing_start_secs >= 272.0);
        assert!(decision.outgoing_end_secs <= 300.0 + EPSILON);
        assert!((decision.overlap_secs - 2.0).abs() < 1e-9);
    }

    #[test]
    fn intro_outro_energy_gates_use_actual_energy_fields() {
        let mut out = outgoing();
        out.low_band_energy = 0.1;
        out.outro_energy = 0.2;
        out.intro_energy = 0.95;
        let mut inc = track(180.0, 120.0, 0.9, 0.9, 0.5, 0.1);
        let smart = AutoDjSettings::default();
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &smart, None);
        let filter = option(&plan, TransitionStyle::FilterSweepCrossfade);
        assert!(!filter.available);
        assert!(
            filter
                .reason
                .as_deref()
                .expect("reason")
                .contains("energetic outgoing outro")
        );
        let cut = option(&plan, TransitionStyle::DownbeatCut);
        assert!(!cut.available);
        assert!(
            cut.reason
                .as_deref()
                .expect("reason")
                .contains("outgoing outro")
        );

        out.outro_energy = 0.9;
        inc.intro_energy = 0.2;
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &smart, None);
        assert!(option(&plan, TransitionStyle::FilterSweepCrossfade).available);
        let cut = option(&plan, TransitionStyle::DownbeatCut);
        assert!(!cut.available);
        assert!(
            cut.reason
                .as_deref()
                .expect("reason")
                .contains("incoming intro")
        );

        inc.intro_energy = 0.8;
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &smart, None);
        assert!(option(&plan, TransitionStyle::DownbeatCut).available);
    }

    #[test]
    fn camelot_compatibility_helper_and_key_gate() {
        assert!(camelot_compatible(
            parse_camelot("8A").expect("8A"),
            parse_camelot("8A").expect("8A")
        ));
        assert!(camelot_compatible(
            parse_camelot("8A").expect("8A"),
            parse_camelot("8B").expect("8B")
        ));
        assert!(camelot_compatible(
            parse_camelot("8A").expect("8A"),
            parse_camelot("9A").expect("9A")
        ));
        assert!(camelot_compatible(
            parse_camelot("8A").expect("8A"),
            parse_camelot("7A").expect("7A")
        ));
        assert!(camelot_compatible(
            parse_camelot("12A").expect("12A"),
            parse_camelot("1A").expect("1A")
        ));
        assert!(!camelot_compatible(
            parse_camelot("8A").expect("8A"),
            parse_camelot("9B").expect("9B")
        ));
        assert!(!camelot_compatible(
            parse_camelot("8A").expect("8A"),
            parse_camelot("10A").expect("10A")
        ));
        assert_eq!(parse_camelot("8a"), Some((8, 'A')));
        assert_eq!(parse_camelot("13A"), None);
        assert_eq!(parse_camelot("0B"), None);
        assert_eq!(parse_camelot("8"), None);

        let outgoing = outgoing();
        let mut incoming_clean = track(180.0, 120.0, 0.9, 0.8, 0.5, 0.7);
        let smart = AutoDjSettings::default();
        let clean_plan =
            AutoDjDirector::plan_with_options(&outgoing, &incoming_clean, &smart, None);
        let clean_crossfade_score = option(&clean_plan, TransitionStyle::CrossfadeBarAligned)
            .score
            .expect("available score");

        let mut out_keyed = outgoing.clone();
        out_keyed.key_camelot = Some("8A".to_owned());
        out_keyed.key_confidence = 0.9;
        incoming_clean.key_camelot = Some("9B".to_owned());
        incoming_clean.key_confidence = 0.9;
        let plan = AutoDjDirector::plan_with_options(&out_keyed, &incoming_clean, &smart, None);
        let long_blend = option(&plan, TransitionStyle::LongBlend);
        assert!(!long_blend.available);
        assert!(
            long_blend
                .reason
                .as_deref()
                .expect("reason")
                .contains("key clash")
        );
        let clash_crossfade = option(&plan, TransitionStyle::CrossfadeBarAligned);
        assert!(clash_crossfade.available);
        assert!(
            clash_crossfade.score.expect("score") < clean_crossfade_score,
            "key clash should reduce overlap score"
        );

        incoming_clean.key_camelot = Some("9A".to_owned()); // adjacent same letter
        let plan = AutoDjDirector::plan_with_options(&out_keyed, &incoming_clean, &smart, None);
        assert!(option(&plan, TransitionStyle::LongBlend).available);

        incoming_clean.key_camelot = Some("9B".to_owned());
        incoming_clean.key_confidence = 0.4; // below confidence threshold
        let plan = AutoDjDirector::plan_with_options(&out_keyed, &incoming_clean, &smart, None);
        assert!(option(&plan, TransitionStyle::LongBlend).available);
    }

    #[test]
    fn vocal_gate_rejects_long_blend_and_long_overlaps() {
        let mut out = outgoing();
        out.low_band_energy = 0.7;
        out.outro_energy = 0.9;
        out.vocal_score = 0.8;
        let mut inc = track(180.0, 120.0, 0.9, 0.8, 0.5, 0.7);
        inc.vocal_score = 0.75;

        let short = AutoDjSettings::default();
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &short, None);
        let long_blend = option(&plan, TransitionStyle::LongBlend);
        assert!(!long_blend.available);
        assert!(
            long_blend
                .reason
                .as_deref()
                .expect("reason")
                .contains("vocal")
        );
        assert!(option(&plan, TransitionStyle::CrossfadeBarAligned).available);
        assert!(option(&plan, TransitionStyle::EchoOut).available);

        let long_overlap = AutoDjSettings {
            crossfade_bars: 3,
            ..AutoDjSettings::default()
        };
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &long_overlap, None);
        for style in [
            TransitionStyle::CrossfadeBarAligned,
            TransitionStyle::BassSwapCrossfade,
            TransitionStyle::FilterSweepCrossfade,
        ] {
            let rejected = option(&plan, style);
            assert!(!rejected.available, "{style:?} should be rejected");
            assert!(
                rejected
                    .reason
                    .as_deref()
                    .expect("reason")
                    .contains("vocal")
            );
        }
        assert!(option(&plan, TransitionStyle::EchoOut).available);
        assert!(option(&plan, TransitionStyle::DownbeatCut).available);

        let high_threshold = AutoDjSettings {
            vocal_overlap_threshold: 0.9,
            ..AutoDjSettings::default()
        };
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &high_threshold, None);
        assert!(option(&plan, TransitionStyle::LongBlend).available);
    }

    #[test]
    fn long_blend_available_and_scores_honestly_against_bass_swap() {
        let mut out = track(59.0, 120.0, 0.9, 0.8, 0.8, 0.7);
        out.key_camelot = Some("8A".to_owned());
        out.key_confidence = 0.9;
        let mut inc = track(180.0, 120.0, 0.9, 0.8, 0.5, 0.7);
        inc.key_camelot = Some("9A".to_owned());
        inc.key_confidence = 0.9;

        let plan = AutoDjDirector::plan_with_options(&out, &inc, &AutoDjSettings::default(), None);
        let long_blend = option(&plan, TransitionStyle::LongBlend);
        assert!(long_blend.available);
        assert!(long_blend.score.expect("score") > 0);
        assert!(option(&plan, TransitionStyle::BassSwapCrossfade).available);
        assert_eq!(plan.decision.style, TransitionStyle::LongBlend);
        assert!(matches!(plan.decision.crossfade_bars, Some(8 | 16)));
        assert!(plan.decision.overlap_secs > 2.0);
        assert!(plan.decision.effects.is_empty());
        assert!(
            plan.decision
                .reasons
                .iter()
                .any(|reason| reason.contains("long blend"))
        );

        // Very strong bass on both tracks makes the bass swap win instead.
        out.low_band_energy = 0.95;
        inc.low_band_energy = 0.95;
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::BassSwapCrossfade);
    }

    #[test]
    fn echo_out_overlaps_with_echo_effect_without_incoming_grid_or_key_bpm() {
        let mut out = outgoing();
        out.outro_energy = 0.8;
        let mut inc = incoming();
        inc.grid = None;
        inc.intro_energy = 0.2;
        inc.key_camelot = Some("8A".to_owned());
        inc.key_confidence = 0.9;
        out.key_camelot = Some("9B".to_owned());
        out.key_confidence = 0.9;

        let plan = AutoDjDirector::plan_with_options(&out, &inc, &AutoDjSettings::default(), None);
        let echo = option(&plan, TransitionStyle::EchoOut);
        assert!(echo.available);
        assert_eq!(plan.decision.style, TransitionStyle::EchoOut);
        assert!((plan.decision.overlap_secs - 1.0).abs() < 1e-9);
        assert!((plan.decision.fade_in_secs - 1.0).abs() < 1e-9);
        assert!((plan.decision.fade_out_secs - 1.0).abs() < 1e-9);
        assert!(
            (plan.decision.outgoing_end_secs - plan.decision.outgoing_start_secs - 1.0).abs()
                < 1e-9
        );
        assert!(
            (plan.decision.incoming_play_at_secs - plan.decision.outgoing_start_secs).abs() < 1e-9
        );
        assert!(plan.decision.crossfade_bars.is_none());
        assert!(matches!(
            plan.decision.effects.as_slice(),
            [TransitionEffect::EchoOut {
                delay_secs,
                feedback: 0.35,
                wet_mix: 0.45
            }] if (*delay_secs - 0.5).abs() < 1e-6
        ));
        assert!(plan.decision.score > 0);
        assert!(
            plan.decision
                .reasons
                .iter()
                .any(|reason| reason.contains("echo out"))
        );
        assert!(
            plan.decision
                .reasons
                .iter()
                .any(|reason| reason.contains("downbeat"))
        );

        // Incompatible BPM and key clash do not disable echo out on a usable outgoing grid.
        inc.grid = Some(make_grid(132.0, 180.0, 0.9));
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &AutoDjSettings::default(), None);
        assert!(option(&plan, TransitionStyle::EchoOut).available);
    }

    #[test]
    fn plan_options_cover_all_styles_and_respect_profiles() {
        let smart_plan = AutoDjDirector::plan_with_options(
            &outgoing(),
            &incoming(),
            &AutoDjSettings::default(),
            None,
        );
        assert_eq!(smart_plan.options.len(), TransitionStyle::ALL.len());
        for (index, style) in TransitionStyle::ALL.into_iter().enumerate() {
            let entry = &smart_plan.options[index];
            assert_eq!(entry.style, style);
            assert_eq!(entry.label, style.label());
            if entry.available {
                assert!(entry.score.is_some());
                assert!(entry.reason.as_deref().is_some_and(|r| !r.is_empty()));
            } else {
                assert!(entry.score.is_none());
                assert!(entry.reason.as_deref().is_some_and(|r| !r.is_empty()));
            }
        }

        let smooth_plan =
            AutoDjDirector::plan_with_options(&outgoing(), &incoming(), &smooth_settings(), None);
        for style in [
            TransitionStyle::BassSwapCrossfade,
            TransitionStyle::FilterSweepCrossfade,
            TransitionStyle::DownbeatCut,
            TransitionStyle::LongBlend,
            TransitionStyle::EchoOut,
        ] {
            let entry = option(&smooth_plan, style);
            assert!(!entry.available);
            assert_eq!(entry.score, None);
            assert_eq!(entry.reason.as_deref(), Some("Requires Smart Auto-DJ"));
        }

        let off_plan = AutoDjDirector::plan_with_options(
            &outgoing(),
            &incoming(),
            &AutoDjSettings {
                profile: Off,
                ..AutoDjSettings::default()
            },
            None,
        );
        for entry in &off_plan.options {
            if entry.style == TransitionStyle::FadeOutIn {
                assert!(entry.available);
                assert_eq!(entry.score, Some(0));
            } else {
                assert!(!entry.available);
                assert_eq!(entry.score, None);
                assert_eq!(entry.reason.as_deref(), Some("Auto-DJ is off"));
            }
        }
    }

    #[test]
    fn forced_style_selection_and_unavailable_fallback() {
        let smart = AutoDjSettings::default();
        let unforced = AutoDjDirector::plan_with_options(&outgoing(), &incoming(), &smart, None);

        // Available forced style overrides the normal best (BassSwap here).
        let forced_echo = AutoDjDirector::plan_with_options(
            &outgoing(),
            &incoming(),
            &smart,
            Some(TransitionStyle::EchoOut),
        );
        assert_eq!(forced_echo.forced_style, Some(TransitionStyle::EchoOut));
        assert_eq!(forced_echo.decision.style, TransitionStyle::EchoOut);
        assert!(
            forced_echo.decision.reasons[0]
                .to_lowercase()
                .contains("manual selection")
        );
        assert_eq!(forced_echo.options, unforced.options);

        // Unavailable forced style in Off falls back to FadeOutIn with an explanatory prefix.
        let off = AutoDjSettings {
            profile: Off,
            ..AutoDjSettings::default()
        };
        let off_forced = AutoDjDirector::plan_with_options(
            &outgoing(),
            &incoming(),
            &off,
            Some(TransitionStyle::LongBlend),
        );
        assert_eq!(off_forced.forced_style, Some(TransitionStyle::LongBlend));
        assert_eq!(off_forced.decision.style, TransitionStyle::FadeOutIn);
        assert!(off_forced.decision.reasons[0].starts_with("Manual selection unavailable:"));
        assert!(off_forced.decision.reasons[0].contains("Auto-DJ is off"));

        // Unavailable forced style in Smooth reports the profile restriction.
        let smooth_forced = AutoDjDirector::plan_with_options(
            &outgoing(),
            &incoming(),
            &smooth_settings(),
            Some(TransitionStyle::LongBlend),
        );
        assert_eq!(smooth_forced.forced_style, Some(TransitionStyle::LongBlend));
        assert_eq!(
            smooth_forced.decision.style,
            TransitionStyle::CrossfadeBarAligned
        );
        assert!(smooth_forced.decision.reasons[0].starts_with("Manual selection unavailable:"));
        assert!(smooth_forced.decision.reasons[0].contains("Requires Smart Auto-DJ"));

        // Unavailable forced style in Smart falls back to the best available candidate.
        let mut inc_no_grid = incoming();
        inc_no_grid.grid = None;
        let smart_unavailable_forced = AutoDjDirector::plan_with_options(
            &outgoing(),
            &inc_no_grid,
            &smart,
            Some(TransitionStyle::LongBlend),
        );
        assert_eq!(
            smart_unavailable_forced.forced_style,
            Some(TransitionStyle::LongBlend)
        );
        assert_ne!(
            smart_unavailable_forced.decision.style,
            TransitionStyle::LongBlend
        );
        assert!(
            smart_unavailable_forced.decision.reasons[0]
                .starts_with("Manual selection unavailable:")
        );
        assert!(smart_unavailable_forced.decision.reasons[0].contains("incoming beat grid"));
    }

    #[test]
    fn plan_and_new_effects_round_trip_as_json() {
        let mut out = outgoing();
        out.low_band_energy = 0.1;
        out.outro_energy = 0.9;
        let mut inc = incoming();
        inc.low_band_energy = 0.1;
        inc.intro_energy = 0.2;
        let plan = AutoDjDirector::plan_with_options(
            &out,
            &inc,
            &AutoDjSettings::default(),
            Some(TransitionStyle::FilterSweepCrossfade),
        );
        assert_eq!(plan.decision.style, TransitionStyle::FilterSweepCrossfade);
        let json = serde_json::to_string(&plan).expect("serialize plan");
        assert!(json.contains("high_pass_in"));
        let back: TransitionPlan = serde_json::from_str(&json).expect("deserialize plan");
        assert_eq!(back, plan);
    }

    #[test]
    fn smart_limits_and_minimum_play_guard_resolution() {
        assert_eq!(SMART_MAX_OUTRO_CUT_SECS, 90.0);
        assert_eq!(SMART_MAX_OUTRO_CUT_FRACTION, 0.50);
        assert_eq!(SMART_MAX_INTRO_CUT_SECS, 60.0);
        assert_eq!(SMART_MAX_INTRO_CUT_FRACTION, 0.40);
        assert_eq!(SMART_MIN_PLAYED_FLOOR_SECS, 90.0);
        assert_eq!(SMART_MIN_PLAYED_FRACTION, 0.55);

        assert!((smart_outro_cut_limit(219.0) - 90.0).abs() < 1e-9);
        assert!((smart_outro_cut_limit(100.0) - 50.0).abs() < 1e-9);
        assert_eq!(smart_outro_cut_limit(f64::NAN), 0.0);
        assert_eq!(smart_outro_cut_limit(-10.0), 0.0);

        assert!((smart_min_played_duration(219.0) - 120.45).abs() < 1e-9);
        assert!((smart_min_played_duration(160.0) - 90.0).abs() < 1e-9);
        assert!((smart_min_played_duration(100.0) - 90.0).abs() < 1e-9);
        assert!((smart_min_played_duration(59.0) - 59.0).abs() < 1e-9);
        assert_eq!(smart_min_played_duration(f64::INFINITY), 0.0);
        assert_eq!(smart_min_played_duration(-5.0), 0.0);
    }

    #[test]
    fn smart_echo_out_aligns_to_outro_cue_before_legacy_limit() {
        let out = secrets_like_outgoing(Some((148.0, 0.92)));
        let inc = insomnia_like_incoming();
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &AutoDjSettings::default(), None);
        let decision = &plan.decision;
        assert_eq!(decision.style, TransitionStyle::EchoOut);
        assert_eq!(plan.forced_style, None);
        assert!((decision.outgoing_start_secs - 148.0).abs() < 1e-9);
        assert!((decision.outgoing_end_secs - 149.0).abs() < 1e-9);
        assert!((decision.incoming_play_at_secs - 148.0).abs() < 1e-9);
        assert!((decision.overlap_secs - 1.0).abs() < 1e-9);
        assert!(decision.outgoing_start_secs < 159.0);
        assert!(decision.outgoing_start_secs < 219.0 - 60.0);
        assert!(decision.reasons.iter().any(|reason| {
            reason.contains("outro cue target 148.00s")
                && reason.contains("handoff downbeat 148.00s")
                && reason.contains("min-play guard 120.45s")
        }));
        assert!(matches!(
            decision.effects.as_slice(),
            [TransitionEffect::EchoOut {
                delay_secs,
                feedback: 0.35,
                wet_mix: 0.45
            }] if (*delay_secs - 0.5).abs() < 1e-6
        ));
        let echo_option = option(&plan, TransitionStyle::EchoOut);
        assert!(echo_option.available);
        assert!(
            echo_option
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains("outro cue target"))
        );
    }

    #[test]
    fn smart_outro_cue_alignment_applies_to_downbeat_anchored_styles() {
        let out = with_outro_cue(track(219.0, 120.0, 0.9, 0.8, 0.8, 0.7), 148.0, 0.95);
        let mut inc = track(191.0, 120.0, 0.9, 0.8, 0.5, 0.7);
        inc.intro_cue = Some(CuePoint {
            time_secs: 8.0,
            confidence: 0.95,
        });
        let settings = AutoDjSettings {
            max_bpm_drift_secs: 1.0,
            ..AutoDjSettings::default()
        };
        for style in [
            TransitionStyle::BeatAlignedFade,
            TransitionStyle::CrossfadeBarAligned,
            TransitionStyle::BassSwapCrossfade,
            TransitionStyle::FilterSweepCrossfade,
            TransitionStyle::DownbeatCut,
            TransitionStyle::EchoOut,
            TransitionStyle::LongBlend,
        ] {
            let plan = AutoDjDirector::plan_with_options(&out, &inc, &settings, Some(style));
            assert_eq!(plan.decision.style, style, "{style:?} should be available");
            let handoff = match style {
                TransitionStyle::BeatAlignedFade | TransitionStyle::DownbeatCut => {
                    plan.decision.outgoing_end_secs
                }
                _ => plan.decision.incoming_play_at_secs,
            };
            assert!(
                (handoff - 148.0).abs() < 1e-9,
                "{style:?} handoff was {handoff}"
            );
            assert!(
                plan.decision
                    .reasons
                    .iter()
                    .any(|reason| reason.contains("outro cue target 148.00s")),
                "{style:?} reasons missing cue: {:?}",
                plan.decision.reasons
            );
            assert!((plan.decision.incoming_start_secs - 8.0).abs() < 1e-9);
        }
    }

    #[test]
    fn smart_phrase_boundary_late_downbeat_loses_to_cue_aligned_handoff() {
        let out_no_cue = secrets_like_outgoing(None);
        let out_with_cue = secrets_like_outgoing(Some((146.0, 0.95)));
        let inc = insomnia_like_incoming();

        let smooth_no_cue = AutoDjDirector::plan(&out_no_cue, &inc, &smooth_settings());
        let smooth_with_cue = AutoDjDirector::plan(&out_with_cue, &inc, &smooth_settings());
        assert_eq!(smooth_with_cue, smooth_no_cue);
        assert!(smooth_with_cue.outgoing_start_secs > 159.0);

        let smart_with_cue = AutoDjDirector::plan(&out_with_cue, &inc, &AutoDjSettings::default());
        assert_eq!(smart_with_cue.style, TransitionStyle::EchoOut);
        assert!((smart_with_cue.outgoing_start_secs - 146.0).abs() < 1e-9);
        assert!(smart_with_cue.outgoing_start_secs < smooth_with_cue.outgoing_start_secs);
        assert!(
            smart_with_cue
                .reasons
                .iter()
                .any(|reason| reason.contains("outro cue target 146.00s"))
        );
    }

    #[test]
    fn smart_minimum_play_guard_rejects_earlier_cue_downbeat() {
        let out = with_outro_cue(track(160.0, 120.0, 0.9, 0.3, 0.35, 0.2), 88.0, 0.95);
        let inc = insomnia_like_incoming();
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        let guard = smart_min_played_duration(160.0);
        assert!((guard - 90.0).abs() < 1e-9);
        assert!(
            decision.outgoing_start_secs >= guard - EPSILON,
            "handoff {} before guard {guard}",
            decision.outgoing_start_secs
        );
        assert!((decision.outgoing_start_secs - 90.0).abs() < 1e-9);
        assert_ne!(decision.outgoing_start_secs, 88.0);
        assert!(
            decision
                .reasons
                .iter()
                .any(|reason| reason.contains("min-play guard 90.00s"))
        );
    }

    #[test]
    fn smart_missing_cue_guard_rejects_pre_guard_cut_when_room_exists() {
        let mut out = track(140.0, 120.0, 0.9, 0.8, 0.8, 0.7);
        out.grid = Some(BeatGrid {
            bpm: 120.0,
            beats: Vec::new(),
            downbeats: vec![0.0, 2.0, 4.0, 8.0, 80.0, 84.0, 86.0, 88.0],
            confidence: 0.9,
        });
        let inc = incoming();
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::FadeOutIn);
        assert!(decision.outgoing_start_secs >= smart_min_played_duration(140.0) - EPSILON);
    }

    #[test]
    fn smart_short_track_with_trusted_cue_and_no_guard_room_has_no_outro_cut() {
        let out = with_outro_cue(track(59.0, 120.0, 0.9, 0.8, 0.8, 0.7), 40.0, 0.95);
        let inc = incoming();
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::FadeOutIn);
        assert!((decision.outgoing_end_secs - 59.0).abs() < 1e-9);
        assert!((decision.incoming_play_at_secs - 59.0).abs() < 1e-9);
        assert_eq!(decision.overlap_secs, 0.0);
    }

    #[test]
    fn smart_missing_low_confidence_nonquantized_and_invalid_cues_fall_back() {
        let inc = insomnia_like_incoming();
        let baseline = AutoDjDirector::plan(
            &secrets_like_outgoing(None),
            &inc,
            &AutoDjSettings::default(),
        );
        assert!(baseline.outgoing_start_secs > 159.0);

        let invalid_cues = [
            secrets_like_outgoing(Some((148.0, 0.5))),
            secrets_like_outgoing(Some((148.3, 0.95))),
            secrets_like_outgoing(Some((f64::NAN, 0.95))),
            secrets_like_outgoing(Some((-5.0, 0.95))),
            secrets_like_outgoing(Some((300.0, 0.95))),
        ];
        for out in invalid_cues {
            let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
            assert_eq!(decision.style, baseline.style);
            assert!((decision.outgoing_start_secs - baseline.outgoing_start_secs).abs() < 1e-9);
            assert!((decision.outgoing_end_secs - baseline.outgoing_end_secs).abs() < 1e-9);
            assert_eq!(decision.score, baseline.score);
            assert!(decision.outgoing_start_secs > 159.0);
            assert!(
                decision
                    .reasons
                    .iter()
                    .any(|reason| reason.contains("outro cue ignored")),
                "reasons were {:?}",
                decision.reasons
            );
        }

        // Low-confidence outgoing grid disables beat/downbeat styles and falls back to timed fade.
        let mut low_grid = secrets_like_outgoing(Some((148.0, 0.95)));
        low_grid.grid.as_mut().expect("grid").confidence = 0.2;
        let decision = AutoDjDirector::plan(&low_grid, &inc, &AutoDjSettings::default());
        assert_eq!(decision.style, TransitionStyle::FadeOutIn);
    }

    #[test]
    fn smooth_and_off_ignore_smart_outro_cue_and_stay_unchanged() {
        let out_no_cue = secrets_like_outgoing(None);
        let out_with_cue = secrets_like_outgoing(Some((148.0, 0.95)));
        let inc = insomnia_like_incoming();

        let smooth_no_cue = AutoDjDirector::plan(&out_no_cue, &inc, &smooth_settings());
        let smooth_with_cue = AutoDjDirector::plan(&out_with_cue, &inc, &smooth_settings());
        assert_eq!(smooth_with_cue, smooth_no_cue);
        assert!(smooth_with_cue.outgoing_start_secs > 159.0);
        assert!(
            !smooth_with_cue
                .reasons
                .iter()
                .any(|reason| reason.contains("outro cue"))
        );

        let off_settings = AutoDjSettings {
            profile: Off,
            ..AutoDjSettings::default()
        };
        let off_no_cue = AutoDjDirector::plan(&out_no_cue, &inc, &off_settings);
        let off_with_cue = AutoDjDirector::plan(&out_with_cue, &inc, &off_settings);
        assert_eq!(off_with_cue, off_no_cue);
        assert_eq!(off_with_cue.style, TransitionStyle::FadeOutIn);
    }

    #[test]
    fn smart_plan_from_position_replans_past_cue_to_future_downbeat_or_fade() {
        let out = secrets_like_outgoing(Some((146.0, 0.95)));
        let inc = insomnia_like_incoming();
        let settings = AutoDjSettings::default();

        let fresh =
            AutoDjDirector::plan_with_options_at_position(&out, &inc, &settings, None, Some(140.0));
        assert!((fresh.decision.outgoing_start_secs - 146.0).abs() < 1e-9);

        let past_cue =
            AutoDjDirector::plan_with_options_at_position(&out, &inc, &settings, None, Some(147.0));
        assert_eq!(past_cue.decision.style, TransitionStyle::EchoOut);
        assert!((past_cue.decision.outgoing_start_secs - 148.0).abs() < 1e-9);
        assert!(past_cue.decision.outgoing_start_secs > 147.0);

        let past_tolerance =
            AutoDjDirector::plan_with_options_at_position(&out, &inc, &settings, None, Some(150.0));
        assert!(past_tolerance.decision.outgoing_start_secs > 150.0);
        assert!(past_tolerance.decision.outgoing_start_secs >= 219.0 - 60.0 - 1e-9);

        let near_end =
            AutoDjDirector::plan_with_options_at_position(&out, &inc, &settings, None, Some(218.8));
        assert!(near_end.decision.outgoing_start_secs >= 218.8);
        assert!(near_end.decision.outgoing_start_secs <= 219.0 + EPSILON);
    }

    #[test]
    fn balanced_and_bold_modes_select_distinct_recipes_with_explainable_scores() {
        let out = outgoing();
        let inc = incoming();
        let balanced_settings = AutoDjSettings::default();
        let balanced = AutoDjDirector::plan_with_options(&out, &inc, &balanced_settings, None);
        assert_eq!(balanced.effective_mix_mode, AutoDjMixMode::Balanced);
        assert_eq!(balanced.mode_source, MixModeSource::PartySetting);
        assert_eq!(
            balanced.decision.effective_mix_mode,
            AutoDjMixMode::Balanced
        );
        assert_eq!(
            balanced.decision.effects,
            vec![TransitionEffect::BassSwap {
                low_shelf_hz: BASS_SWAP_LOW_SHELF_HZ,
                cut_db: BASS_SWAP_CUT_DB,
                swap_at_fraction: BASS_SWAP_AT_FRACTION,
            }]
        );

        let bold_settings = AutoDjSettings {
            mix_mode: AutoDjMixMode::Bold,
            ..AutoDjSettings::default()
        };
        let bold = AutoDjDirector::plan_with_options(&out, &inc, &bold_settings, None);
        assert_eq!(bold.effective_mix_mode, AutoDjMixMode::Bold);
        assert_eq!(bold.mode_source, MixModeSource::PartySetting);
        assert_eq!(bold.decision.style, TransitionStyle::BassSwapCrossfade);
        assert!(
            bold.decision
                .effects
                .iter()
                .any(|effect| matches!(effect, TransitionEffect::Saturation { .. })),
            "bold bass-swap recipe must add saturation: {:?}",
            bold.decision.effects
        );
        assert!(bold.decision.score > balanced.decision.score);
        assert!(
            bold.decision
                .recipe
                .as_deref()
                .is_some_and(|r| r.contains("bold"))
        );
        for decision in [&balanced.decision, &bold.decision] {
            let sum: i32 = decision
                .score_components
                .iter()
                .map(|component| component.delta)
                .sum();
            assert_eq!(sum, decision.score, "score components must sum to score");
            assert!(!decision.score_components.is_empty());
            assert!(
                decision
                    .reasons
                    .iter()
                    .any(|reason| reason.contains("mix mode"))
            );
            assert!(
                decision
                    .reasons
                    .iter()
                    .any(|reason| reason.contains("effects:"))
            );
        }

        // Per-handoff mode override beats the party setting but forced style wins selection.
        let forced_mode = AutoDjDirector::plan_with_options_at_position_mode(
            &out,
            &inc,
            &balanced_settings,
            None,
            Some(AutoDjMixMode::Bold),
            None,
        );
        assert_eq!(forced_mode.effective_mix_mode, AutoDjMixMode::Bold);
        assert_eq!(forced_mode.mode_source, MixModeSource::ForcedOverride);
        assert_eq!(forced_mode.forced_mode, Some(AutoDjMixMode::Bold));
        assert!(forced_mode.decision.reasons[0].contains("Manual mode override"));

        let forced_style = AutoDjDirector::plan_with_options_at_position_mode(
            &out,
            &inc,
            &bold_settings,
            Some(TransitionStyle::EchoOut),
            Some(AutoDjMixMode::Bold),
            None,
        );
        assert_eq!(forced_style.decision.style, TransitionStyle::EchoOut);
        assert!(forced_style.decision.reasons[0].contains("Manual selection"));

        // Smooth and Off ignore mix mode and never enable effects/new styles.
        for profile in [AutoDjProfile::Smooth, AutoDjProfile::Off] {
            let settings = AutoDjSettings {
                profile,
                mix_mode: AutoDjMixMode::Bold,
                ..AutoDjSettings::default()
            };
            let plan = AutoDjDirector::plan_with_options_at_position_mode(
                &out,
                &inc,
                &settings,
                None,
                Some(AutoDjMixMode::Bold),
                None,
            );
            assert_eq!(plan.effective_mix_mode, AutoDjMixMode::Balanced);
            assert_eq!(plan.mode_source, MixModeSource::Default);
            assert!(plan.decision.effects.is_empty());
            assert!(matches!(
                plan.decision.style,
                TransitionStyle::FadeOutIn
                    | TransitionStyle::BeatAlignedFade
                    | TransitionStyle::CrossfadeBarAligned
            ));
        }
    }

    #[test]
    fn new_effect_variants_and_legacy_json_compatibility() {
        let legacy_decision_json = r#"{
            "style": "bass_swap_crossfade",
            "outgoing_start_secs": 10.0,
            "outgoing_end_secs": 12.0,
            "incoming_play_at_secs": 10.0,
            "incoming_start_secs": 0.0,
            "overlap_secs": 2.0,
            "fade_in_secs": 2.0,
            "fade_out_secs": 2.0,
            "crossfade_bars": 1,
            "effects": [
                {"type": "bass_swap", "low_shelf_hz": 200.0, "cut_db": -12.0, "swap_at_fraction": 0.5},
                {"type": "filter_sweep", "low_pass_start_hz": 20000, "low_pass_end_hz": 1000},
                {"type": "high_pass_in", "high_pass_start_hz": 1200, "high_pass_end_hz": 20},
                {"type": "echo_out", "delay_secs": 0.5, "feedback": 0.35, "wet_mix": 0.45}
            ],
            "score": 42,
            "reasons": ["legacy"]
        }"#;
        let parsed: TransitionDecision =
            serde_json::from_str(legacy_decision_json).expect("legacy decision parses");
        assert_eq!(parsed.style, TransitionStyle::BassSwapCrossfade);
        assert_eq!(parsed.effects.len(), 4);
        assert_eq!(parsed.effective_mix_mode, AutoDjMixMode::Balanced);
        assert_eq!(parsed.mode_source, MixModeSource::Default);
        assert_eq!(parsed.recipe, None);
        assert!(parsed.score_components.is_empty());

        let new_effects = vec![
            TransitionEffect::Delay {
                delay_secs: f32::NAN,
                feedback: f32::INFINITY,
                wet_mix: -1.0,
                ping_pong: true,
                damping_hz: 0.0,
            },
            TransitionEffect::Reverb {
                room_size: 9.0,
                damping: -2.0,
                wet_mix: 4.0,
                tail_secs: 99.0,
            },
            TransitionEffect::Saturation {
                drive_db: 99.0,
                mix: 2.0,
                oversample: true,
            },
            TransitionEffect::Riser {
                duration_secs: 99.0,
                start_hz: -1.0,
                end_hz: 1_000_000.0,
                gain_db: 20.0,
                seed: 7,
            },
            TransitionEffect::ResonantFilterSweep {
                low_pass_start_hz: 0,
                low_pass_end_hz: u32::MAX,
                resonance_q: 99.0,
            },
            TransitionEffect::ResonantHighPassIn {
                high_pass_start_hz: 0,
                high_pass_end_hz: u32::MAX,
                resonance_q: 0.0,
            },
        ];
        for effect in new_effects {
            let sanitized = effect.sanitized();
            let json = serde_json::to_string(&sanitized).expect("serialize effect");
            let back: TransitionEffect = serde_json::from_str(&json).expect("round-trip effect");
            assert_eq!(back, sanitized);
            assert!(!sanitized.summary().is_empty());
            match sanitized {
                TransitionEffect::Delay {
                    delay_secs,
                    feedback,
                    wet_mix,
                    damping_hz,
                    ..
                } => {
                    assert!((DELAY_MIN_SECS..=DELAY_MAX_SECS).contains(&delay_secs));
                    assert!((0.0..=DELAY_MAX_FEEDBACK).contains(&feedback));
                    assert!((0.0..=1.0).contains(&wet_mix));
                    assert!((DELAY_MIN_DAMPING_HZ..=DELAY_MAX_DAMPING_HZ).contains(&damping_hz));
                }
                TransitionEffect::Reverb {
                    room_size,
                    damping,
                    wet_mix,
                    tail_secs,
                } => {
                    assert!((0.0..=1.0).contains(&room_size));
                    assert!((0.0..=1.0).contains(&damping));
                    assert!((0.0..=1.0).contains(&wet_mix));
                    assert!((REVERB_MIN_TAIL_SECS..=REVERB_MAX_TAIL_SECS).contains(&tail_secs));
                }
                TransitionEffect::Saturation { drive_db, mix, .. } => {
                    assert!((0.0..=SATURATION_MAX_DRIVE_DB).contains(&drive_db));
                    assert!((0.0..=1.0).contains(&mix));
                }
                TransitionEffect::Riser {
                    duration_secs,
                    start_hz,
                    end_hz,
                    gain_db,
                    ..
                } => {
                    assert!(
                        (RISER_MIN_DURATION_SECS..=RISER_MAX_DURATION_SECS)
                            .contains(&duration_secs)
                    );
                    assert!((RISER_MIN_HZ..=RISER_MAX_HZ).contains(&start_hz));
                    assert!((RISER_MIN_HZ..=RISER_MAX_HZ).contains(&end_hz));
                    assert!((RISER_MIN_GAIN_DB..=RISER_MAX_GAIN_DB).contains(&gain_db));
                }
                TransitionEffect::ResonantFilterSweep {
                    low_pass_start_hz,
                    low_pass_end_hz,
                    resonance_q,
                } => {
                    assert!((10..=24_000).contains(&low_pass_start_hz));
                    assert!((10..=24_000).contains(&low_pass_end_hz));
                    assert!((FILTER_MIN_Q..=FILTER_MAX_Q).contains(&resonance_q));
                }
                TransitionEffect::ResonantHighPassIn { resonance_q, .. } => {
                    assert!((FILTER_MIN_Q..=FILTER_MAX_Q).contains(&resonance_q));
                }
                _ => {}
            }
        }

        // Partial additive effect JSON fields default safely.
        let partial: TransitionEffect =
            serde_json::from_str(r#"{"type":"delay","delay_secs":0.4,"wet_mix":0.5}"#)
                .expect("partial delay");
        assert_eq!(
            partial,
            TransitionEffect::Delay {
                delay_secs: 0.4,
                feedback: DELAY_DEFAULT_FEEDBACK,
                wet_mix: 0.5,
                ping_pong: false,
                damping_hz: DELAY_DEFAULT_DAMPING_HZ,
            }
        );
    }

    #[test]
    fn new_styles_are_available_in_smart_and_rejected_in_smooth_off() {
        let out = outgoing();
        let inc = incoming();
        let smart = AutoDjDirector::plan_with_options(&out, &inc, &AutoDjSettings::default(), None);
        for style in [TransitionStyle::ReverbBlend, TransitionStyle::RiserBuild] {
            let entry = option(&smart, style);
            assert!(entry.available, "{style:?} should be available in Smart");
            assert!(entry.score.is_some());
            assert!(!entry.effects.is_empty());
        }
        let smooth = AutoDjDirector::plan_with_options(&out, &inc, &smooth_settings(), None);
        for style in [TransitionStyle::ReverbBlend, TransitionStyle::RiserBuild] {
            let entry = option(&smooth, style);
            assert!(!entry.available);
            assert_eq!(entry.reason.as_deref(), Some("Requires Smart Auto-DJ"));
        }
        let off = AutoDjDirector::plan_with_options(
            &out,
            &inc,
            &AutoDjSettings {
                profile: Off,
                ..AutoDjSettings::default()
            },
            None,
        );
        assert!(!option(&off, TransitionStyle::ReverbBlend).available);
        assert!(!option(&off, TransitionStyle::RiserBuild).available);
    }

    #[test]
    fn plan_cache_is_bounded_deterministic_and_invalidates_on_analysis_changes() {
        let out = outgoing();
        let inc = incoming();
        let settings = AutoDjSettings::default();
        let options = TransitionPlanOptions::default();
        let cache = PlanCache::new(2);
        let key_a = PlanCacheKey::new("out", "in", &out, &inc, &settings, None, None)
            .with_content("digest-out", 100, "digest-in", 200)
            .with_analysis_versions(2, "models-v1");
        let plan_a = cache.get_or_insert_with(key_a.clone(), || {
            AutoDjDirector::plan_with_full_options(&out, &inc, &settings, &options)
        });
        assert_eq!(cache.stats().misses, 1);
        assert_eq!(cache.stats().hits, 0);
        let plan_a_hit =
            cache.get_or_insert_with(key_a.clone(), || panic!("cache hit must not recompute"));
        assert_eq!(plan_a, plan_a_hit);
        assert_eq!(cache.stats().hits, 1);
        assert_eq!(cache.len(), 1);

        // Analysis change produces a different key/fingerprint and cache miss.
        let mut changed = inc.clone();
        changed.outro_energy = 0.99;
        let key_b = PlanCacheKey::new("out", "in", &out, &changed, &settings, None, None);
        assert_ne!(key_a.incoming_analysis, key_b.incoming_analysis);
        assert!(cache.get(&key_b).is_none());
        cache.insert(key_b.clone(), Arc::new(plan_a.as_ref().clone()));

        // Settings/override changes produce different keys.
        let bold = AutoDjSettings {
            mix_mode: AutoDjMixMode::Bold,
            ..AutoDjSettings::default()
        };
        let key_c = PlanCacheKey::new("out", "in", &out, &inc, &bold, None, None);
        assert_ne!(key_a.settings_fingerprint, key_c.settings_fingerprint);
        cache.insert(key_c.clone(), Arc::new(plan_a.as_ref().clone()));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.stats().evictions, 1, "capacity 2 must evict LRU");

        // Recently used key_b survives; key_c was newest; inserting key_a evicts key_b.
        cache.insert(key_a.clone(), Arc::new(plan_a.as_ref().clone()));
        assert!(cache.get(&key_a).is_some());
        assert!(cache.get(&key_c).is_some());
        assert!(cache.get(&key_b).is_none());
        let stats = cache.stats();
        assert_eq!(stats.entries, 2);
        assert_eq!(stats.capacity, 2);
        cache.clear();
        assert!(cache.is_empty());

        // Convenience pair planning returns deterministic cached plans.
        let cached = PlanCache::default();
        let first = cached.plan_cached("out", "in", &out, &inc, &settings, &options);
        let second = cached.plan_cached("out", "in", &out, &inc, &settings, &options);
        assert_eq!(first, second);
        let stats = cached.stats();
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.entries, 1);
    }

    #[test]
    fn history_novelty_penalizes_repeated_recipe_deterministically() {
        let out = outgoing();
        let inc = incoming();
        let settings = AutoDjSettings::default();
        let fresh_options = TransitionPlanOptions::default();
        let fresh = AutoDjDirector::plan_with_full_options(&out, &inc, &settings, &fresh_options);
        let repeated_options = TransitionPlanOptions {
            history: TransitionHistory {
                recent_styles: vec![fresh.decision.style],
                recent_recipes: fresh.decision.recipe.iter().cloned().collect(),
            },
            ..TransitionPlanOptions::default()
        };
        let repeated =
            AutoDjDirector::plan_with_full_options(&out, &inc, &settings, &repeated_options);
        let diversified = repeated.decision.style != fresh.decision.style
            || repeated.decision.recipe != fresh.decision.recipe;
        assert!(diversified || repeated.decision.score < fresh.decision.score);
        assert!(
            diversified
                || repeated
                    .decision
                    .score_components
                    .iter()
                    .any(|component| component.name == "history_novelty" && component.delta < 0)
        );
        assert!(
            repeated.decision.score <= fresh.decision.score,
            "history must not increase score"
        );
        if !diversified {
            assert!(
                repeated
                    .decision
                    .score_components
                    .iter()
                    .any(|component| component.name == "history_novelty" && component.delta < 0)
            );
        }
        for decision in [&fresh.decision, &repeated.decision] {
            let sum: i32 = decision
                .score_components
                .iter()
                .map(|component| component.delta)
                .sum();
            assert_eq!(sum, decision.score);
        }
        // History is deterministic across repeated calls.
        let repeated_again =
            AutoDjDirector::plan_with_full_options(&out, &inc, &settings, &repeated_options);
        assert_eq!(repeated, repeated_again);
    }

    #[test]
    fn bold_recipe_variants_cover_resonant_filter_riser_echo_reverb_and_long_blend() {
        // Energetic pair without bass allows filter/riser recipes.
        let mut out = outgoing();
        out.low_band_energy = 0.1;
        out.outro_energy = 0.9;
        let mut inc = incoming();
        inc.low_band_energy = 0.1;
        inc.intro_energy = 0.8;
        let bold = AutoDjSettings {
            mix_mode: AutoDjMixMode::Bold,
            crossfade_bars: 1,
            ..AutoDjSettings::default()
        };
        let plan = AutoDjDirector::plan_with_options(&out, &inc, &bold, None);
        assert!(
            plan.decision
                .effects
                .iter()
                .any(|effect| matches!(effect, TransitionEffect::Riser { .. }))
                || plan
                    .decision
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, TransitionEffect::Saturation { .. })),
            "bold energetic pair must carry bold effects: {:?}",
            plan.decision.effects
        );
        assert!(
            plan.decision
                .reasons
                .iter()
                .any(|reason| { reason.contains("recipe") && reason.contains("bold") })
        );

        // Forced EchoOut in Bold adds ping-pong Delay + Reverb.
        let echo_plan =
            AutoDjDirector::plan_with_options(&out, &inc, &bold, Some(TransitionStyle::EchoOut));
        assert!(echo_plan.decision.effects.iter().any(|effect| matches!(
            effect,
            TransitionEffect::Delay {
                ping_pong: true,
                ..
            }
        )));
        assert!(
            echo_plan
                .decision
                .effects
                .iter()
                .any(|effect| matches!(effect, TransitionEffect::Reverb { .. }))
        );

        // Forced LongBlend in Bold adds a bounded reverb when the blend gates pass.
        let mut blend_incoming = inc.clone();
        blend_incoming.grid = Some(make_grid(120.0, 180.0, 0.9));
        let blend_plan = AutoDjDirector::plan_with_options(
            &out,
            &blend_incoming,
            &bold,
            Some(TransitionStyle::LongBlend),
        );
        assert_eq!(blend_plan.decision.style, TransitionStyle::LongBlend);
        assert!(
            blend_plan
                .decision
                .effects
                .iter()
                .any(|effect| matches!(effect, TransitionEffect::Reverb { .. }))
        );
    }
}
