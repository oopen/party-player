//! Pure EBU R128 / ITU-R BS.1770-4 loudness and true-peak measurement plus deterministic
//! normalization gain calculation and bounded gain caching.
//!
//! The streaming meter preallocates its filter/block state and never touches audio hardware,
//! threads, wall clocks or files. True peak uses a fixed 4x oversampling windowed-sinc
//! polyphase detector with a sample-peak fallback.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};

use party_core::autodj::{GAIN_ALGORITHM_VERSION, LOUDNESS_ALGORITHM_VERSION};
use serde::{Deserialize, Serialize};

/// Default integrated loudness target (LUFS).
pub const LOUDNESS_TARGET_LUFS: f32 = -16.0;
/// Maximum loudness boost correction in dB.
pub const LOUDNESS_MAX_BOOST_DB: f32 = 6.0;
/// Maximum loudness cut correction in dB.
pub const LOUDNESS_MAX_CUT_DB: f32 = -9.0;
/// Default predicted true-peak headroom ceiling in dBTP.
pub const LOUDNESS_TRUE_PEAK_HEADROOM_DBTP: f32 = -1.5;
/// Minimum final linear gain.
pub const LOUDNESS_GAIN_LINEAR_MIN: f32 = 0.25;
/// Maximum final linear gain.
pub const LOUDNESS_GAIN_LINEAR_MAX: f32 = 2.0;
/// Legacy RMS target in dBFS (matches the Master fallback formula).
pub const LEGACY_RMS_TARGET_DBFS: f32 = -16.0;
/// Legacy correction clamp in dB.
pub const LEGACY_MAX_CORRECTION_DB: f32 = 6.0;
/// Legacy peak headroom ceiling in dBFS.
pub const LEGACY_PEAK_HEADROOM_DBFS: f32 = -1.5;
/// Legacy linear gain minimum.
pub const LEGACY_GAIN_LINEAR_MIN: f32 = 0.5;
/// Legacy linear gain maximum.
pub const LEGACY_GAIN_LINEAR_MAX: f32 = 1.5;
/// Absolute EBU R128 gate in LUFS.
pub const ABSOLUTE_GATE_LUFS: f64 = -70.0;
/// Relative gate offset in LU.
pub const RELATIVE_GATE_LU: f64 = -10.0;
/// Maximum number of 100 ms blocks retained for a 30-minute analysis window.
pub const MAX_LOUDNESS_BLOCKS: usize = 18_000;
/// Default bounded in-memory gain cache capacity.
pub const GAIN_CACHE_DEFAULT_CAPACITY: usize = 1024;
/// Maximum sample rate accepted by the preallocated loudness meter.
pub const MAX_LOUDNESS_SAMPLE_RATE: u32 = 192_000;
/// Maximum persisted gain-cache JSON file size in bytes.
pub const GAIN_CACHE_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Number of 4x true-peak polyphase taps (12-tap windowed sinc per phase).
const TP_TAPS: usize = 12;
/// Number of true-peak oversampling phases (4x).
const TP_PHASES: usize = 4;

#[derive(Clone, Copy, Debug)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl BiquadCoeffs {
    const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };
}

#[derive(Clone, Copy, Debug, Default)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, coeffs: BiquadCoeffs, input: f64) -> f64 {
        let output = coeffs.b0 * input + self.z1;
        self.z1 = coeffs.b1 * input - coeffs.a1 * output + self.z2;
        self.z2 = coeffs.b2 * input - coeffs.a2 * output;
        if output.is_finite() { output } else { 0.0 }
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// BS.1770-4 K-weighting stage 1 (high-shelf pre-filter).
fn k_weight_shelf(sample_rate: f64) -> BiquadCoeffs {
    if !sample_rate.is_finite() || sample_rate < 100.0 {
        return BiquadCoeffs::IDENTITY;
    }
    let f0 = 1_681.974_450_955_533;
    let g = 3.999_843_853_973_347;
    let q = 0.707_175_236_955_419_6;
    let k = (std::f64::consts::PI * f0 / sample_rate).tan();
    let vh = 10.0_f64.powf(g / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    BiquadCoeffs {
        b0: (vh + vb * k / q + k * k) / a0,
        b1: 2.0 * (k * k - vh) / a0,
        b2: (vh - vb * k / q + k * k) / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    }
}

/// BS.1770-4 K-weighting stage 2 (RLB high-pass).
fn k_weight_highpass(sample_rate: f64) -> BiquadCoeffs {
    if !sample_rate.is_finite() || sample_rate < 100.0 {
        return BiquadCoeffs::IDENTITY;
    }
    let f0 = 38.135_470_876_024_44;
    let q = 0.500_327_037_323_877_3;
    let k = (std::f64::consts::PI * f0 / sample_rate).tan();
    let a0 = 1.0 + k / q + k * k;
    BiquadCoeffs {
        b0: 1.0 / a0,
        b1: -2.0 / a0,
        b2: 1.0 / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    }
}

fn channel_weight(channel: usize, channels: usize) -> f64 {
    match channels {
        // Mono, stereo, L/C/R, quad, 5.0: all channels weight 1.0.
        0..=5 => 1.0,
        // 5.1: L, R, C, LFE (excluded), Ls, Rs with 1.41 surround boost.
        6 => match channel {
            3 => 0.0,
            4 | 5 => 1.41,
            _ => 1.0,
        },
        // 7.1 and wider: keep LFE excluded at index 3 and surround-ish channels boosted.
        _ => match channel {
            3 => 0.0,
            4..=7 => 1.41,
            _ => 1.0,
        },
    }
}

/// Fixed 4x oversampled true-peak detector plus sample-peak fallback.
#[derive(Clone, Debug)]
pub struct TruePeakMeter {
    channels: usize,
    history: Vec<[f64; TP_TAPS]>,
    coefficients: [[f64; TP_TAPS]; TP_PHASES],
    sample_peak: f64,
    true_peak: f64,
}

impl TruePeakMeter {
    /// Creates a preallocated true-peak detector for up to 8 interleaved channels.
    #[must_use]
    pub fn new(_sample_rate: u32, channels: u16) -> Self {
        let channels = usize::from(channels.max(1)).min(8);
        let mut coefficients = [[0.0_f64; TP_TAPS]; TP_PHASES];
        for (phase, phase_coeffs) in coefficients.iter_mut().enumerate() {
            let frac = phase as f64 / TP_PHASES as f64;
            let center = (TP_TAPS as f64 - 1.0) * 0.5;
            let radius = TP_TAPS as f64 * 0.5;
            let mut sum = 0.0;
            for (tap, coefficient) in phase_coeffs.iter_mut().enumerate() {
                let distance = tap as f64 - center - frac;
                let sinc = if distance.abs() < 1e-12 {
                    1.0
                } else {
                    let x = std::f64::consts::PI * distance;
                    x.sin() / x
                };
                let window = if distance.abs() >= radius {
                    0.0
                } else {
                    let ratio = std::f64::consts::PI * distance / radius;
                    0.42 + 0.5 * ratio.cos() + 0.08 * (2.0 * ratio).cos()
                };
                let value = sinc * window;
                *coefficient = value;
                sum += value;
            }
            if sum.abs() > 1e-12 {
                for coefficient in phase_coeffs.iter_mut() {
                    *coefficient /= sum;
                }
            }
        }
        Self {
            channels,
            history: vec![[0.0; TP_TAPS]; channels],
            coefficients,
            sample_peak: 0.0,
            true_peak: 0.0,
        }
    }

    /// Feeds one interleaved frame (missing channels are treated as silence).
    pub fn push_frame(&mut self, frame: &[f32]) {
        for channel in 0..self.channels {
            let sample = frame
                .get(channel)
                .copied()
                .filter(|value| value.is_finite())
                .map(f64::from)
                .unwrap_or(0.0);
            let history = &mut self.history[channel];
            history.copy_within(1..TP_TAPS, 0);
            history[TP_TAPS - 1] = sample;
            let sample_abs = sample.abs();
            if sample_abs > self.sample_peak {
                self.sample_peak = sample_abs;
            }
            for phase in &self.coefficients {
                let mut interpolated = 0.0;
                for (sample, coefficient) in history.iter().zip(phase.iter()) {
                    interpolated += sample * coefficient;
                }
                let value = interpolated.abs();
                if value.is_finite() && value > self.true_peak {
                    self.true_peak = value;
                }
            }
        }
    }

    /// Feeds interleaved PCM samples.
    pub fn push_interleaved(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(self.channels) {
            self.push_frame(frame);
        }
    }

    /// Flushes the interpolation window with silence at stream end.
    pub fn flush(&mut self) {
        let zeros = [0.0_f32; 8];
        for _ in 0..TP_TAPS / 2 {
            self.push_frame(&zeros[..self.channels]);
        }
    }

    /// Clears all state.
    pub fn reset(&mut self) {
        self.history.fill([0.0; TP_TAPS]);
        self.sample_peak = 0.0;
        self.true_peak = 0.0;
    }

    /// Maximum sample peak (linear amplitude, `>= 0`).
    #[must_use]
    pub fn sample_peak_linear(&self) -> f32 {
        self.sample_peak as f32
    }

    /// Maximum 4x oversampled true peak (linear amplitude, `>= 0`).
    #[must_use]
    pub fn true_peak_linear(&self) -> f32 {
        self.true_peak as f32
    }

    /// Sample peak in dBFS, `None` for silence/no samples.
    #[must_use]
    pub fn sample_peak_dbfs(&self) -> Option<f32> {
        amplitude_to_dbfs(self.sample_peak as f32)
    }

    /// True peak in dBTP, `None` for silence/no samples.
    #[must_use]
    pub fn true_peak_dbfs(&self) -> Option<f32> {
        amplitude_to_dbfs(self.true_peak as f32)
    }
}

fn amplitude_to_dbfs(amplitude: f32) -> Option<f32> {
    if amplitude.is_finite() && amplitude > 1.0e-9 {
        let db = 20.0 * amplitude.log10();
        db.is_finite().then_some(db)
    } else {
        None
    }
}

/// Result of streaming EBU R128/true-peak measurement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoudnessMeasurement {
    /// Integrated loudness in LUFS (`None` when shorter than 400 ms, silent or gated out).
    #[serde(default)]
    pub integrated_lufs: Option<f32>,
    /// 4x oversampled true peak in dBTP (`None` for silence/no samples).
    #[serde(default)]
    pub true_peak_dbfs: Option<f32>,
    /// Sample peak in dBFS (`None` for silence/no samples).
    #[serde(default)]
    pub sample_peak_dbfs: Option<f32>,
    /// Measurement algorithm version.
    #[serde(default = "default_loudness_algorithm_version")]
    pub algorithm_version: u32,
}

fn default_loudness_algorithm_version() -> u32 {
    LOUDNESS_ALGORITHM_VERSION
}

impl Default for LoudnessMeasurement {
    fn default() -> Self {
        Self {
            integrated_lufs: None,
            true_peak_dbfs: None,
            sample_peak_dbfs: None,
            algorithm_version: LOUDNESS_ALGORITHM_VERSION,
        }
    }
}

/// Preallocated streaming BS.1770-4 / EBU R128 loudness and true-peak meter.
#[derive(Clone, Debug)]
pub struct LoudnessMeter {
    sample_rate: u32,
    channels: usize,
    shelf_coeffs: BiquadCoeffs,
    highpass_coeffs: BiquadCoeffs,
    shelf_state: Vec<BiquadState>,
    highpass_state: Vec<BiquadState>,
    weights: Vec<f64>,
    block_frames: usize,
    hop_frames: usize,
    ring: Vec<f64>,
    ring_index: usize,
    ring_filled: usize,
    ring_sum: f64,
    hop_remaining: usize,
    block_energies: Vec<f64>,
    frames_seen: u64,
    true_peak: TruePeakMeter,
}

impl LoudnessMeter {
    /// Creates a preallocated meter for `channels` (clamped to `1..=8`) at `sample_rate`.
    #[must_use]
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        let sample_rate = sample_rate.clamp(1, MAX_LOUDNESS_SAMPLE_RATE);
        let channels = usize::from(channels.max(1)).min(8);
        let rate = f64::from(sample_rate);
        let block_frames = (rate * 0.4).round().max(1.0) as usize;
        let hop_frames = (rate * 0.1).round().max(1.0) as usize;
        let weights = (0..channels)
            .map(|channel| channel_weight(channel, channels))
            .collect();
        Self {
            sample_rate,
            channels,
            shelf_coeffs: k_weight_shelf(rate),
            highpass_coeffs: k_weight_highpass(rate),
            shelf_state: vec![BiquadState::default(); channels],
            highpass_state: vec![BiquadState::default(); channels],
            weights,
            block_frames,
            hop_frames,
            ring: vec![0.0; block_frames],
            ring_index: 0,
            ring_filled: 0,
            ring_sum: 0.0,
            hop_remaining: 1,
            block_energies: Vec::with_capacity(MAX_LOUDNESS_BLOCKS),
            frames_seen: 0,
            true_peak: TruePeakMeter::new(sample_rate, channels as u16),
        }
    }

    /// Feeds one interleaved frame of PCM samples (missing channels treated as silence).
    pub fn push_frame(&mut self, frame: &[f32]) {
        self.true_peak.push_frame(frame);
        let shelf_coeffs = self.shelf_coeffs;
        let highpass_coeffs = self.highpass_coeffs;
        let mut energy = 0.0;
        for channel in 0..self.channels {
            let sample = frame
                .get(channel)
                .copied()
                .filter(|value| value.is_finite())
                .map(f64::from)
                .unwrap_or(0.0);
            let shelf = self.shelf_state[channel].process(shelf_coeffs, sample);
            let filtered = self.highpass_state[channel].process(highpass_coeffs, shelf);
            energy += self.weights[channel] * filtered * filtered;
        }
        if !energy.is_finite() {
            energy = 0.0;
        }
        let index = self.ring_index.min(self.block_frames.saturating_sub(1));
        if self.ring_filled >= self.block_frames {
            self.ring_sum -= self.ring[index];
        }
        self.ring[index] = energy;
        self.ring_sum += energy;
        if self.ring_sum < 0.0 || !self.ring_sum.is_finite() {
            self.ring_sum = 0.0;
        }
        self.ring_index = if index + 1 >= self.block_frames {
            0
        } else {
            index + 1
        };
        if self.ring_filled < self.block_frames {
            self.ring_filled += 1;
        }
        self.frames_seen = self.frames_seen.saturating_add(1);
        if self.ring_filled >= self.block_frames && self.hop_remaining <= 1 {
            if self.block_energies.len() < MAX_LOUDNESS_BLOCKS {
                self.block_energies
                    .push(self.ring_sum / self.block_frames as f64);
            }
            self.hop_remaining = self.hop_frames.max(1);
        } else if self.ring_filled >= self.block_frames {
            self.hop_remaining -= 1;
        }
    }

    /// Feeds interleaved PCM samples.
    pub fn push_interleaved(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(self.channels) {
            self.push_frame(frame);
        }
    }

    /// Alias for [`Self::push_interleaved`].
    pub fn push(&mut self, samples: &[f32]) {
        self.push_interleaved(samples);
    }

    /// Feeds mono PCM samples (replicated across the meter's channel layout).
    pub fn push_mono(&mut self, samples: &[f32]) {
        let mut frame = [0.0_f32; 8];
        for sample in samples {
            for slot in frame.iter_mut().take(self.channels) {
                *slot = *sample;
            }
            self.push_frame(&frame[..self.channels]);
        }
    }

    /// Whether enough audio (< 400 ms) has been supplied for an integrated measurement.
    #[must_use]
    pub fn has_integrated_window(&self) -> bool {
        !self.block_energies.is_empty()
    }

    /// Clears all meter state while keeping preallocated capacity.
    pub fn reset(&mut self) {
        for state in &mut self.shelf_state {
            state.reset();
        }
        for state in &mut self.highpass_state {
            state.reset();
        }
        self.ring.fill(0.0);
        self.ring_index = 0;
        self.ring_filled = 0;
        self.ring_sum = 0.0;
        self.hop_remaining = 1;
        self.block_energies.clear();
        self.frames_seen = 0;
        self.true_peak.reset();
    }

    /// Returns the current sample peak / true peak measurements without consuming the meter.
    #[must_use]
    pub fn peaks(&self) -> (Option<f32>, Option<f32>) {
        (
            self.true_peak.sample_peak_dbfs(),
            self.true_peak.true_peak_dbfs(),
        )
    }

    /// Finalizes the measurement (integrated loudness with absolute/relative gating).
    #[must_use]
    pub fn finish(mut self) -> LoudnessMeasurement {
        self.true_peak.flush();
        let integrated = integrated_from_blocks(&self.block_energies);
        LoudnessMeasurement {
            integrated_lufs: integrated.map(|value| value as f32),
            true_peak_dbfs: self.true_peak.true_peak_dbfs(),
            sample_peak_dbfs: self.true_peak.sample_peak_dbfs(),
            algorithm_version: LOUDNESS_ALGORITHM_VERSION,
        }
    }

    /// Feeds and finishes in one call.
    #[must_use]
    pub fn measure_interleaved(
        sample_rate: u32,
        channels: u16,
        samples: &[f32],
    ) -> LoudnessMeasurement {
        let mut meter = Self::new(sample_rate, channels);
        meter.push_interleaved(samples);
        meter.finish()
    }

    /// Sample rate in Hz.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Channel count.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Number of retained 400 ms gating blocks (capped at [`MAX_LOUDNESS_BLOCKS`]).
    #[must_use]
    pub fn block_count(&self) -> usize {
        self.block_energies.len()
    }

    /// Frames processed so far.
    #[must_use]
    pub fn frames_seen(&self) -> u64 {
        self.frames_seen
    }
}

fn integrated_from_blocks(blocks: &[f64]) -> Option<f64> {
    if blocks.is_empty() {
        return None;
    }
    // Absolute gate threshold in weighted mean-square energy.
    let absolute_threshold = 10.0_f64.powf((ABSOLUTE_GATE_LUFS + 0.691) / 10.0);
    let mut absolute_sum = 0.0;
    let mut absolute_count = 0_usize;
    for &block in blocks {
        if block.is_finite() && block > absolute_threshold {
            absolute_sum += block;
            absolute_count += 1;
        }
    }
    if absolute_count == 0 || absolute_sum <= 0.0 || !absolute_sum.is_finite() {
        return None;
    }
    let absolute_mean = absolute_sum / absolute_count as f64;
    let relative_threshold = absolute_mean * 10.0_f64.powf(RELATIVE_GATE_LU / 10.0);
    let mut gated_sum = 0.0;
    let mut gated_count = 0_usize;
    for &block in blocks {
        if block.is_finite() && block > absolute_threshold && block > relative_threshold {
            gated_sum += block;
            gated_count += 1;
        }
    }
    if gated_count == 0 || gated_sum <= 0.0 || !gated_sum.is_finite() {
        return None;
    }
    let mean = gated_sum / gated_count as f64;
    let lufs = -0.691 + 10.0 * mean.log10();
    lufs.is_finite().then_some(lufs)
}

/// Tunable gain calculation parameters (constants documented in the spec).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GainParams {
    /// Integrated target loudness in LUFS.
    pub target_lufs: f32,
    /// Maximum correction cut in dB (negative).
    pub min_gain_db: f32,
    /// Maximum correction boost in dB (positive).
    pub max_gain_db: f32,
    /// Predicted true-peak headroom ceiling in dBTP.
    pub true_peak_ceiling_dbtp: f32,
    /// Final linear gain minimum.
    pub linear_min: f32,
    /// Final linear gain maximum.
    pub linear_max: f32,
}

impl Default for GainParams {
    fn default() -> Self {
        Self {
            target_lufs: LOUDNESS_TARGET_LUFS,
            min_gain_db: LOUDNESS_MAX_CUT_DB,
            max_gain_db: LOUDNESS_MAX_BOOST_DB,
            true_peak_ceiling_dbtp: LOUDNESS_TRUE_PEAK_HEADROOM_DBTP,
            linear_min: LOUDNESS_GAIN_LINEAR_MIN,
            linear_max: LOUDNESS_GAIN_LINEAR_MAX,
        }
    }
}

/// Which measurement path produced a [`GainPlan`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GainSource {
    /// EBU R128 integrated loudness + true-peak calculation.
    Loudness,
    /// Legacy RMS/peak fallback used until loudness is measured.
    #[default]
    LegacyFallback,
}

/// Deterministic normalized-gain calculation result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GainPlan {
    /// Applied linear gain (`0.25..=2.0` for loudness; legacy `0.5..=1.5`).
    pub gain_linear: f32,
    /// Applied gain in dB (`20 * log10(gain_linear)`).
    pub gain_db: f32,
    /// Measurement source.
    pub source: GainSource,
    /// Gain algorithm version.
    pub version: u32,
    /// Integrated loudness used when available.
    pub integrated_lufs: Option<f32>,
    /// True peak used when available.
    pub true_peak_dbfs: Option<f32>,
    /// Predicted true peak after applying the gain, when known.
    pub predicted_true_peak_dbfs: Option<f32>,
}

/// Legacy conservative RMS/peak gain mirroring the existing Master formula.
#[must_use]
pub fn legacy_gain_linear(rms_dbfs: Option<f32>, peak_dbfs: Option<f32>) -> f32 {
    let Some(rms_dbfs) = rms_dbfs.filter(|value| value.is_finite()) else {
        return 1.0;
    };
    let gain_db = (LEGACY_RMS_TARGET_DBFS - rms_dbfs)
        .clamp(-LEGACY_MAX_CORRECTION_DB, LEGACY_MAX_CORRECTION_DB);
    let mut gain = 10.0_f32.powf(gain_db / 20.0);
    if let Some(peak_dbfs) = peak_dbfs.filter(|value| value.is_finite()) {
        let headroom_gain = 10.0_f32.powf((LEGACY_PEAK_HEADROOM_DBFS - peak_dbfs) / 20.0);
        gain = gain.min(headroom_gain);
    }
    gain.clamp(LEGACY_GAIN_LINEAR_MIN, LEGACY_GAIN_LINEAR_MAX)
}

fn linear_to_db(linear: f32) -> f32 {
    if linear > 0.0 && linear.is_finite() {
        20.0 * linear.log10()
    } else {
        -120.0
    }
}

/// Calculates a deterministic [`GainPlan`] using default parameters and legacy fallback.
#[must_use]
pub fn calculate_gain_plan(
    measurement: &LoudnessMeasurement,
    legacy_rms_dbfs: Option<f32>,
    legacy_peak_dbfs: Option<f32>,
) -> GainPlan {
    calculate_gain_plan_with(
        measurement,
        legacy_rms_dbfs,
        legacy_peak_dbfs,
        &GainParams::default(),
    )
}

/// Calculates a deterministic [`GainPlan`] with explicit parameters.
#[must_use]
pub fn calculate_gain_plan_with(
    measurement: &LoudnessMeasurement,
    legacy_rms_dbfs: Option<f32>,
    legacy_peak_dbfs: Option<f32>,
    params: &GainParams,
) -> GainPlan {
    let loudness_usable = measurement
        .integrated_lufs
        .filter(|value| value.is_finite());
    let Some(integrated_lufs) = loudness_usable else {
        let gain_linear = legacy_gain_linear(legacy_rms_dbfs, legacy_peak_dbfs);
        let peak = legacy_peak_dbfs.filter(|value| value.is_finite());
        return GainPlan {
            gain_linear,
            gain_db: linear_to_db(gain_linear),
            source: GainSource::LegacyFallback,
            version: GAIN_ALGORITHM_VERSION,
            integrated_lufs: None,
            true_peak_dbfs: measurement
                .true_peak_dbfs
                .filter(|value| value.is_finite())
                .or_else(|| {
                    measurement
                        .sample_peak_dbfs
                        .filter(|value| value.is_finite())
                }),
            predicted_true_peak_dbfs: peak.map(|peak| peak + linear_to_db(gain_linear)),
        };
    };
    let defaults = GainParams::default();
    let target_lufs = if params.target_lufs.is_finite() {
        params.target_lufs
    } else {
        defaults.target_lufs
    };
    let min_gain_db = if params.min_gain_db.is_finite() {
        params.min_gain_db
    } else {
        defaults.min_gain_db
    };
    let max_gain_db = if params.max_gain_db.is_finite() {
        params.max_gain_db
    } else {
        defaults.max_gain_db
    };
    let (min_gain_db, max_gain_db) = if min_gain_db <= max_gain_db {
        (min_gain_db, max_gain_db)
    } else {
        (defaults.min_gain_db, defaults.max_gain_db)
    };
    let ceiling = if params.true_peak_ceiling_dbtp.is_finite() {
        params.true_peak_ceiling_dbtp
    } else {
        defaults.true_peak_ceiling_dbtp
    };
    let linear_min = if params.linear_min.is_finite() {
        params.linear_min.clamp(0.01, 8.0)
    } else {
        defaults.linear_min
    };
    let linear_max = if params.linear_max.is_finite() {
        params.linear_max.clamp(0.01, 8.0)
    } else {
        defaults.linear_max
    };
    let (linear_min, linear_max) = if linear_min <= linear_max {
        (linear_min, linear_max)
    } else {
        (defaults.linear_min, defaults.linear_max)
    };
    let mut gain_db = (target_lufs - integrated_lufs).clamp(min_gain_db, max_gain_db);
    let reference_peak = measurement
        .true_peak_dbfs
        .filter(|value| value.is_finite())
        .or_else(|| {
            measurement
                .sample_peak_dbfs
                .filter(|value| value.is_finite())
        })
        .or_else(|| legacy_peak_dbfs.filter(|value| value.is_finite()));
    if let Some(peak) = reference_peak {
        gain_db = gain_db.min(ceiling - peak);
    }
    if !gain_db.is_finite() {
        gain_db = 0.0;
    }
    let gain_linear = 10.0_f32.powf(gain_db / 20.0).clamp(linear_min, linear_max);
    let applied_db = linear_to_db(gain_linear);
    let predicted_true_peak_dbfs = reference_peak.map(|peak| peak + applied_db);
    GainPlan {
        gain_linear,
        gain_db: applied_db,
        source: GainSource::Loudness,
        version: GAIN_ALGORITHM_VERSION,
        integrated_lufs: Some(integrated_lufs),
        true_peak_dbfs: measurement
            .true_peak_dbfs
            .filter(|value| value.is_finite())
            .or_else(|| {
                measurement
                    .sample_peak_dbfs
                    .filter(|value| value.is_finite())
            }),
        predicted_true_peak_dbfs,
    }
}

/// Deterministic key for bounded loudness/gain caching.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GainCacheKey {
    /// Track identity (provider/source or local file id).
    pub track_key: String,
    /// Content fingerprint (digest/mtime+size token).
    pub content_fingerprint: String,
    /// File size in bytes.
    pub file_size: u64,
    /// Analysis schema version.
    pub analysis_version: u32,
    /// Analysis models version tag.
    pub models_version: String,
    /// Loudness algorithm version.
    pub loudness_version: u32,
    /// Target loudness in LUFS scaled by 1000 (fixed point for hashing).
    pub target_lufs_millis: i32,
    /// True-peak ceiling in dBTP scaled by 1000 (fixed point for hashing).
    pub true_peak_ceiling_millis: i32,
    /// Gain algorithm version.
    pub gain_algorithm_version: u32,
}

impl GainCacheKey {
    /// Builds a gain cache key with default target/ceiling parameters and current versions.
    #[must_use]
    pub fn new(
        track_key: impl Into<String>,
        content_fingerprint: impl Into<String>,
        file_size: u64,
        analysis_version: u32,
        models_version: impl Into<String>,
        loudness_version: u32,
    ) -> Self {
        let params = GainParams::default();
        Self {
            track_key: track_key.into(),
            content_fingerprint: content_fingerprint.into(),
            file_size,
            analysis_version,
            models_version: models_version.into(),
            loudness_version,
            target_lufs_millis: (params.target_lufs * 1000.0).round() as i32,
            true_peak_ceiling_millis: (params.true_peak_ceiling_dbtp * 1000.0).round() as i32,
            gain_algorithm_version: GAIN_ALGORITHM_VERSION,
        }
    }

    /// Overrides target/ceiling parameters in the key.
    #[must_use]
    pub fn with_parameters(mut self, params: &GainParams) -> Self {
        self.target_lufs_millis = (params.target_lufs * 1000.0).round() as i32;
        self.true_peak_ceiling_millis = (params.true_peak_ceiling_dbtp * 1000.0).round() as i32;
        self
    }
}

/// Cached loudness measurement + gain plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CachedGain {
    /// Measurement (loudness fields as persisted by analysis or lazy measurement).
    pub measurement: LoudnessMeasurement,
    /// Computed deterministic gain plan.
    pub plan: GainPlan,
}

impl CachedGain {
    /// Builds a cached entry from a measurement and plan.
    #[must_use]
    pub fn new(measurement: LoudnessMeasurement, plan: GainPlan) -> Self {
        Self { measurement, plan }
    }

    /// Linear gain convenience accessor.
    #[must_use]
    pub fn gain_linear(&self) -> f32 {
        self.plan.gain_linear
    }
}

/// Snapshot of gain cache diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GainCacheStats {
    /// Successful lookups.
    pub hits: u64,
    /// Failed lookups.
    pub misses: u64,
    /// Entries evicted by the bounded LRU.
    pub evictions: u64,
    /// Current number of entries.
    pub entries: usize,
    /// Maximum entries.
    pub capacity: usize,
}

/// Thread-safe bounded deterministic LRU cache for normalized gains.
#[derive(Debug)]
pub struct GainCache {
    inner: Mutex<GainCacheInner>,
    capacity: usize,
}

#[derive(Debug)]
struct GainCacheInner {
    entries: HashMap<GainCacheKey, Arc<CachedGain>>,
    order: VecDeque<GainCacheKey>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl Default for GainCache {
    fn default() -> Self {
        Self::new(GAIN_CACHE_DEFAULT_CAPACITY)
    }
}

impl GainCache {
    /// Creates a bounded LRU gain cache (minimum capacity 1).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(GainCacheInner {
                entries: HashMap::new(),
                order: VecDeque::new(),
                hits: 0,
                misses: 0,
                evictions: 0,
            }),
            capacity: capacity.max(1),
        }
    }

    /// Looks up a cached gain, updating LRU order and hit/miss counters.
    pub fn get(&self, key: &GainCacheKey) -> Option<Arc<CachedGain>> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let value = inner.entries.get(key).cloned();
        match value {
            Some(entry) => {
                inner.hits = inner.hits.saturating_add(1);
                if let Some(index) = inner.order.iter().position(|entry| entry == key) {
                    inner.order.remove(index);
                }
                inner.order.push_back(key.clone());
                Some(entry)
            }
            None => {
                inner.misses = inner.misses.saturating_add(1);
                None
            }
        }
    }

    /// Inserts a cached gain, evicting the least-recently-used entry beyond capacity.
    pub fn insert(&self, key: GainCacheKey, entry: Arc<CachedGain>) {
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
        inner.entries.insert(key.clone(), entry);
        inner.order.push_back(key);
    }

    /// Returns a cached entry or computes/stores it.
    pub fn get_or_insert_with<F>(&self, key: GainCacheKey, compute: F) -> Arc<CachedGain>
    where
        F: FnOnce() -> CachedGain,
    {
        if let Some(entry) = self.get(&key) {
            return entry;
        }
        let entry = Arc::new(compute());
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = inner.entries.get(&key) {
            return Arc::clone(existing);
        }
        while inner.entries.len() >= self.capacity {
            let Some(oldest) = inner.order.pop_front() else {
                break;
            };
            if inner.entries.remove(&oldest).is_some() {
                inner.evictions = inner.evictions.saturating_add(1);
            }
        }
        inner.entries.insert(key.clone(), Arc::clone(&entry));
        inner.order.push_back(key);
        entry
    }

    /// Clears all entries.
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

    /// Diagnostics snapshot.
    #[must_use]
    pub fn stats(&self) -> GainCacheStats {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        GainCacheStats {
            hits: inner.hits,
            misses: inner.misses,
            evictions: inner.evictions,
            entries: inner.entries.len(),
            capacity: self.capacity,
        }
    }

    /// Exports entries sorted deterministically by key for optional JSON persistence.
    #[must_use]
    pub fn snapshot_entries(&self) -> Vec<(GainCacheKey, CachedGain)> {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut entries: Vec<(GainCacheKey, CachedGain)> = inner
            .entries
            .iter()
            .map(|(key, value)| (key.clone(), value.as_ref().clone()))
            .collect();
        entries.sort_by(|left, right| {
            left.0
                .track_key
                .cmp(&right.0.track_key)
                .then_with(|| left.0.content_fingerprint.cmp(&right.0.content_fingerprint))
                .then_with(|| left.0.file_size.cmp(&right.0.file_size))
                .then_with(|| left.0.analysis_version.cmp(&right.0.analysis_version))
                .then_with(|| left.0.models_version.cmp(&right.0.models_version))
                .then_with(|| left.0.loudness_version.cmp(&right.0.loudness_version))
                .then_with(|| left.0.target_lufs_millis.cmp(&right.0.target_lufs_millis))
                .then_with(|| {
                    left.0
                        .true_peak_ceiling_millis
                        .cmp(&right.0.true_peak_ceiling_millis)
                })
                .then_with(|| {
                    left.0
                        .gain_algorithm_version
                        .cmp(&right.0.gain_algorithm_version)
                })
        });
        entries.truncate(self.capacity);
        entries
    }
}

/// Serializable validated persisted gain-cache file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GainCacheFile {
    /// Cache file schema version.
    pub schema_version: u32,
    /// Cached entries.
    #[serde(default)]
    pub entries: Vec<GainCacheRecord>,
}

/// One serialized key/value pair in a persisted gain cache.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GainCacheRecord {
    /// Cache key.
    pub key: GainCacheKey,
    /// Cached measurement/gain plan.
    pub value: CachedGain,
}

fn push_json_string(out: &mut String, value: &str) {
    use std::fmt::Write as _;
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_json_option_f32(out: &mut String, value: Option<f32>) {
    use std::fmt::Write as _;
    match value.filter(|value| value.is_finite()) {
        Some(value) => {
            let _ = write!(out, "{value}");
        }
        None => out.push_str("null"),
    }
}

fn serialize_gain_cache_file(file: &GainCacheFile) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"schema_version\":{},\"entries\":[",
        file.schema_version
    );
    for (index, record) in file.entries.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"key\":{\"track_key\":");
        push_json_string(&mut out, &record.key.track_key);
        out.push_str(",\"content_fingerprint\":");
        push_json_string(&mut out, &record.key.content_fingerprint);
        let _ = write!(
            out,
            ",\"file_size\":{},\"analysis_version\":{},\"models_version\":",
            record.key.file_size, record.key.analysis_version
        );
        push_json_string(&mut out, &record.key.models_version);
        let _ = write!(
            out,
            ",\"loudness_version\":{},\"target_lufs_millis\":{},\"true_peak_ceiling_millis\":{},\"gain_algorithm_version\":{}}}",
            record.key.loudness_version,
            record.key.target_lufs_millis,
            record.key.true_peak_ceiling_millis,
            record.key.gain_algorithm_version
        );
        out.push_str(",\"value\":{\"measurement\":{\"integrated_lufs\":");
        push_json_option_f32(&mut out, record.value.measurement.integrated_lufs);
        out.push_str(",\"true_peak_dbfs\":");
        push_json_option_f32(&mut out, record.value.measurement.true_peak_dbfs);
        out.push_str(",\"sample_peak_dbfs\":");
        push_json_option_f32(&mut out, record.value.measurement.sample_peak_dbfs);
        let _ = write!(
            out,
            ",\"algorithm_version\":{}}},\"plan\":{{\"gain_linear\":{},\"gain_db\":{},\"source\":",
            record.value.measurement.algorithm_version,
            record.value.plan.gain_linear,
            record.value.plan.gain_db
        );
        push_json_string(
            &mut out,
            match record.value.plan.source {
                GainSource::Loudness => "loudness",
                GainSource::LegacyFallback => "legacy_fallback",
            },
        );
        let _ = write!(
            out,
            ",\"version\":{},\"integrated_lufs\":",
            record.value.plan.version
        );
        push_json_option_f32(&mut out, record.value.plan.integrated_lufs);
        out.push_str(",\"true_peak_dbfs\":");
        push_json_option_f32(&mut out, record.value.plan.true_peak_dbfs);
        out.push_str(",\"predicted_true_peak_dbfs\":");
        push_json_option_f32(&mut out, record.value.plan.predicted_true_peak_dbfs);
        out.push_str("}}}");
    }
    out.push_str("]}");
    out
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            position: 0,
        }
    }

    fn skip_whitespace(&mut self) {
        while self.position < self.bytes.len()
            && matches!(self.bytes[self.position], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.position += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        self.skip_whitespace();
        match self.peek() {
            Some(byte) if byte == expected => {
                self.position += 1;
                Ok(())
            }
            Some(byte) => Err(format!(
                "expected '{}' at offset {}, found '{}'",
                expected as char, self.position, byte as char
            )),
            None => Err(format!(
                "unexpected end of JSON while expecting '{}'",
                expected as char
            )),
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut value = String::new();
        while self.position < self.bytes.len() {
            let byte = self.bytes[self.position];
            self.position += 1;
            match byte {
                b'"' => return Ok(value),
                b'\\' => {
                    if self.position >= self.bytes.len() {
                        return Err("unterminated escape".to_owned());
                    }
                    let escaped = self.bytes[self.position];
                    self.position += 1;
                    match escaped {
                        b'"' => value.push('"'),
                        b'\\' => value.push('\\'),
                        b'/' => value.push('/'),
                        b'b' => value.push('\u{0008}'),
                        b'f' => value.push('\u{000c}'),
                        b'n' => value.push('\n'),
                        b'r' => value.push('\r'),
                        b't' => value.push('\t'),
                        b'u' => {
                            if self.position + 4 > self.bytes.len() {
                                return Err("truncated unicode escape".to_owned());
                            }
                            let hex =
                                std::str::from_utf8(&self.bytes[self.position..self.position + 4])
                                    .map_err(|_| "invalid unicode escape".to_owned())?;
                            let code = u32::from_str_radix(hex, 16)
                                .map_err(|_| "invalid unicode escape".to_owned())?;
                            self.position += 4;
                            value.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        }
                        other => return Err(format!("invalid escape byte {}", other as char)),
                    }
                }
                byte if byte < 0x80 => value.push(byte as char),
                _ => {
                    // Decode one UTF-8 scalar from the remaining bytes.
                    let start = self.position - 1;
                    let width = match byte {
                        0xC0..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        0xF0..=0xF7 => 4,
                        _ => return Err("invalid UTF-8 in JSON string".to_owned()),
                    };
                    if start + width > self.bytes.len() {
                        return Err("truncated UTF-8 in JSON string".to_owned());
                    }
                    let chunk = std::str::from_utf8(&self.bytes[start..start + width])
                        .map_err(|_| "invalid UTF-8 in JSON string".to_owned())?;
                    value.push_str(chunk);
                    self.position = start + width;
                }
            }
        }
        Err("unterminated string".to_owned())
    }

    fn parse_number_token(&mut self) -> Result<&'a str, String> {
        self.skip_whitespace();
        let start = self.position;
        while self.position < self.bytes.len() {
            let byte = self.bytes[self.position];
            if byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.position += 1;
            } else {
                break;
            }
        }
        if start == self.position {
            return Err(format!("expected number at offset {start}"));
        }
        std::str::from_utf8(&self.bytes[start..self.position])
            .map_err(|_| "invalid number".to_owned())
    }

    fn parse_u64(&mut self) -> Result<u64, String> {
        self.parse_number_token()?
            .parse::<u64>()
            .map_err(|_| "invalid unsigned integer".to_owned())
    }

    fn parse_u32(&mut self) -> Result<u32, String> {
        self.parse_number_token()?
            .parse::<u32>()
            .map_err(|_| "invalid u32".to_owned())
    }

    fn parse_i32(&mut self) -> Result<i32, String> {
        self.parse_number_token()?
            .parse::<i32>()
            .map_err(|_| "invalid i32".to_owned())
    }

    fn parse_f32(&mut self) -> Result<f32, String> {
        self.parse_number_token()?
            .parse::<f32>()
            .map_err(|_| "invalid f32".to_owned())
    }

    fn parse_option_f32(&mut self) -> Result<Option<f32>, String> {
        self.skip_whitespace();
        if self.bytes[self.position..].starts_with(b"null") {
            self.position += 4;
            Ok(None)
        } else {
            Ok(Some(self.parse_f32()?))
        }
    }

    fn skip_value(&mut self) -> Result<(), String> {
        self.skip_whitespace();
        match self.peek() {
            Some(b'"') => {
                let _ = self.parse_string()?;
                Ok(())
            }
            Some(b'{') => {
                self.position += 1;
                self.skip_whitespace();
                if self.peek() == Some(b'}') {
                    self.position += 1;
                    return Ok(());
                }
                loop {
                    let _ = self.parse_string()?;
                    self.expect(b':')?;
                    self.skip_value()?;
                    self.skip_whitespace();
                    match self.peek() {
                        Some(b',') => {
                            self.position += 1;
                        }
                        Some(b'}') => {
                            self.position += 1;
                            return Ok(());
                        }
                        _ => return Err("malformed JSON object".to_owned()),
                    }
                }
            }
            Some(b'[') => {
                self.position += 1;
                self.skip_whitespace();
                if self.peek() == Some(b']') {
                    self.position += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value()?;
                    self.skip_whitespace();
                    match self.peek() {
                        Some(b',') => {
                            self.position += 1;
                        }
                        Some(b']') => {
                            self.position += 1;
                            return Ok(());
                        }
                        _ => return Err("malformed JSON array".to_owned()),
                    }
                }
            }
            Some(_) => {
                if self.bytes[self.position..].starts_with(b"true") {
                    self.position += 4;
                } else if self.bytes[self.position..].starts_with(b"false") {
                    self.position += 5;
                } else if self.bytes[self.position..].starts_with(b"null") {
                    self.position += 4;
                } else {
                    let _ = self.parse_number_token()?;
                }
                Ok(())
            }
            None => Err("unexpected end of JSON".to_owned()),
        }
    }

    fn parse_key(&mut self) -> Result<GainCacheKey, String> {
        self.expect(b'{')?;
        let mut track_key = None;
        let mut content_fingerprint = None;
        let mut file_size = None;
        let mut analysis_version = None;
        let mut models_version = None;
        let mut loudness_version = None;
        let mut target_lufs_millis = None;
        let mut true_peak_ceiling_millis = None;
        let mut gain_algorithm_version = None;
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            return Err("empty gain cache key".to_owned());
        }
        loop {
            let field = self.parse_string()?;
            self.expect(b':')?;
            match field.as_str() {
                "track_key" => track_key = Some(self.parse_string()?),
                "content_fingerprint" => content_fingerprint = Some(self.parse_string()?),
                "file_size" => file_size = Some(self.parse_u64()?),
                "analysis_version" => analysis_version = Some(self.parse_u32()?),
                "models_version" => models_version = Some(self.parse_string()?),
                "loudness_version" => loudness_version = Some(self.parse_u32()?),
                "target_lufs_millis" => target_lufs_millis = Some(self.parse_i32()?),
                "true_peak_ceiling_millis" => true_peak_ceiling_millis = Some(self.parse_i32()?),
                "gain_algorithm_version" => gain_algorithm_version = Some(self.parse_u32()?),
                _ => self.skip_value()?,
            }
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b'}') => {
                    self.position += 1;
                    break;
                }
                _ => return Err("malformed gain cache key".to_owned()),
            }
        }
        Ok(GainCacheKey {
            track_key: track_key.ok_or("missing track_key")?,
            content_fingerprint: content_fingerprint.ok_or("missing content_fingerprint")?,
            file_size: file_size.ok_or("missing file_size")?,
            analysis_version: analysis_version.ok_or("missing analysis_version")?,
            models_version: models_version.ok_or("missing models_version")?,
            loudness_version: loudness_version.ok_or("missing loudness_version")?,
            target_lufs_millis: target_lufs_millis.ok_or("missing target_lufs_millis")?,
            true_peak_ceiling_millis: true_peak_ceiling_millis
                .ok_or("missing true_peak_ceiling_millis")?,
            gain_algorithm_version: gain_algorithm_version
                .ok_or("missing gain_algorithm_version")?,
        })
    }

    fn parse_measurement(&mut self) -> Result<LoudnessMeasurement, String> {
        self.expect(b'{')?;
        let mut measurement = LoudnessMeasurement::default();
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.position += 1;
            return Ok(measurement);
        }
        loop {
            let field = self.parse_string()?;
            self.expect(b':')?;
            match field.as_str() {
                "integrated_lufs" => measurement.integrated_lufs = self.parse_option_f32()?,
                "true_peak_dbfs" => measurement.true_peak_dbfs = self.parse_option_f32()?,
                "sample_peak_dbfs" => measurement.sample_peak_dbfs = self.parse_option_f32()?,
                "algorithm_version" => measurement.algorithm_version = self.parse_u32()?,
                _ => self.skip_value()?,
            }
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b'}') => {
                    self.position += 1;
                    break;
                }
                _ => return Err("malformed measurement object".to_owned()),
            }
        }
        Ok(measurement)
    }

    fn parse_plan(&mut self) -> Result<GainPlan, String> {
        self.expect(b'{')?;
        let mut gain_linear = None;
        let mut gain_db = None;
        let mut source = None;
        let mut version = None;
        let mut integrated_lufs = None;
        let mut true_peak_dbfs = None;
        let mut predicted_true_peak_dbfs = None;
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            return Err("empty gain plan".to_owned());
        }
        loop {
            let field = self.parse_string()?;
            self.expect(b':')?;
            match field.as_str() {
                "gain_linear" => gain_linear = Some(self.parse_f32()?),
                "gain_db" => gain_db = Some(self.parse_f32()?),
                "source" => {
                    source = Some(match self.parse_string()?.as_str() {
                        "loudness" => GainSource::Loudness,
                        "legacy_fallback" => GainSource::LegacyFallback,
                        other => return Err(format!("unknown gain source {other}")),
                    });
                }
                "version" => version = Some(self.parse_u32()?),
                "integrated_lufs" => integrated_lufs = self.parse_option_f32()?,
                "true_peak_dbfs" => true_peak_dbfs = self.parse_option_f32()?,
                "predicted_true_peak_dbfs" => predicted_true_peak_dbfs = self.parse_option_f32()?,
                _ => self.skip_value()?,
            }
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b'}') => {
                    self.position += 1;
                    break;
                }
                _ => return Err("malformed gain plan object".to_owned()),
            }
        }
        Ok(GainPlan {
            gain_linear: gain_linear.ok_or("missing gain_linear")?,
            gain_db: gain_db.ok_or("missing gain_db")?,
            source: source.ok_or("missing gain source")?,
            version: version.ok_or("missing gain version")?,
            integrated_lufs,
            true_peak_dbfs,
            predicted_true_peak_dbfs,
        })
    }

    fn parse_value(&mut self) -> Result<CachedGain, String> {
        self.expect(b'{')?;
        let mut measurement = None;
        let mut plan = None;
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            return Err("empty cached gain".to_owned());
        }
        loop {
            let field = self.parse_string()?;
            self.expect(b':')?;
            match field.as_str() {
                "measurement" => measurement = Some(self.parse_measurement()?),
                "plan" => plan = Some(self.parse_plan()?),
                _ => self.skip_value()?,
            }
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b'}') => {
                    self.position += 1;
                    break;
                }
                _ => return Err("malformed cached gain object".to_owned()),
            }
        }
        Ok(CachedGain::new(
            measurement.ok_or("missing measurement")?,
            plan.ok_or("missing plan")?,
        ))
    }

    fn parse_record(&mut self) -> Result<GainCacheRecord, String> {
        self.expect(b'{')?;
        let mut key = None;
        let mut value = None;
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            return Err("empty gain cache record".to_owned());
        }
        loop {
            let field = self.parse_string()?;
            self.expect(b':')?;
            match field.as_str() {
                "key" => key = Some(self.parse_key()?),
                "value" => value = Some(self.parse_value()?),
                _ => self.skip_value()?,
            }
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b'}') => {
                    self.position += 1;
                    break;
                }
                _ => return Err("malformed gain cache record".to_owned()),
            }
        }
        Ok(GainCacheRecord {
            key: key.ok_or("missing key")?,
            value: value.ok_or("missing value")?,
        })
    }

    fn parse_entries(&mut self) -> Result<Vec<GainCacheRecord>, String> {
        self.expect(b'[')?;
        let mut entries = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b']') {
            self.position += 1;
            return Ok(entries);
        }
        loop {
            entries.push(self.parse_record()?);
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b']') => {
                    self.position += 1;
                    break;
                }
                _ => return Err("malformed entries array".to_owned()),
            }
        }
        Ok(entries)
    }
}

fn parse_gain_cache_file(text: &str) -> Result<GainCacheFile, String> {
    let mut parser = JsonParser::new(text);
    parser.expect(b'{')?;
    let mut schema_version = None;
    let mut entries = Vec::new();
    parser.skip_whitespace();
    if parser.peek() == Some(b'}') {
        parser.position += 1;
    } else {
        loop {
            let field = parser.parse_string()?;
            parser.expect(b':')?;
            match field.as_str() {
                "schema_version" => schema_version = Some(parser.parse_u32()?),
                "entries" => entries = parser.parse_entries()?,
                _ => parser.skip_value()?,
            }
            parser.skip_whitespace();
            match parser.peek() {
                Some(b',') => {
                    parser.position += 1;
                }
                Some(b'}') => {
                    parser.position += 1;
                    break;
                }
                _ => return Err("malformed gain cache root".to_owned()),
            }
        }
    }
    parser.skip_whitespace();
    if parser.position < parser.bytes.len() {
        return Err("trailing data after gain cache JSON".to_owned());
    }
    Ok(GainCacheFile {
        schema_version: schema_version.ok_or("missing schema_version")?,
        entries,
    })
}

/// Atomically writes a bounded, versioned gain-cache JSON file.
///
/// Returns an error when the serialized cache exceeds [`GAIN_CACHE_MAX_FILE_BYTES`].
pub fn write_gain_cache_file(path: &Path, cache: &GainCache) -> std::io::Result<()> {
    let file = GainCacheFile {
        schema_version: party_core::autodj::GAIN_CACHE_SCHEMA_VERSION,
        entries: cache
            .snapshot_entries()
            .into_iter()
            .filter(|(_, value)| {
                value.plan.gain_linear.is_finite() && value.plan.gain_db.is_finite()
            })
            .map(|(key, value)| GainCacheRecord { key, value })
            .collect(),
    };
    let text = serialize_gain_cache_file(&file);
    if text.len() as u64 > GAIN_CACHE_MAX_FILE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "gain cache exceeds size cap",
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut temp_name = path.as_os_str().to_os_string();
    temp_name.push(".tmp");
    let temp = std::path::PathBuf::from(temp_name);
    std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, path))
}

/// Loads a validated versioned gain-cache JSON file into `cache`, skipping invalid entries.
///
/// Returns the number of accepted entries. Missing files return `Ok(0)`; oversized or
/// malformed files return an error without touching the cache.
pub fn read_gain_cache_file(path: &Path, cache: &GainCache) -> Result<usize, String> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.to_string()),
    };
    if metadata.len() > GAIN_CACHE_MAX_FILE_BYTES {
        return Err("gain cache file exceeds size cap".to_owned());
    }
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let file = parse_gain_cache_file(&text)?;
    if file.schema_version != party_core::autodj::GAIN_CACHE_SCHEMA_VERSION {
        return Err(format!(
            "unsupported gain cache schema {}",
            file.schema_version
        ));
    }
    let mut accepted = 0;
    for record in file.entries {
        if !record.value.plan.gain_linear.is_finite()
            || !(0.01..=8.0).contains(&record.value.plan.gain_linear)
        {
            continue;
        }
        if record
            .value
            .measurement
            .integrated_lufs
            .is_some_and(|value| !value.is_finite())
            || record
                .value
                .measurement
                .true_peak_dbfs
                .is_some_and(|value| !value.is_finite())
        {
            continue;
        }
        cache.insert(record.key, Arc::new(record.value));
        accepted += 1;
    }
    Ok(accepted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_interleaved(
        sample_rate: u32,
        channels: usize,
        frequency_hz: f64,
        peak_amplitude: f64,
        frames: usize,
    ) -> Vec<f32> {
        let mut samples = Vec::with_capacity(frames * channels);
        for frame in 0..frames {
            let t = frame as f64 / f64::from(sample_rate);
            let value = (2.0 * std::f64::consts::PI * frequency_hz * t).sin() * peak_amplitude;
            for _ in 0..channels {
                samples.push(value as f32);
            }
        }
        samples
    }

    #[test]
    fn k_weighting_matches_reference_48khz_coefficients() {
        let shelf = k_weight_shelf(48_000.0);
        assert!((shelf.b0 - 1.535_124_8).abs() < 1e-4);
        assert!((shelf.b1 - (-2.691_696_2)).abs() < 1e-4);
        assert!((shelf.b2 - 1.198_392_9).abs() < 1e-4);
        assert!((shelf.a1 - (-1.690_659_3)).abs() < 1e-4);
        assert!((shelf.a2 - 0.732_480_8).abs() < 1e-4);
        let highpass = k_weight_highpass(48_000.0);
        assert!((highpass.b0 - 0.995_045_6).abs() < 1e-4);
        assert!((highpass.b1 - (-1.990_091_2)).abs() < 1e-4);
        assert!((highpass.a1 - (-1.990_047_9)).abs() < 1e-4);
    }

    #[test]
    fn stereo_1khz_reference_sine_measures_expected_lufs() {
        // EBU Tech 3341-style stereo 1 kHz sine at -23 dBFS peak reads ~-23 LUFS with the
        // BS.1770 K-weighting (~+0.65 dB at 1 kHz for a stereo pair).
        let amplitude = 10.0_f64.powf(-23.0 / 20.0);
        let samples = sine_interleaved(48_000, 2, 1000.0, amplitude, 48_000 * 2);
        let measurement = LoudnessMeter::measure_interleaved(48_000, 2, &samples);
        let integrated = measurement.integrated_lufs.expect("integrated loudness");
        assert!(
            (integrated - (-23.0)).abs() < 0.2,
            "expected ~-23 LUFS, got {integrated}"
        );
        assert_eq!(measurement.algorithm_version, LOUDNESS_ALGORITHM_VERSION);
        let true_peak = measurement.true_peak_dbfs.expect("true peak");
        let expected_peak = 20.0 * amplitude.log10();
        assert!(
            (true_peak - expected_peak as f32).abs() < 0.3,
            "true peak {true_peak} vs expected {expected_peak}"
        );
    }

    #[test]
    fn mono_reference_and_silence_short_clip_and_nonfinite_handling() {
        let samples = sine_interleaved(48_000, 1, 1000.0, 0.1, 48_000);
        let mono = LoudnessMeter::measure_interleaved(48_000, 1, &samples);
        let lufs = mono.integrated_lufs.expect("mono integrated");
        assert!(lufs.is_finite() && lufs < -20.0);
        assert!(mono.true_peak_dbfs.is_some());
        assert!(mono.sample_peak_dbfs.is_some());

        // Silence is measured safely without NaN/Inf.
        let silent = vec![0.0_f32; 48_000 * 2];
        let silence = LoudnessMeter::measure_interleaved(48_000, 2, &silent);
        assert_eq!(silence.integrated_lufs, None);
        assert_eq!(silence.true_peak_dbfs, None);
        assert_eq!(silence.sample_peak_dbfs, None);

        // Short clips (< 400 ms) are insufficient for an integrated block.
        let short = sine_interleaved(48_000, 2, 1000.0, 0.2, 48_000 / 4);
        let short_measurement = LoudnessMeter::measure_interleaved(48_000, 2, &short);
        assert_eq!(short_measurement.integrated_lufs, None);
        assert!(short_measurement.sample_peak_dbfs.is_some());

        // Non-finite samples are sanitized to zero.
        let nan_samples = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.1];
        let mut meter = LoudnessMeter::new(48_000, 2);
        meter.push_interleaved(&nan_samples);
        let measurement = meter.finish();
        assert!(measurement.integrated_lufs.is_none());
        assert!(
            measurement
                .true_peak_dbfs
                .is_none_or(|value| value.is_finite())
        );
    }

    #[test]
    fn gating_ignores_silent_and_quiet_blocks() {
        // Loud block followed by longer silence and a quiet block; relative/absolute gating must
        // ignore the quiet block, keeping integrated loudness near the loud section.
        let amplitude = 10.0_f64.powf(-23.0 / 20.0);
        let loud = sine_interleaved(48_000, 2, 1000.0, amplitude, 48_000 * 2);
        let quiet_amp = amplitude * 0.01;
        let quiet = sine_interleaved(48_000, 2, 1000.0, quiet_amp, 48_000 * 2);
        let silence = vec![0.0_f32; 48_000 * 2 * 2];
        let mut all = Vec::new();
        all.extend_from_slice(&loud);
        all.extend_from_slice(&silence);
        all.extend_from_slice(&quiet);
        let measurement = LoudnessMeter::measure_interleaved(48_000, 2, &all);
        let lufs = measurement.integrated_lufs.expect("gated integrated");
        assert!(
            (lufs - (-23.0)).abs() < 0.5,
            "gated loudness should stay near -23 LUFS, got {lufs}"
        );
    }

    #[test]
    fn true_peak_detects_inter_sample_peak_above_sample_peak() {
        // fs/4 sine with phase offset produces inter-sample peaks above the sampled values.
        let sample_rate = 48_000_u32;
        let mut samples = Vec::new();
        for frame in 0..4_800 {
            let phase = std::f64::consts::FRAC_PI_4
                + 2.0 * std::f64::consts::PI * 12_000.0 * frame as f64 / f64::from(sample_rate);
            let value = phase.sin() * 0.98;
            samples.push(value as f32);
            samples.push(value as f32);
        }
        let mut sample_peak = 0.0_f32;
        for &sample in &samples {
            sample_peak = sample_peak.max(sample.abs());
        }
        let mut meter = TruePeakMeter::new(sample_rate, 2);
        meter.push_interleaved(&samples);
        meter.flush();
        let true_peak = meter.true_peak_linear();
        assert!(meter.sample_peak_linear() > 0.0);
        assert!(
            true_peak >= meter.sample_peak_linear() - 1e-4,
            "true peak {true_peak} should at least match sample peak {sample_peak}"
        );
        assert!(
            true_peak > 0.98,
            "inter-sample peak should approach envelope 0.98, got {true_peak}"
        );
    }

    #[test]
    fn gain_plan_clamps_corrects_caps_and_falls_back_to_legacy() {
        let measurement = LoudnessMeasurement {
            integrated_lufs: Some(-23.0),
            true_peak_dbfs: Some(-12.0),
            sample_peak_dbfs: Some(-12.2),
            algorithm_version: LOUDNESS_ALGORITHM_VERSION,
        };
        let plan = calculate_gain_plan(&measurement, None, None);
        assert_eq!(plan.source, GainSource::Loudness);
        // Target -16 from -23 => +6 dB max boost (not +7), with sufficient peak headroom.
        assert!((plan.gain_db - 6.0).abs() < 1e-3);
        assert!((plan.gain_linear - 10_f32.powf(6.0 / 20.0)).abs() < 1e-3);
        assert!(plan.predicted_true_peak_dbfs.unwrap() <= -1.5 + 1e-3);

        // Very quiet material clamps to the +6 dB correction (below the linear 2.0 cap).
        let quiet = LoudnessMeasurement {
            integrated_lufs: Some(-40.0),
            true_peak_dbfs: Some(-30.0),
            sample_peak_dbfs: None,
            algorithm_version: LOUDNESS_ALGORITHM_VERSION,
        };
        let plan = calculate_gain_plan(&quiet, None, None);
        assert!(plan.gain_linear <= LOUDNESS_GAIN_LINEAR_MAX + 1e-5);
        assert!((plan.gain_db - LOUDNESS_MAX_BOOST_DB).abs() < 1e-3);
        assert!((plan.gain_linear - 10_f32.powf(LOUDNESS_MAX_BOOST_DB / 20.0)).abs() < 1e-4);

        // Loud material clamps cut to -9 dB then linear min 0.25 (and peak cap).
        let loud = LoudnessMeasurement {
            integrated_lufs: Some(-5.0),
            true_peak_dbfs: Some(-0.5),
            sample_peak_dbfs: None,
            algorithm_version: LOUDNESS_ALGORITHM_VERSION,
        };
        let plan = calculate_gain_plan(&loud, None, None);
        assert!(plan.gain_linear >= LOUDNESS_GAIN_LINEAR_MIN - 1e-5);
        assert!(plan.predicted_true_peak_dbfs.unwrap() <= -1.5 + 1e-3);

        // Peak headroom caps a boost even when integrated loudness is quiet.
        let peaky = LoudnessMeasurement {
            integrated_lufs: Some(-22.0),
            true_peak_dbfs: Some(-1.0),
            sample_peak_dbfs: Some(-1.2),
            algorithm_version: LOUDNESS_ALGORITHM_VERSION,
        };
        let plan = calculate_gain_plan(&peaky, None, None);
        assert!(
            plan.gain_db <= -0.5 + 1e-3,
            "predicted peak headroom must cap gain, got {}",
            plan.gain_db
        );

        // Legacy fallback mirrors the Master RMS/peak formula exactly for finite inputs.
        let unknown = LoudnessMeasurement::default();
        for (rms, peak) in [
            (None, None),
            (Some(-16.0), None),
            (Some(-30.0), None),
            (Some(-4.0), None),
            (Some(-30.0), Some(-1.0)),
            (Some(-30.0), Some(6.0)),
        ] {
            let plan = calculate_gain_plan(&unknown, rms, peak);
            assert_eq!(plan.source, GainSource::LegacyFallback);
            let expected = legacy_gain_linear(rms, peak);
            assert!((plan.gain_linear - expected).abs() < 1e-6);
        }
        assert_eq!(legacy_gain_linear(None, None), 1.0);
        assert_eq!(legacy_gain_linear(Some(-16.0), None), 1.0);
        assert!((legacy_gain_linear(Some(-30.0), None) - 1.5).abs() < 1e-5);
        assert!((legacy_gain_linear(Some(-4.0), None) - 10_f32.powf(-6.0 / 20.0)).abs() < 1e-4);
        assert!(
            (legacy_gain_linear(Some(-30.0), Some(-1.0)) - 10_f32.powf(-0.5 / 20.0)).abs() < 1e-4
        );
        assert!((legacy_gain_linear(Some(-30.0), Some(6.0)) - 0.5).abs() < 1e-5);
        // Invalid loudness falls back safely.
        let invalid = LoudnessMeasurement {
            integrated_lufs: Some(f32::NAN),
            true_peak_dbfs: Some(f32::INFINITY),
            sample_peak_dbfs: Some(-2.0),
            algorithm_version: LOUDNESS_ALGORITHM_VERSION,
        };
        let plan = calculate_gain_plan(&invalid, Some(-16.0), None);
        assert_eq!(plan.source, GainSource::LegacyFallback);
        assert!((plan.gain_linear - 1.0).abs() < 1e-5);
    }

    #[test]
    fn gain_cache_is_bounded_and_key_changes_invalidate() {
        let key = GainCacheKey::new(
            "local:a",
            "digest",
            100,
            2,
            "models-v1",
            LOUDNESS_ALGORITHM_VERSION,
        );
        let measurement = LoudnessMeasurement {
            integrated_lufs: Some(-18.0),
            true_peak_dbfs: Some(-2.0),
            sample_peak_dbfs: Some(-2.2),
            algorithm_version: LOUDNESS_ALGORITHM_VERSION,
        };
        let plan = calculate_gain_plan(&measurement, None, None);
        let entry = Arc::new(CachedGain::new(measurement.clone(), plan.clone()));
        let cache = GainCache::new(2);
        cache.insert(key.clone(), Arc::clone(&entry));
        let hit = cache.get(&key).expect("hit");
        assert_eq!(hit.gain_linear(), entry.gain_linear());
        let stats = cache.stats();
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.entries, 1);

        // Any key component change invalidates the lookup.
        let mut changed = key.clone();
        changed.file_size += 1;
        assert!(cache.get(&changed).is_none());
        let mut version = key.clone();
        version.loudness_version += 1;
        assert_ne!(key, version);
        let mut target = key.clone();
        target.target_lufs_millis -= 500;
        assert_ne!(key, target);

        // Bounds and evictions.
        cache.insert(changed.clone(), Arc::clone(&entry));
        let mut third = key.clone();
        third.track_key = "local:b".to_owned();
        cache.insert(third.clone(), Arc::clone(&entry));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.stats().evictions, 1);
        assert!(cache.get(&key).is_none(), "LRU key should be evicted");
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn gain_cache_json_round_trip_is_validated_and_bounded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("loudness-gains.v1.json");
        let cache = GainCache::new(8);
        let measurement = LoudnessMeasurement {
            integrated_lufs: Some(-20.0),
            true_peak_dbfs: Some(-2.0),
            sample_peak_dbfs: Some(-2.1),
            algorithm_version: LOUDNESS_ALGORITHM_VERSION,
        };
        let plan = calculate_gain_plan(&measurement, None, None);
        let key = GainCacheKey::new("track", "digest", 42, 2, "m", LOUDNESS_ALGORITHM_VERSION);
        cache.insert(key.clone(), Arc::new(CachedGain::new(measurement, plan)));
        write_gain_cache_file(&path, &cache).expect("write cache");
        assert!(path.is_file());

        let loaded = GainCache::new(8);
        let count = read_gain_cache_file(&path, &loaded).expect("read cache");
        assert_eq!(count, 1);
        assert_eq!(
            loaded.get(&key).expect("loaded key").gain_linear(),
            cache.get(&key).unwrap().gain_linear()
        );

        // Wrong schema is rejected without mutating the cache.
        let bad_path = dir.path().join("bad.json");
        std::fs::write(&bad_path, r#"{"schema_version":99,"entries":[]}"#).expect("write bad");
        assert!(read_gain_cache_file(&bad_path, &loaded).is_err());

        // Missing file is a harmless empty cache.
        let missing = GainCache::new(2);
        assert_eq!(
            read_gain_cache_file(&dir.path().join("missing.json"), &missing).expect("missing"),
            0
        );
    }
}
