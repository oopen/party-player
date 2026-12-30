//! Shared sample-clocked dual-deck transition renderer used by offline golden renders and live
//! producer paths. Rendering is pure, deterministic and zero-allocation after construction.

use std::sync::Arc;

use party_core::autodj::{DSP_ALGORITHM_VERSION, EFFECTS_VERSION};

use crate::automation::{Deck, DeckProcessor, TransitionAutomation};
use crate::control::{AutomationCacheKey, ControlCurves};
use crate::limiter::{LimiterSettings, TruePeakLimiter};

/// Maximum supported channels for the shared renderer.
pub const RENDERER_MAX_CHANNELS: u16 = 8;
/// Minimum supported sample rate for strict preflight validation.
pub const RENDERER_MIN_SAMPLE_RATE: u32 = 8_000;
/// Maximum supported sample rate for strict preflight validation.
pub const RENDERER_MAX_SAMPLE_RATE: u32 = 192_000;

/// Renderer preflight errors for unsupported audio layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RendererError {
    /// Sample rate outside the supported range.
    #[error("unsupported transition sample rate: {0} Hz")]
    InvalidSampleRate(u32),
    /// Channel count outside `1..=8`.
    #[error("unsupported transition channel count: {0}")]
    InvalidChannels(u16),
}

/// Renderer configuration (limiter on by default; `unlimited()` for legacy equivalence tests).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RendererConfig {
    /// Whether the master-bus true-peak limiter runs after deck summation.
    pub limiter_enabled: bool,
    /// Limiter configuration when enabled.
    pub limiter: LimiterSettings,
}

impl Default for RendererConfig {
    fn default() -> Self {
        Self {
            limiter_enabled: true,
            limiter: LimiterSettings::default(),
        }
    }
}

impl RendererConfig {
    /// Disables the master limiter (offline reference/equivalence comparisons only).
    #[must_use]
    pub fn unlimited() -> Self {
        Self {
            limiter_enabled: false,
            limiter: LimiterSettings::default(),
        }
    }

    /// Enables the limiter with custom settings.
    #[must_use]
    pub fn limited(settings: LimiterSettings) -> Self {
        Self {
            limiter_enabled: true,
            limiter: settings,
        }
    }
}

/// Pure block/frame-based dual-deck transition renderer on one sample clock.
///
/// Both decks are processed with preallocated [`DeckProcessor`] state consuming shared
/// [`ControlCurves`]; the mixed result is summed and passed through the preallocated master
/// limiter. Timing semantics match [`TransitionAutomation`]: the outgoing deck runs from timeline
/// frame 0 until `outgoing_end_secs`, the incoming deck starts at `incoming_play_at_secs`, and
/// both are mixed sample-accurately with no scheduler-thread jitter.
pub struct TransitionMixRenderer {
    sample_rate: u32,
    sample_rate_f: f64,
    channels: usize,
    channel_count: u16,
    automation: TransitionAutomation,
    curves: Arc<ControlCurves>,
    outgoing: DeckProcessor,
    incoming: DeckProcessor,
    limiter: Option<TruePeakLimiter>,
    frame_index: u64,
    outgoing_end_frame: u64,
    incoming_play_frame: u64,
    outgoing_finished: bool,
    incoming_finished: bool,
    outgoing_frame: Vec<f32>,
    incoming_frame: Vec<f32>,
    mixed_frame: Vec<f32>,
    frames_emitted: u64,
}

impl std::fmt::Debug for TransitionMixRenderer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TransitionMixRenderer")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("frame_index", &self.frame_index)
            .field("outgoing_end_frame", &self.outgoing_end_frame)
            .field("incoming_play_frame", &self.incoming_play_frame)
            .field("limiter_enabled", &self.limiter.is_some())
            .finish()
    }
}

impl TransitionMixRenderer {
    /// Returns the sanitized transition automation backing this renderer.
    #[must_use]
    pub fn automation(&self) -> &TransitionAutomation {
        &self.automation
    }

    /// Strict constructor validating supported sample rates and channel counts.
    pub fn try_new(
        automation: &TransitionAutomation,
        sample_rate: u32,
        channels: u16,
        config: RendererConfig,
    ) -> Result<Self, RendererError> {
        if !(RENDERER_MIN_SAMPLE_RATE..=RENDERER_MAX_SAMPLE_RATE).contains(&sample_rate) {
            return Err(RendererError::InvalidSampleRate(sample_rate));
        }
        if channels == 0 || channels > RENDERER_MAX_CHANNELS {
            return Err(RendererError::InvalidChannels(channels));
        }
        let curves = Arc::new(ControlCurves::from_automation(
            automation,
            sample_rate,
            channels,
        ));
        Ok(Self::with_curves(automation, curves, config))
    }

    /// Sanitizing constructor for legacy/offline callers (clamps channels to `1..=8`).
    #[must_use]
    pub fn new(
        automation: &TransitionAutomation,
        sample_rate: u32,
        channels: u16,
        config: RendererConfig,
    ) -> Self {
        let sample_rate = sample_rate.clamp(1, RENDERER_MAX_SAMPLE_RATE);
        let channels = channels.clamp(1, RENDERER_MAX_CHANNELS);
        let curves = Arc::new(ControlCurves::from_automation(
            automation,
            sample_rate,
            channels,
        ));
        Self::with_curves(automation, curves, config)
    }

    /// Builds a renderer from shared precomputed curves (cache hit path).
    #[must_use]
    pub fn from_cache(
        automation: &TransitionAutomation,
        cache: &crate::control::AutomationCache,
        sample_rate: u32,
        channels: u16,
        config: RendererConfig,
    ) -> Self {
        let sample_rate = sample_rate.clamp(1, RENDERER_MAX_SAMPLE_RATE);
        let channels = channels.clamp(1, RENDERER_MAX_CHANNELS);
        let key = AutomationCacheKey::from_automation(automation, sample_rate, channels);
        let curves = cache.get_or_insert_with(key, || {
            ControlCurves::from_automation(automation, sample_rate, channels)
        });
        Self::with_curves(automation, curves, config)
    }

    /// Builds a renderer from a decision through the bounded curve cache.
    #[must_use]
    pub fn from_decision_cache(
        decision: &party_core::TransitionDecision,
        cache: &crate::control::AutomationCache,
        sample_rate: u32,
        channels: u16,
        config: RendererConfig,
    ) -> Self {
        let automation = TransitionAutomation::new(decision);
        let sample_rate = sample_rate.clamp(1, RENDERER_MAX_SAMPLE_RATE);
        let channels = channels.clamp(1, RENDERER_MAX_CHANNELS);
        let key = AutomationCacheKey::new(decision, sample_rate, channels);
        let curves = cache.get_or_insert_with(key, || {
            ControlCurves::from_automation(&automation, sample_rate, channels)
        });
        Self::with_curves(&automation, curves, config)
    }

    fn with_curves(
        automation: &TransitionAutomation,
        curves: Arc<ControlCurves>,
        config: RendererConfig,
    ) -> Self {
        let sample_rate = curves.sample_rate.clamp(1, RENDERER_MAX_SAMPLE_RATE);
        let channels = usize::from(curves.channels.clamp(1, RENDERER_MAX_CHANNELS));
        let channel_count = channels as u16;
        let rate = f64::from(sample_rate);
        let outgoing_end_frame = (automation.outgoing_end_secs().max(0.0) * rate).round() as u64;
        let incoming_play_frame =
            (automation.incoming_play_at_secs().max(0.0) * rate).round() as u64;
        let outgoing = DeckProcessor::new_with_curves(
            automation,
            Arc::clone(&curves),
            Deck::Outgoing,
            sample_rate,
            channel_count,
        );
        let incoming = DeckProcessor::new_with_curves(
            automation,
            Arc::clone(&curves),
            Deck::Incoming,
            sample_rate,
            channel_count,
        );
        let limiter = config
            .limiter_enabled
            .then(|| TruePeakLimiter::new(sample_rate, channel_count, config.limiter));
        Self {
            sample_rate,
            sample_rate_f: rate,
            channels,
            channel_count,
            automation: automation.clone(),
            curves,
            outgoing,
            incoming,
            limiter,
            frame_index: 0,
            outgoing_end_frame,
            incoming_play_frame,
            outgoing_finished: false,
            incoming_finished: false,
            outgoing_frame: vec![0.0; channels],
            incoming_frame: vec![0.0; channels],
            mixed_frame: vec![0.0; channels],
            frames_emitted: 0,
        }
    }

    /// Sample rate in Hz.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Interleaved channel count.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Sample rate/channel tuple.
    #[must_use]
    pub fn channel_count(&self) -> u16 {
        self.channel_count
    }

    /// Current outgoing-timeline frame index (next frame to render).
    #[must_use]
    pub fn timeline_frame(&self) -> u64 {
        self.frame_index
    }

    /// Current outgoing-timeline position in seconds.
    #[must_use]
    pub fn timeline_secs(&self) -> f64 {
        self.frame_index as f64 / self.sample_rate_f
    }

    /// Frames emitted so far.
    #[must_use]
    pub fn frames_emitted(&self) -> u64 {
        self.frames_emitted
    }

    /// Outgoing deck end frame.
    #[must_use]
    pub fn outgoing_end_frame(&self) -> u64 {
        self.outgoing_end_frame
    }

    /// Incoming deck start frame.
    #[must_use]
    pub fn incoming_play_frame(&self) -> u64 {
        self.incoming_play_frame
    }

    /// Whether the outgoing deck has reached its scheduled end.
    #[must_use]
    pub fn outgoing_finished(&self) -> bool {
        self.outgoing_finished || self.frame_index >= self.outgoing_end_frame
    }

    /// Whether the incoming source has ended/been marked unavailable.
    #[must_use]
    pub fn incoming_finished(&self) -> bool {
        self.incoming_finished
    }

    /// Whether both decks are finished.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.outgoing_finished()
            && (self.incoming_finished || self.frame_index < self.incoming_play_frame)
    }

    /// Shared control curves used by this renderer.
    #[must_use]
    pub fn curves(&self) -> &Arc<ControlCurves> {
        &self.curves
    }

    /// DSP/effects algorithm versions embedded in the curves.
    #[must_use]
    pub fn algorithm_versions(&self) -> (u32, u32) {
        (self.curves.dsp_version, self.curves.effects_version)
    }

    /// Diagnostics for the limiter (`None` when disabled).
    #[must_use]
    pub fn limiter_diagnostics(&self) -> Option<crate::limiter::LimiterDiagnostics> {
        self.limiter.as_ref().map(TruePeakLimiter::diagnostics)
    }

    /// Renders one output frame at the current timeline position.
    ///
    /// `outgoing_input` and `incoming_input` are optional interleaved source frames; the renderer
    /// selects the incoming frame only once its scheduled start frame is reached. Missing input
    /// frames are treated as silence. Returns `false` when `out` is shorter than the channel count.
    pub fn process_frame(
        &mut self,
        outgoing_input: Option<&[f32]>,
        incoming_input: Option<&[f32]>,
        out: &mut [f32],
    ) -> bool {
        if out.len() < self.channels {
            return false;
        }
        self.outgoing_frame.fill(0.0);
        self.incoming_frame.fill(0.0);
        let outgoing_active = self.frame_index < self.outgoing_end_frame && !self.outgoing_finished;
        if outgoing_active {
            if let Some(input) = outgoing_input
                && input.len() >= self.channels
            {
                self.outgoing_frame[..self.channels].copy_from_slice(&input[..self.channels]);
            }
            if !self
                .outgoing
                .process_frame(&mut self.outgoing_frame[..self.channels])
            {
                self.outgoing_frame.fill(0.0);
                self.outgoing_finished = true;
            }
        } else if self.frame_index >= self.outgoing_end_frame {
            self.outgoing_finished = true;
        }
        let incoming_active =
            self.frame_index >= self.incoming_play_frame && !self.incoming_finished;
        if incoming_active {
            match incoming_input {
                Some(input) if input.len() >= self.channels => {
                    self.incoming_frame[..self.channels].copy_from_slice(&input[..self.channels]);
                    if !self
                        .incoming
                        .process_frame(&mut self.incoming_frame[..self.channels])
                    {
                        self.incoming_frame.fill(0.0);
                    }
                }
                Some(input) => {
                    let available = input.len().min(self.channels);
                    self.incoming_frame[..available].copy_from_slice(&input[..available]);
                    if !self
                        .incoming
                        .process_frame(&mut self.incoming_frame[..self.channels])
                    {
                        self.incoming_frame.fill(0.0);
                    }
                }
                None => {
                    self.incoming_finished = true;
                }
            }
        }
        for channel in 0..self.channels {
            let left = self.outgoing_frame[channel];
            let right = self.incoming_frame[channel];
            let mut value = if left.is_finite() { left } else { 0.0 }
                + if right.is_finite() { right } else { 0.0 };
            if !value.is_finite() {
                value = 0.0;
            }
            self.mixed_frame[channel] = value;
        }
        if let Some(limiter) = self.limiter.as_mut() {
            limiter.process_frame(&mut self.mixed_frame[..self.channels]);
        }
        out[..self.channels].copy_from_slice(&self.mixed_frame[..self.channels]);
        self.frame_index = self.frame_index.saturating_add(1);
        self.frames_emitted = self.frames_emitted.saturating_add(1);
        true
    }

    /// Renders up to `out.len() / channels` frames from per-deck input blocks.
    ///
    /// Each block is consumed in source order only while its deck is active (the incoming block
    /// starts at the incoming cue and is not consumed before `incoming_play_at_secs`). Missing
    /// frames are rendered as silence. Returns the number of frames written.
    pub fn render_block(
        &mut self,
        outgoing_block: &[f32],
        incoming_block: &[f32],
        out: &mut [f32],
    ) -> usize {
        let frames = out.len() / self.channels;
        let mut outgoing_cursor = 0_usize;
        let mut incoming_cursor = 0_usize;
        let mut written = 0_usize;
        for slot in 0..frames {
            let outgoing_active = self.frame_index < self.outgoing_end_frame;
            let incoming_active = self.frame_index >= self.incoming_play_frame;
            let outgoing_slice =
                if outgoing_active && outgoing_cursor + self.channels <= outgoing_block.len() {
                    let slice = &outgoing_block[outgoing_cursor..outgoing_cursor + self.channels];
                    outgoing_cursor += self.channels;
                    Some(slice)
                } else {
                    None
                };
            let incoming_slice =
                if incoming_active && incoming_cursor + self.channels <= incoming_block.len() {
                    let slice = &incoming_block[incoming_cursor..incoming_cursor + self.channels];
                    incoming_cursor += self.channels;
                    Some(slice)
                } else {
                    None
                };
            let start = slot * self.channels;
            let end = start + self.channels;
            if !self.process_frame(outgoing_slice, incoming_slice, &mut out[start..end]) {
                break;
            }
            written += 1;
        }
        written
    }

    /// Renders `frames` frames into a caller buffer via per-frame source closures (no allocation).
    ///
    /// Closures fill the provided preallocated frame slice and return whether audio was available
    /// (returning `false` renders silence for that deck/frame). Returns frames written.
    pub fn render_block_with<FO, FI>(
        &mut self,
        frames: usize,
        mut next_outgoing: FO,
        mut next_incoming: FI,
        out: &mut [f32],
    ) -> usize
    where
        FO: FnMut(&mut [f32]) -> bool,
        FI: FnMut(&mut [f32]) -> bool,
    {
        let max_frames = out.len() / self.channels;
        let mut written = 0;
        let mut outgoing_tmp = [0.0_f32; RENDERER_MAX_CHANNELS as usize];
        let mut incoming_tmp = [0.0_f32; RENDERER_MAX_CHANNELS as usize];
        for slot in 0..frames.min(max_frames) {
            let outgoing_active = self.frame_index < self.outgoing_end_frame;
            let incoming_active = self.frame_index >= self.incoming_play_frame;
            let outgoing_ok = outgoing_active && next_outgoing(&mut outgoing_tmp[..self.channels]);
            let incoming_ok = incoming_active && next_incoming(&mut incoming_tmp[..self.channels]);
            let outgoing_slice = outgoing_ok.then_some(&outgoing_tmp[..self.channels]);
            let incoming_slice = incoming_ok.then_some(&incoming_tmp[..self.channels]);
            let start = slot * self.channels;
            let end = start + self.channels;
            if !self.process_frame(outgoing_slice, incoming_slice, &mut out[start..end]) {
                break;
            }
            written += 1;
        }
        written
    }

    /// Total preallocated state memory in bytes (decks, effects, curves, limiter, scratch).
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        let mut bytes = self.curves.memory_bytes
            + self.outgoing.state_memory_bytes()
            + self.incoming.state_memory_bytes()
            + (self.outgoing_frame.len() + self.incoming_frame.len() + self.mixed_frame.len())
                * std::mem::size_of::<f32>();
        if let Some(limiter) = &self.limiter {
            bytes += limiter.memory_bytes();
        }
        bytes
    }

    /// Version constants used by this renderer instance.
    #[must_use]
    pub fn version_tuple() -> (u32, u32) {
        (DSP_ALGORITHM_VERSION, EFFECTS_VERSION)
    }
}

/// Offline transition render with explicit renderer configuration.
///
/// This is the shared engine used by [`crate::automation::render_transition_pcm`]; it allocates
/// only the returned output buffer before steady-state block rendering.
#[must_use]
pub fn render_transition_pcm_with_config(
    outgoing: &[f32],
    incoming: &[f32],
    sample_rate: u32,
    channels: u16,
    automation: &TransitionAutomation,
    config: RendererConfig,
) -> Vec<f32> {
    if sample_rate == 0
        || sample_rate > RENDERER_MAX_SAMPLE_RATE
        || channels == 0
        || channels > RENDERER_MAX_CHANNELS
    {
        return Vec::new();
    }
    let channel_count = usize::from(channels);
    let rate = f64::from(sample_rate);
    let outgoing_frames = outgoing.len() / channel_count;
    let incoming_frames = incoming.len() / channel_count;
    let outgoing_end_frame =
        ((automation.outgoing_end_secs() * rate).round().max(0.0) as usize).min(outgoing_frames);
    let incoming_play_frame = ((automation.incoming_play_at_secs() * rate).round().max(0.0)
        as usize)
        .min(outgoing_frames);
    let incoming_skip_frame =
        ((automation.incoming_start_secs() * rate).round().max(0.0) as usize).min(incoming_frames);
    let incoming_available = incoming_frames - incoming_skip_frame;
    let total_frames = outgoing_end_frame.max(
        incoming_play_frame
            .saturating_add(incoming_available)
            .min(usize::MAX / channel_count.max(1)),
    );
    let mut output = vec![0.0_f32; total_frames.saturating_mul(channel_count)];
    let mut renderer = TransitionMixRenderer::new(automation, sample_rate, channels, config);
    let mut frame_out = vec![0.0_f32; channel_count];
    for frame_index in 0..total_frames {
        let outgoing_slice = if frame_index < outgoing_frames {
            let start = frame_index * channel_count;
            outgoing.get(start..start + channel_count)
        } else {
            None
        };
        let incoming_slice = if frame_index >= incoming_play_frame {
            let offset = frame_index - incoming_play_frame;
            if offset < incoming_available {
                let source_frame = incoming_skip_frame + offset;
                let start = source_frame * channel_count;
                incoming.get(start..start + channel_count)
            } else {
                None
            }
        } else {
            None
        };
        if !renderer.process_frame(outgoing_slice, incoming_slice, &mut frame_out) {
            break;
        }
        let destination = frame_index * channel_count;
        if destination + channel_count <= output.len() {
            output[destination..destination + channel_count].copy_from_slice(&frame_out);
        }
    }
    output
}

/// Renders a transition offline without the master limiter (legacy equivalence/test hook).
#[must_use]
pub fn render_transition_pcm_unlimited(
    outgoing: &[f32],
    incoming: &[f32],
    sample_rate: u32,
    channels: u16,
    automation: &TransitionAutomation,
) -> Vec<f32> {
    render_transition_pcm_with_config(
        outgoing,
        incoming,
        sample_rate,
        channels,
        automation,
        RendererConfig::unlimited(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use party_core::autodj::AutoDjSettings;
    use party_core::{AutoDjDirector, BeatGrid, TrackAnalysis};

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

    fn decision() -> party_core::TransitionDecision {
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
        AutoDjDirector::plan(&outgoing, &incoming, &AutoDjSettings::default())
    }

    fn tone(
        frames: usize,
        channels: usize,
        sample_rate: u32,
        frequency: f32,
        amp: f32,
    ) -> Vec<f32> {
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
    fn renderer_rejects_or_sanitizes_unsupported_layouts() {
        let automation = TransitionAutomation::new(&decision());
        assert_eq!(
            TransitionMixRenderer::try_new(&automation, 1_000, 2, RendererConfig::default())
                .unwrap_err(),
            RendererError::InvalidSampleRate(1_000)
        );
        assert_eq!(
            TransitionMixRenderer::try_new(&automation, 48_000, 0, RendererConfig::default())
                .unwrap_err(),
            RendererError::InvalidChannels(0)
        );
        assert_eq!(
            TransitionMixRenderer::try_new(&automation, 48_000, 16, RendererConfig::default())
                .unwrap_err(),
            RendererError::InvalidChannels(16)
        );
        // Sanitizing `new` never panics and clamps channels/rate.
        let sanitized = TransitionMixRenderer::new(&automation, 0, 99, RendererConfig::default());
        assert_eq!(sanitized.sample_rate(), 1);
        assert_eq!(sanitized.channels(), usize::from(RENDERER_MAX_CHANNELS));
        assert!(sanitized.memory_bytes() > 0);
    }

    #[test]
    fn renderer_starts_incoming_at_exact_play_frame_and_promotes_incoming() {
        let automation = TransitionAutomation::new(&party_core::TransitionDecision {
            style: party_core::TransitionStyle::CrossfadeBarAligned,
            outgoing_start_secs: 0.0,
            outgoing_end_secs: 2.0,
            incoming_play_at_secs: 1.0,
            incoming_start_secs: 0.0,
            overlap_secs: 1.0,
            fade_in_secs: 1.0,
            fade_out_secs: 2.0,
            crossfade_bars: Some(1),
            effects: Vec::new(),
            score: 0,
            reasons: vec!["test".to_owned()],
            effective_mix_mode: party_core::AutoDjMixMode::Balanced,
            mode_source: party_core::MixModeSource::Default,
            recipe: None,
            score_components: Vec::new(),
        });
        let sample_rate = 1_000_u32;
        let frames = 4_000_usize;
        let outgoing = tone(frames, 1, sample_rate, 220.0, 0.25);
        let incoming = tone(frames, 1, sample_rate, 330.0, 0.25);
        let mut renderer =
            TransitionMixRenderer::new(&automation, sample_rate, 1, RendererConfig::unlimited());
        let mut output = Vec::with_capacity(frames);
        let mut frame = [0.0_f32; 1];
        for index in 0..frames {
            let out_slice = if index < frames {
                Some(&outgoing[index..index + 1])
            } else {
                None
            };
            let in_slice = if index >= 1_000 && index - 1_000 < frames {
                Some(&incoming[(index - 1_000)..(index - 1_000 + 1)])
            } else {
                None
            };
            assert!(renderer.process_frame(out_slice, in_slice, &mut frame));
            output.push(frame[0]);
        }
        // Before incoming play frame, the incoming tone must not appear: output matches outgoing
        // gain schedule exactly.
        for (index, sample) in output.iter().enumerate().take(1_000) {
            let t = index as f64 / f64::from(sample_rate);
            let expected = outgoing[index] * automation.outgoing_gain_at(t);
            assert!(
                (*sample - expected).abs() < 1e-4,
                "frame {index}: {sample} vs {expected}"
            );
        }
        // After outgoing end, only incoming (at full gain) continues.
        for index in 3_000..4_000 {
            let expected =
                incoming[index - 1_000] * automation.incoming_gain_at(index as f64 / 1_000.0);
            assert!(
                (output[index] - expected).abs() < 1e-4,
                "post-end frame {index}: {} vs {expected}",
                output[index]
            );
        }
        assert!(renderer.outgoing_finished());
        assert_eq!(renderer.timeline_frame(), frames as u64);
    }

    #[test]
    fn master_limiter_bounds_correlated_full_scale_while_quiet_is_transparent() {
        let decision = decision();
        let automation = TransitionAutomation::new(&decision);
        let sample_rate = 8_000_u32;
        let frames = 8_000 * 3;
        // Strongly correlated full-scale overlaps in both incoming and outgoing to exercise mix.
        let outgoing = vec![1.0_f32; frames * 2];
        let incoming = vec![1.0_f32; frames * 2];
        let limited = super::render_transition_pcm_with_config(
            &outgoing,
            &incoming,
            sample_rate,
            2,
            &automation,
            RendererConfig::default(),
        );
        assert!(!limited.is_empty());
        assert!(limited.iter().all(|sample| sample.is_finite()));
        let ceiling = LimiterSettings::default().ceiling_linear();
        let peak = limited
            .iter()
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
        assert!(
            peak <= ceiling + 1e-4,
            "limited correlated overlap peak {peak} exceeds ceiling {ceiling}"
        );
        // Quiet material stays transparent under the limiter.
        let quiet_out = tone(frames, 2, sample_rate, 220.0, 0.1);
        let quiet_in = tone(frames, 2, sample_rate, 330.0, 0.1);
        let limited_quiet = super::render_transition_pcm_with_config(
            &quiet_out,
            &quiet_in,
            sample_rate,
            2,
            &automation,
            RendererConfig::default(),
        );
        let unlimited_quiet = super::render_transition_pcm_unlimited(
            &quiet_out,
            &quiet_in,
            sample_rate,
            2,
            &automation,
        );
        assert_eq!(limited_quiet.len(), unlimited_quiet.len());
        for (limited_sample, unlimited_sample) in limited_quiet.iter().zip(&unlimited_quiet) {
            assert!((limited_sample - unlimited_sample).abs() < 1e-5);
        }
    }

    #[test]
    fn render_block_matches_process_frame_and_is_deterministic() {
        let decision = decision();
        let automation = TransitionAutomation::new(&decision);
        let sample_rate = 8_000_u32;
        let frames = 8_000 * 2;
        let outgoing = tone(frames, 2, sample_rate, 220.0, 0.15);
        let incoming = tone(frames, 2, sample_rate, 330.0, 0.15);
        let per_frame = super::render_transition_pcm_with_config(
            &outgoing,
            &incoming,
            sample_rate,
            2,
            &automation,
            RendererConfig::default(),
        );
        let mut renderer =
            TransitionMixRenderer::new(&automation, sample_rate, 2, RendererConfig::default());
        let mut blocked = vec![0.0_f32; per_frame.len()];
        let block_frames = 512;
        let mut outgoing_cursor = 0_usize;
        let mut incoming_cursor = 0_usize;
        let mut frame_index = 0_usize;
        while frame_index < per_frame.len() / 2 {
            let block_len = block_frames.min(per_frame.len() / 2 - frame_index);
            let out_start = frame_index * 2;
            let out_end = out_start + block_len * 2;
            let written = renderer.render_block_with(
                block_len,
                |frame| {
                    if outgoing_cursor + 2 <= outgoing.len() {
                        frame.copy_from_slice(&outgoing[outgoing_cursor..outgoing_cursor + 2]);
                        outgoing_cursor += 2;
                        true
                    } else {
                        false
                    }
                },
                |frame| {
                    if incoming_cursor + 2 <= incoming.len() {
                        frame.copy_from_slice(&incoming[incoming_cursor..incoming_cursor + 2]);
                        incoming_cursor += 2;
                        true
                    } else {
                        false
                    }
                },
                &mut blocked[out_start..out_end],
            );
            assert_eq!(written, block_len);
            frame_index += block_len;
        }
        assert_eq!(
            blocked, per_frame,
            "block rendering must match per-frame rendering"
        );
    }

    #[test]
    fn offline_render_is_bit_identical_across_repeats_and_versions_present() {
        let decision = decision();
        let automation = TransitionAutomation::new(&decision);
        let sample_rate = 44_100_u32;
        let frames = 44_100 * 2;
        let outgoing = tone(frames, 2, sample_rate, 220.0, 0.2);
        let incoming = tone(frames, 2, sample_rate, 330.0, 0.2);
        let first = super::render_transition_pcm_with_config(
            &outgoing,
            &incoming,
            sample_rate,
            2,
            &automation,
            RendererConfig::default(),
        );
        let second = super::render_transition_pcm_with_config(
            &outgoing,
            &incoming,
            sample_rate,
            2,
            &automation,
            RendererConfig::default(),
        );
        assert_eq!(first, second);
        assert!(first.iter().all(|sample| sample.is_finite()));
        let renderer =
            TransitionMixRenderer::new(&automation, sample_rate, 2, RendererConfig::default());
        assert_eq!(
            renderer.algorithm_versions(),
            (DSP_ALGORITHM_VERSION, EFFECTS_VERSION)
        );
    }
}
