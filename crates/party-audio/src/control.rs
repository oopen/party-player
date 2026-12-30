//! Precomputed control-rate automation curves shared by offline and live DSP renderers.

use std::sync::Arc;

use party_core::AutoDjMixMode;
use party_core::autodj::{
    DSP_ALGORITHM_VERSION, EFFECTS_VERSION, TransitionDecision, TransitionEffect,
};

use crate::automation::{Deck, TransitionAutomation};
use crate::effects::EFFECT_WET_FADE_OUT_SECS;

/// Default maximum control interval in frames (64 frames ~= 1.33 ms at 48 kHz).
pub const MAX_CONTROL_INTERVAL_FRAMES: u32 = 64;
/// Control interval target rate used to scale the interval by sample rate.
pub const CONTROL_INTERVAL_HZ: f64 = 750.0;

/// Returns the sample-rate-scaled control interval in frames (`1..=64`, 64 at 48 kHz).
#[must_use]
pub fn control_interval_frames(sample_rate: u32) -> u32 {
    let sample_rate = sample_rate.max(1);
    ((f64::from(sample_rate) / CONTROL_INTERVAL_HZ).round() as u32)
        .clamp(1, MAX_CONTROL_INTERVAL_FRAMES)
}

/// Preallocated control-rate tables for one transition at a fixed sample rate/channel layout.
///
/// The tables store gains, bass-swap shelf gains, filter cutoff/Q and effect wet envelopes at
/// `interval_frames` resolution. Offline rendering and live playback consume exactly these tables.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlCurves {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
    /// Control interval in frames.
    pub interval_frames: u32,
    /// Number of control points.
    pub point_count: usize,
    /// Outgoing gain envelope.
    pub outgoing_gain: Vec<f32>,
    /// Incoming gain envelope.
    pub incoming_gain: Vec<f32>,
    /// Outgoing bass-swap low-shelf gain in dB.
    pub bass_swap_out_db: Vec<f32>,
    /// Incoming bass-swap low-shelf gain in dB.
    pub bass_swap_in_db: Vec<f32>,
    /// Outgoing low-pass cutoff in Hz.
    pub low_pass_hz: Vec<f32>,
    /// Outgoing low-pass resonance Q.
    pub low_pass_q: Vec<f32>,
    /// Incoming high-pass cutoff in Hz.
    pub high_pass_hz: Vec<f32>,
    /// Incoming high-pass resonance Q.
    pub high_pass_q: Vec<f32>,
    /// General delay wet fade envelope.
    pub delay_fade: Vec<f32>,
    /// Reverb wet fade envelope.
    pub reverb_fade: Vec<f32>,
    /// Saturation wet fade envelope.
    pub saturation_fade: Vec<f32>,
    /// Riser wet fade envelope.
    pub riser_fade: Vec<f32>,
    /// DSP algorithm version that built these curves.
    pub dsp_version: u32,
    /// Effects algorithm version that built these curves.
    pub effects_version: u32,
    /// Total heap bytes used by the curve tables.
    pub memory_bytes: usize,
}

fn fade_for_window(timeline_secs: f64, start_secs: f64, end_secs: f64) -> f32 {
    if !timeline_secs.is_finite()
        || !start_secs.is_finite()
        || !end_secs.is_finite()
        || timeline_secs < start_secs
        || timeline_secs >= end_secs
    {
        return 0.0;
    }
    let remaining = end_secs - timeline_secs;
    if EFFECT_WET_FADE_OUT_SECS > 0.0 {
        (remaining / EFFECT_WET_FADE_OUT_SECS).clamp(0.0, 1.0) as f32
    } else {
        1.0
    }
}

impl ControlCurves {
    /// Builds preallocated control curves from a sanitized automation schedule.
    #[must_use]
    pub fn from_automation(
        automation: &TransitionAutomation,
        sample_rate: u32,
        channels: u16,
    ) -> Self {
        let sample_rate = sample_rate.clamp(1, crate::render::RENDERER_MAX_SAMPLE_RATE);
        let channels = channels.clamp(1, crate::render::RENDERER_MAX_CHANNELS);
        let interval_frames = control_interval_frames(sample_rate);
        let rate = f64::from(sample_rate);
        let horizon_secs = automation
            .outgoing_end_secs()
            .max(automation.incoming_play_at_secs() + automation.fade_in_secs())
            .max(0.0);
        let horizon_frames = (horizon_secs * rate).ceil().max(1.0) as u64;
        let point_count = (horizon_frames / u64::from(interval_frames)) as usize + 2;

        let mut curves = Self {
            sample_rate,
            channels,
            interval_frames,
            point_count,
            outgoing_gain: Vec::with_capacity(point_count),
            incoming_gain: Vec::with_capacity(point_count),
            bass_swap_out_db: Vec::with_capacity(point_count),
            bass_swap_in_db: Vec::with_capacity(point_count),
            low_pass_hz: Vec::with_capacity(point_count),
            low_pass_q: Vec::with_capacity(point_count),
            high_pass_hz: Vec::with_capacity(point_count),
            high_pass_q: Vec::with_capacity(point_count),
            delay_fade: Vec::with_capacity(point_count),
            reverb_fade: Vec::with_capacity(point_count),
            saturation_fade: Vec::with_capacity(point_count),
            riser_fade: Vec::with_capacity(point_count),
            dsp_version: DSP_ALGORITHM_VERSION,
            effects_version: EFFECTS_VERSION,
            memory_bytes: 0,
        };
        let low_pass_q = automation.filter_sweep_resonance_q().unwrap_or(1.0);
        let high_pass_q = automation.high_pass_resonance_q().unwrap_or(1.0);
        let default_low_pass = automation.filter_sweep_cutoff_hz(0.0).unwrap_or(20_000.0);
        let default_high_pass = automation.high_pass_cutoff_hz(0.0).unwrap_or(20_000.0);
        let delay_window = automation
            .delay()
            .map(|schedule| (schedule.window_start_secs, schedule.window_end_secs));
        let reverb_window = automation
            .reverb()
            .map(|schedule| (schedule.window_start_secs, schedule.window_end_secs));
        let saturation_window = automation
            .saturation()
            .map(|schedule| (schedule.window_start_secs, schedule.window_end_secs));
        let riser_window = automation
            .riser()
            .map(|schedule| (schedule.window_start_secs, schedule.window_end_secs));

        for point in 0..point_count {
            let frame = point as u64 * u64::from(interval_frames);
            let timeline = frame as f64 / rate;
            curves
                .outgoing_gain
                .push(automation.outgoing_gain_at(timeline));
            curves
                .incoming_gain
                .push(automation.incoming_gain_at(timeline));
            curves
                .bass_swap_out_db
                .push(automation.bass_swap_db(Deck::Outgoing, timeline));
            curves
                .bass_swap_in_db
                .push(automation.bass_swap_db(Deck::Incoming, timeline));
            curves.low_pass_hz.push(
                automation
                    .filter_sweep_cutoff_hz(timeline)
                    .unwrap_or(default_low_pass),
            );
            curves.low_pass_q.push(low_pass_q);
            curves.high_pass_hz.push(
                automation
                    .high_pass_cutoff_hz(timeline)
                    .unwrap_or(default_high_pass),
            );
            curves.high_pass_q.push(high_pass_q);
            curves.delay_fade.push(
                delay_window
                    .map(|(start, end)| fade_for_window(timeline, start, end))
                    .unwrap_or(0.0),
            );
            curves.reverb_fade.push(
                reverb_window
                    .map(|(start, end)| fade_for_window(timeline, start, end))
                    .unwrap_or(0.0),
            );
            curves.saturation_fade.push(
                saturation_window
                    .map(|(start, end)| fade_for_window(timeline, start, end))
                    .unwrap_or(0.0),
            );
            curves.riser_fade.push(
                riser_window
                    .map(|(start, end)| fade_for_window(timeline, start, end))
                    .unwrap_or(0.0),
            );
        }
        let memory_bytes = curves.table_bytes();
        curves.memory_bytes = memory_bytes;
        curves
    }

    fn table_bytes(&self) -> usize {
        (self.outgoing_gain.len()
            + self.incoming_gain.len()
            + self.bass_swap_out_db.len()
            + self.bass_swap_in_db.len()
            + self.low_pass_hz.len()
            + self.low_pass_q.len()
            + self.high_pass_hz.len()
            + self.high_pass_q.len()
            + self.delay_fade.len()
            + self.reverb_fade.len()
            + self.saturation_fade.len()
            + self.riser_fade.len())
            * std::mem::size_of::<f32>()
    }

    /// Samples a control curve at an absolute outgoing-timeline frame with linear interpolation.
    #[must_use]
    pub fn sample(curve: &[f32], frame: u64, interval_frames: u32) -> f32 {
        if curve.is_empty() {
            return 0.0;
        }
        let interval = u64::from(interval_frames.max(1));
        let index = (frame / interval) as usize;
        if index >= curve.len() {
            return *curve.last().unwrap_or(&0.0);
        }
        let next = (index + 1).min(curve.len() - 1);
        let fraction = ((frame % interval) as f32) / (interval as f32);
        let start = curve[index];
        let end = curve[next];
        let value = start + (end - start) * fraction;
        if value.is_finite() { value } else { start }
    }

    /// Samples the outgoing gain envelope at an absolute timeline frame.
    #[must_use]
    pub fn outgoing_gain_at_frame(&self, frame: u64) -> f32 {
        Self::sample(&self.outgoing_gain, frame, self.interval_frames)
    }

    /// Samples the incoming gain envelope at an absolute timeline frame.
    #[must_use]
    pub fn incoming_gain_at_frame(&self, frame: u64) -> f32 {
        Self::sample(&self.incoming_gain, frame, self.interval_frames)
    }

    /// Samples an arbitrary curve on these table parameters.
    #[must_use]
    pub fn sample_at(&self, curve: &[f32], frame: u64) -> f32 {
        Self::sample(curve, frame, self.interval_frames)
    }
}

fn fnv_write_bytes(state: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *state ^= u64::from(*byte);
        *state = state.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn fnv_write_u64(state: &mut u64, value: u64) {
    fnv_write_bytes(state, &value.to_le_bytes());
}

fn fnv_write_f32(state: &mut u64, value: f32) {
    let normalized = if value.is_finite() {
        if value == 0.0 { 0.0_f32 } else { value }
    } else {
        0.0
    };
    fnv_write_bytes(state, &normalized.to_bits().to_le_bytes());
}

fn fnv_write_f64(state: &mut u64, value: f64) {
    let normalized = if value.is_finite() {
        if value == 0.0 { 0.0_f64 } else { value }
    } else {
        0.0
    };
    fnv_write_bytes(state, &normalized.to_bits().to_le_bytes());
}

fn fnv_write_str(state: &mut u64, value: &str) {
    fnv_write_u64(state, value.len() as u64);
    fnv_write_bytes(state, value.as_bytes());
}

fn effect_digest(state: &mut u64, effect: &TransitionEffect) {
    match effect {
        TransitionEffect::BassSwap {
            low_shelf_hz,
            cut_db,
            swap_at_fraction,
        } => {
            fnv_write_u64(state, 1);
            fnv_write_f32(state, *low_shelf_hz);
            fnv_write_f32(state, *cut_db);
            fnv_write_f32(state, *swap_at_fraction);
        }
        TransitionEffect::FilterSweep {
            low_pass_start_hz,
            low_pass_end_hz,
        } => {
            fnv_write_u64(state, 2);
            fnv_write_u64(state, u64::from(*low_pass_start_hz));
            fnv_write_u64(state, u64::from(*low_pass_end_hz));
        }
        TransitionEffect::HighPassIn {
            high_pass_start_hz,
            high_pass_end_hz,
        } => {
            fnv_write_u64(state, 3);
            fnv_write_u64(state, u64::from(*high_pass_start_hz));
            fnv_write_u64(state, u64::from(*high_pass_end_hz));
        }
        TransitionEffect::EchoOut {
            delay_secs,
            feedback,
            wet_mix,
        } => {
            fnv_write_u64(state, 4);
            fnv_write_f32(state, *delay_secs);
            fnv_write_f32(state, *feedback);
            fnv_write_f32(state, *wet_mix);
        }
        TransitionEffect::Delay {
            delay_secs,
            feedback,
            wet_mix,
            ping_pong,
            damping_hz,
        } => {
            fnv_write_u64(state, 5);
            fnv_write_f32(state, *delay_secs);
            fnv_write_f32(state, *feedback);
            fnv_write_f32(state, *wet_mix);
            fnv_write_u64(state, u64::from(*ping_pong as u8));
            fnv_write_f32(state, *damping_hz);
        }
        TransitionEffect::Reverb {
            room_size,
            damping,
            wet_mix,
            tail_secs,
        } => {
            fnv_write_u64(state, 6);
            fnv_write_f32(state, *room_size);
            fnv_write_f32(state, *damping);
            fnv_write_f32(state, *wet_mix);
            fnv_write_f32(state, *tail_secs);
        }
        TransitionEffect::Saturation {
            drive_db,
            mix,
            oversample,
        } => {
            fnv_write_u64(state, 7);
            fnv_write_f32(state, *drive_db);
            fnv_write_f32(state, *mix);
            fnv_write_u64(state, u64::from(*oversample as u8));
        }
        TransitionEffect::Riser {
            duration_secs,
            start_hz,
            end_hz,
            gain_db,
            seed,
        } => {
            fnv_write_u64(state, 8);
            fnv_write_f32(state, *duration_secs);
            fnv_write_f32(state, *start_hz);
            fnv_write_f32(state, *end_hz);
            fnv_write_f32(state, *gain_db);
            fnv_write_u64(state, u64::from(*seed));
        }
        TransitionEffect::ResonantFilterSweep {
            low_pass_start_hz,
            low_pass_end_hz,
            resonance_q,
        } => {
            fnv_write_u64(state, 9);
            fnv_write_u64(state, u64::from(*low_pass_start_hz));
            fnv_write_u64(state, u64::from(*low_pass_end_hz));
            fnv_write_f32(state, *resonance_q);
        }
        TransitionEffect::ResonantHighPassIn {
            high_pass_start_hz,
            high_pass_end_hz,
            resonance_q,
        } => {
            fnv_write_u64(state, 10);
            fnv_write_u64(state, u64::from(*high_pass_start_hz));
            fnv_write_u64(state, u64::from(*high_pass_end_hz));
            fnv_write_f32(state, *resonance_q);
        }
    }
}

/// Deterministic digest of a transition decision (all timing/effect fields affecting DSP).
#[must_use]
pub fn decision_digest(decision: &TransitionDecision) -> u64 {
    let mut state = 0xcbf2_9ce4_8422_2325_u64;
    fnv_write_str(&mut state, decision.style.as_key());
    fnv_write_f64(&mut state, decision.outgoing_start_secs);
    fnv_write_f64(&mut state, decision.outgoing_end_secs);
    fnv_write_f64(&mut state, decision.incoming_play_at_secs);
    fnv_write_f64(&mut state, decision.incoming_start_secs);
    fnv_write_f64(&mut state, decision.overlap_secs);
    fnv_write_f64(&mut state, decision.fade_in_secs);
    fnv_write_f64(&mut state, decision.fade_out_secs);
    fnv_write_u64(&mut state, u64::from(decision.crossfade_bars.unwrap_or(0)));
    fnv_write_u64(&mut state, decision.effects.len() as u64);
    for effect in &decision.effects {
        effect_digest(&mut state, effect);
    }
    fnv_write_u64(
        &mut state,
        u64::from((decision.effective_mix_mode == AutoDjMixMode::Bold) as u8),
    );
    state
}

/// Deterministic cache key for control curves.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AutomationCacheKey {
    /// Digest of the decision/automation schedule.
    pub decision_digest: u64,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
    /// DSP algorithm version.
    pub dsp_algorithm_version: u32,
    /// Effects algorithm version.
    pub effects_version: u32,
}

impl AutomationCacheKey {
    /// Builds a key from a decision, sample rate and channel count.
    #[must_use]
    pub fn new(decision: &TransitionDecision, sample_rate: u32, channels: u16) -> Self {
        Self {
            decision_digest: decision_digest(decision),
            sample_rate: sample_rate.clamp(1, crate::render::RENDERER_MAX_SAMPLE_RATE),
            channels: channels.clamp(1, crate::render::RENDERER_MAX_CHANNELS),
            dsp_algorithm_version: DSP_ALGORITHM_VERSION,
            effects_version: EFFECTS_VERSION,
        }
    }

    /// Builds a key from an already-built automation (hashes its style/timing/effects digest
    /// via the decision-independent schedule fields and versions).
    #[must_use]
    pub fn from_automation(
        automation: &TransitionAutomation,
        sample_rate: u32,
        channels: u16,
    ) -> Self {
        let mut state = 0xcbf2_9ce4_8422_2325_u64;
        fnv_write_str(&mut state, automation.style().as_key());
        fnv_write_f64(&mut state, automation.outgoing_start_secs());
        fnv_write_f64(&mut state, automation.outgoing_end_secs());
        fnv_write_f64(&mut state, automation.incoming_play_at_secs());
        fnv_write_f64(&mut state, automation.incoming_start_secs());
        fnv_write_f64(&mut state, automation.overlap_secs());
        fnv_write_f64(&mut state, automation.fade_in_secs());
        fnv_write_f64(&mut state, automation.outgoing_fade_in_secs());
        if let Some(schedule) = automation.bass_swap() {
            fnv_write_u64(&mut state, 1);
            fnv_write_f32(&mut state, schedule.low_shelf_hz);
            fnv_write_f32(&mut state, schedule.cut_db);
            fnv_write_f32(&mut state, schedule.swap_at_fraction);
        }
        if let Some(schedule) = automation.filter_sweep() {
            fnv_write_u64(&mut state, 2);
            fnv_write_f32(&mut state, schedule.low_pass_start_hz);
            fnv_write_f32(&mut state, schedule.low_pass_end_hz);
            fnv_write_f32(&mut state, schedule.resonance_q);
        }
        if let Some(schedule) = automation.high_pass_in() {
            fnv_write_u64(&mut state, 3);
            fnv_write_f32(&mut state, schedule.high_pass_start_hz);
            fnv_write_f32(&mut state, schedule.high_pass_end_hz);
            fnv_write_f32(&mut state, schedule.resonance_q);
        }
        if let Some(schedule) = automation.echo_out() {
            fnv_write_u64(&mut state, 4);
            fnv_write_f32(&mut state, schedule.delay_secs);
            fnv_write_f32(&mut state, schedule.feedback);
            fnv_write_f32(&mut state, schedule.wet_mix);
        }
        if let Some(schedule) = automation.delay() {
            fnv_write_u64(&mut state, 5);
            fnv_write_f32(&mut state, schedule.delay_secs);
            fnv_write_f32(&mut state, schedule.feedback);
            fnv_write_f32(&mut state, schedule.wet_mix);
            fnv_write_u64(&mut state, u64::from(schedule.ping_pong as u8));
            fnv_write_f32(&mut state, schedule.damping_hz);
        }
        if let Some(schedule) = automation.reverb() {
            fnv_write_u64(&mut state, 6);
            fnv_write_f32(&mut state, schedule.room_size);
            fnv_write_f32(&mut state, schedule.damping);
            fnv_write_f32(&mut state, schedule.wet_mix);
            fnv_write_f32(&mut state, schedule.tail_secs);
        }
        if let Some(schedule) = automation.saturation() {
            fnv_write_u64(&mut state, 7);
            fnv_write_f32(&mut state, schedule.drive_db);
            fnv_write_f32(&mut state, schedule.mix);
            fnv_write_u64(&mut state, u64::from(schedule.oversample as u8));
        }
        if let Some(schedule) = automation.riser() {
            fnv_write_u64(&mut state, 8);
            fnv_write_f32(&mut state, schedule.duration_secs);
            fnv_write_f32(&mut state, schedule.start_hz);
            fnv_write_f32(&mut state, schedule.end_hz);
            fnv_write_f32(&mut state, schedule.gain_db);
            fnv_write_u64(&mut state, u64::from(schedule.seed));
        }
        Self {
            decision_digest: state,
            sample_rate: sample_rate.clamp(1, crate::render::RENDERER_MAX_SAMPLE_RATE),
            channels: channels.clamp(1, crate::render::RENDERER_MAX_CHANNELS),
            dsp_algorithm_version: DSP_ALGORITHM_VERSION,
            effects_version: EFFECTS_VERSION,
        }
    }
}

/// Snapshot of curve-cache diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutomationCacheStats {
    /// Successful lookups.
    pub hits: u64,
    /// Failed lookups.
    pub misses: u64,
    /// Byte-cap evictions.
    pub evictions: u64,
    /// Current entries.
    pub entries: usize,
    /// Current total bytes.
    pub bytes: usize,
    /// Byte capacity.
    pub capacity_bytes: usize,
}

/// Default bounded control-curve cache byte cap (16 MiB).
pub const AUTOMATION_CACHE_DEFAULT_BYTES: usize = 16 * 1024 * 1024;

struct AutomationCacheInner {
    entries: std::collections::HashMap<AutomationCacheKey, Arc<ControlCurves>>,
    order: std::collections::VecDeque<AutomationCacheKey>,
    bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

/// Thread-safe byte-capped LRU cache for precomputed control curves.
pub struct AutomationCache {
    inner: std::sync::Mutex<AutomationCacheInner>,
    capacity_bytes: usize,
}

impl std::fmt::Debug for AutomationCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AutomationCache")
            .field("capacity_bytes", &self.capacity_bytes)
            .finish_non_exhaustive()
    }
}

impl Default for AutomationCache {
    fn default() -> Self {
        Self::new(AUTOMATION_CACHE_DEFAULT_BYTES)
    }
}

impl AutomationCache {
    /// Creates a byte-capped LRU cache (minimum capacity one table's worth; 0 allowed -> no store).
    #[must_use]
    pub fn new(capacity_bytes: usize) -> Self {
        Self {
            inner: std::sync::Mutex::new(AutomationCacheInner {
                entries: std::collections::HashMap::new(),
                order: std::collections::VecDeque::new(),
                bytes: 0,
                hits: 0,
                misses: 0,
                evictions: 0,
            }),
            capacity_bytes,
        }
    }

    /// Looks up cached curves, updating LRU order and counters.
    pub fn get(&self, key: &AutomationCacheKey) -> Option<Arc<ControlCurves>> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let value = inner.entries.get(key).cloned();
        match value {
            Some(curves) => {
                inner.hits = inner.hits.saturating_add(1);
                if let Some(index) = inner.order.iter().position(|entry| entry == key) {
                    inner.order.remove(index);
                }
                inner.order.push_back(key.clone());
                Some(curves)
            }
            None => {
                inner.misses = inner.misses.saturating_add(1);
                None
            }
        }
    }

    /// Inserts curves, evicting LRU entries until the byte cap is respected.
    pub fn insert(&self, key: AutomationCacheKey, curves: Arc<ControlCurves>) {
        let new_bytes = curves.memory_bytes;
        if new_bytes > self.capacity_bytes {
            return;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = inner.entries.remove(&key) {
            inner.bytes = inner.bytes.saturating_sub(existing.memory_bytes);
            if let Some(index) = inner.order.iter().position(|entry| entry == &key) {
                inner.order.remove(index);
            }
        }
        while inner.bytes.saturating_add(new_bytes) > self.capacity_bytes {
            let Some(oldest) = inner.order.pop_front() else {
                break;
            };
            if let Some(removed) = inner.entries.remove(&oldest) {
                inner.bytes = inner.bytes.saturating_sub(removed.memory_bytes);
                inner.evictions = inner.evictions.saturating_add(1);
            }
        }
        inner.bytes = inner.bytes.saturating_add(new_bytes);
        inner.entries.insert(key.clone(), curves);
        inner.order.push_back(key);
    }

    /// Returns cached curves or computes/stores them.
    pub fn get_or_insert_with<F>(&self, key: AutomationCacheKey, compute: F) -> Arc<ControlCurves>
    where
        F: FnOnce() -> ControlCurves,
    {
        if let Some(curves) = self.get(&key) {
            return curves;
        }
        let curves = Arc::new(compute());
        self.insert(key, Arc::clone(&curves));
        curves
    }

    /// Clears all entries.
    pub fn clear(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.entries.clear();
        inner.order.clear();
        inner.bytes = 0;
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

    /// Total cached bytes.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.bytes
    }

    /// Diagnostics snapshot.
    #[must_use]
    pub fn stats(&self) -> AutomationCacheStats {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        AutomationCacheStats {
            hits: inner.hits,
            misses: inner.misses,
            evictions: inner.evictions,
            entries: inner.entries.len(),
            bytes: inner.bytes,
            capacity_bytes: self.capacity_bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use party_core::{AutoDjDirector, AutoDjSettings, BeatGrid, TrackAnalysis};

    fn grid(bpm: f64, duration: f64) -> BeatGrid {
        let bar = 4.0 * 60.0 / bpm;
        let mut downbeats = Vec::new();
        let mut time = 0.0;
        while time <= duration + 1e-9 {
            downbeats.push(time);
            time += bar;
        }
        BeatGrid {
            bpm,
            beats: Vec::new(),
            downbeats,
            confidence: 0.9,
        }
    }

    fn pair() -> (TrackAnalysis, TrackAnalysis) {
        let outgoing = TrackAnalysis {
            duration_secs: 59.0,
            grid: Some(grid(120.0, 59.0)),
            intro_cue: None,
            outro_cue: None,
            intro_energy: 0.8,
            outro_energy: 0.8,
            low_band_energy: 0.7,
            vocal_score: 0.0,
            key_camelot: None,
            key_confidence: 0.0,
            bpm_alternates: Vec::new(),
        };
        let incoming = TrackAnalysis {
            duration_secs: 180.0,
            grid: Some(grid(120.0, 180.0)),
            intro_cue: None,
            outro_cue: None,
            intro_energy: 0.8,
            outro_energy: 0.5,
            low_band_energy: 0.7,
            vocal_score: 0.0,
            key_camelot: None,
            key_confidence: 0.0,
            bpm_alternates: Vec::new(),
        };
        (outgoing, incoming)
    }

    #[test]
    fn control_interval_scales_with_sample_rate_and_is_bounded() {
        assert_eq!(control_interval_frames(48_000), 64);
        assert_eq!(control_interval_frames(44_100), 59);
        assert_eq!(control_interval_frames(8_000), 11);
        assert_eq!(control_interval_frames(1_000), 1);
        assert_eq!(control_interval_frames(1), 1);
        assert_eq!(control_interval_frames(u32::MAX), 64);
    }

    #[test]
    fn curves_match_automation_and_are_deterministic() {
        let (out, inc) = pair();
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        let automation = TransitionAutomation::new(&decision);
        for (sample_rate, channels) in [(44_100, 2), (48_000, 2), (48_000, 1)] {
            let first = ControlCurves::from_automation(&automation, sample_rate, channels);
            let second = ControlCurves::from_automation(&automation, sample_rate, channels);
            assert_eq!(first, second);
            assert_eq!(first.dsp_version, DSP_ALGORITHM_VERSION);
            assert_eq!(first.effects_version, EFFECTS_VERSION);
            assert!(first.memory_bytes > 0);
            assert_eq!(first.point_count, first.outgoing_gain.len());
            for point in 0..first.point_count {
                let frame = point as u64 * u64::from(first.interval_frames);
                let timeline = frame as f64 / f64::from(sample_rate);
                let expected_out = automation.outgoing_gain_at(timeline);
                assert!(
                    (first.outgoing_gain[point] - expected_out).abs() < 1e-6,
                    "outgoing gain mismatch at point {point}"
                );
                let expected_in = automation.incoming_gain_at(timeline);
                assert!((first.incoming_gain[point] - expected_in).abs() < 1e-6);
            }
            // Interpolation at control points returns exact table values.
            let frame = u64::from(first.interval_frames) * 3;
            assert!((first.outgoing_gain_at_frame(frame) - first.outgoing_gain[3]).abs() < 1e-6);
            assert!((first.incoming_gain_at_frame(frame) - first.incoming_gain[3]).abs() < 1e-6);
        }
    }

    #[test]
    fn curve_cache_is_bounded_and_invalidates_on_decision_rate_or_channels() {
        let (out, inc) = pair();
        let decision = AutoDjDirector::plan(&out, &inc, &AutoDjSettings::default());
        let automation = TransitionAutomation::new(&decision);
        let key = AutomationCacheKey::new(&decision, 48_000, 2);
        let curves = ControlCurves::from_automation(&automation, 48_000, 2);
        let bytes = curves.memory_bytes;
        let cache = AutomationCache::new(bytes * 2);
        let first = cache.get_or_insert_with(key.clone(), || {
            ControlCurves::from_automation(&automation, 48_000, 2)
        });
        let second =
            cache.get_or_insert_with(key.clone(), || panic!("cache hit must not recompute"));
        assert_eq!(first, second);
        assert_eq!(cache.stats().hits, 1);
        assert_eq!(cache.stats().misses, 1);
        assert_eq!(cache.bytes(), bytes);

        // Sample rate/channel/decision changes produce different keys.
        assert_ne!(key, AutomationCacheKey::new(&decision, 44_100, 2));
        assert_ne!(key, AutomationCacheKey::new(&decision, 48_000, 1));
        let mut changed = decision.clone();
        changed.fade_in_secs = 1.5;
        assert_ne!(key, AutomationCacheKey::new(&changed, 48_000, 2));
        let changed_key = AutomationCacheKey::new(&changed, 48_000, 2);
        cache.insert(changed_key.clone(), Arc::new(curves.clone()));
        assert_eq!(cache.len(), 2);
        // Third entry evicts the least-recently-used (key was used recently on hit, changed_key
        // just inserted; use capacity 2 => evicts key).
        let third_key = AutomationCacheKey::new(&decision, 44_100, 2);
        let third_curves = ControlCurves::from_automation(&automation, 44_100, 2);
        cache.insert(third_key.clone(), Arc::new(third_curves));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.stats().evictions, 1);
        assert!(cache.get(&key).is_none());
        assert!(cache.get(&changed_key).is_some());
        assert!(cache.get(&third_key).is_some());

        // Oversized table is not stored and does not break bounds.
        let tiny = AutomationCache::new(1);
        tiny.insert(key.clone(), Arc::new(curves));
        assert!(tiny.is_empty());
        assert_eq!(tiny.bytes(), 0);
        tiny.clear();
        assert_eq!(tiny.len(), 0);
    }
}
