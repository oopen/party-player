//! Preallocated deterministic DSP effect primitives for Auto-DJ transitions.
//!
//! Every effect allocates its state in the constructor and performs no heap allocation,
//! locking, I/O or logging while processing frames. Parameters are sanitized again here
//! even if the Director already validated them.

use std::f32::consts::PI;

use party_core::autodj::{
    DELAY_DEFAULT_DAMPING_HZ, DELAY_DEFAULT_FEEDBACK, DELAY_DEFAULT_SECS, DELAY_DEFAULT_WET_MIX,
    DELAY_MAX_DAMPING_HZ, DELAY_MAX_FEEDBACK, DELAY_MAX_SECS, DELAY_MIN_DAMPING_HZ, DELAY_MIN_SECS,
    REVERB_DEFAULT_DAMPING, REVERB_DEFAULT_ROOM_SIZE, REVERB_DEFAULT_TAIL_SECS,
    REVERB_DEFAULT_WET_MIX, REVERB_MAX_TAIL_SECS, REVERB_MIN_TAIL_SECS, RISER_DEFAULT_END_HZ,
    RISER_DEFAULT_GAIN_DB, RISER_DEFAULT_SEED, RISER_DEFAULT_START_HZ, RISER_MAX_DURATION_SECS,
    RISER_MAX_GAIN_DB, RISER_MAX_HZ, RISER_MIN_DURATION_SECS, RISER_MIN_GAIN_DB, RISER_MIN_HZ,
    SATURATION_DEFAULT_DRIVE_DB, SATURATION_DEFAULT_MIX, SATURATION_MAX_DRIVE_DB,
};

/// Maximum supported channel count for effect state (higher counts are truncated safely).
pub const MAX_EFFECT_CHANNELS: usize = 8;
/// Maximum supported sample rate for preallocated effect state (higher rates are clamped).
pub const MAX_EFFECT_SAMPLE_RATE: u32 = 192_000;
/// Maximum delay line length in seconds.
pub const MAX_DELAY_LINE_SECS: f32 = 2.5;
/// Maximum reverb tail bound in seconds.
pub const MAX_REVERB_TAIL_SECS: f32 = REVERB_MAX_TAIL_SECS;
/// Maximum riser duration in seconds.
pub const MAX_RISER_SECS: f32 = RISER_MAX_DURATION_SECS;
/// Wet-fade window immediately before a scheduled effect window ends.
pub const EFFECT_WET_FADE_OUT_SECS: f64 = 0.08;

const FREEVERB_COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const FREEVERB_ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const FREEVERB_STEREO_SPREAD: usize = 23;

fn clamp_or(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

/// Preallocated feedback delay with optional damping and stereo ping-pong cross-feed.
#[derive(Clone, Debug)]
pub struct DelayEffect {
    buffers: Vec<Vec<f32>>,
    write_index: usize,
    delay_frames: usize,
    feedback: f32,
    wet_mix: f32,
    ping_pong: bool,
    damping_coeff: f32,
    damped: Vec<f32>,
    delayed: Vec<f32>,
    channels: usize,
}

impl DelayEffect {
    /// Creates a sanitized preallocated delay effect.
    #[must_use]
    pub fn new(
        sample_rate: u32,
        channels: u16,
        delay_secs: f32,
        feedback: f32,
        wet_mix: f32,
        ping_pong: bool,
        damping_hz: f32,
    ) -> Self {
        let sample_rate = sample_rate.clamp(1, MAX_EFFECT_SAMPLE_RATE);
        let channels = usize::from(channels.max(1)).min(MAX_EFFECT_CHANNELS);
        let delay_secs = clamp_or(
            delay_secs,
            DELAY_MIN_SECS,
            DELAY_MAX_SECS,
            DELAY_DEFAULT_SECS,
        );
        let max_frames = (f64::from(sample_rate) * f64::from(MAX_DELAY_LINE_SECS))
            .ceil()
            .max(1.0) as usize;
        let delay_frames = ((f64::from(delay_secs) * f64::from(sample_rate)).round() as usize)
            .clamp(1, max_frames);
        let buffers = (0..channels).map(|_| vec![0.0_f32; delay_frames]).collect();
        let feedback = clamp_or(feedback, 0.0, DELAY_MAX_FEEDBACK, DELAY_DEFAULT_FEEDBACK);
        let wet_mix = clamp_or(wet_mix, 0.0, 1.0, DELAY_DEFAULT_WET_MIX);
        let damping_hz = clamp_or(
            damping_hz,
            DELAY_MIN_DAMPING_HZ,
            DELAY_MAX_DAMPING_HZ,
            DELAY_DEFAULT_DAMPING_HZ,
        );
        let damping_coeff = (-2.0 * std::f64::consts::PI * f64::from(damping_hz)
            / f64::from(sample_rate))
        .exp() as f32;
        Self {
            buffers,
            write_index: 0,
            delay_frames,
            feedback,
            wet_mix,
            ping_pong,
            damping_coeff,
            damped: vec![0.0; channels],
            delayed: vec![0.0; channels],
            channels,
        }
    }

    /// Advances one interleaved frame, applying `wet_fade` in `0.0..=1.0` to the wet signal.
    pub fn process_frame(&mut self, frame: &mut [f32], wet_fade: f32) {
        if self.channels == 0 || self.delay_frames == 0 {
            return;
        }
        let wet_fade = if wet_fade.is_finite() {
            wet_fade.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let index = self.write_index.min(self.delay_frames.saturating_sub(1));
        let delay_len = self.delay_frames;
        let channels = self.channels;
        for channel in 0..channels {
            let Some(buffer) = self.buffers.get(channel) else {
                continue;
            };
            self.delayed[channel] = finite_or_zero(buffer[index]);
        }
        for channel in 0..channels {
            let Some(sample) = frame.get_mut(channel) else {
                break;
            };
            let dry = finite_or_zero(*sample);
            let delayed = self.delayed[channel];
            *sample = finite_or_zero(dry + delayed * self.wet_mix * wet_fade);
            let filtered = if self.damping_coeff > 0.0 {
                let state = finite_or_zero(
                    self.damped[channel]
                        + (1.0 - self.damping_coeff) * (delayed - self.damped[channel]),
                );
                self.damped[channel] = state;
                state
            } else {
                delayed
            };
            let partner = if self.ping_pong && channels >= 2 {
                (channel + 1) % channels
            } else {
                channel
            };
            let target = partner.min(channels - 1);
            if let Some(buffer) = self.buffers.get_mut(target)
                && let Some(slot) = buffer.get_mut(index)
            {
                let stored = finite_or_zero(dry + filtered * self.feedback);
                *slot = stored;
            }
        }
        self.write_index = if index + 1 >= delay_len { 0 } else { index + 1 };
    }

    /// Clears all delay/filter state deterministically.
    pub fn reset(&mut self) {
        for buffer in &mut self.buffers {
            buffer.fill(0.0);
        }
        self.damped.fill(0.0);
        self.delayed.fill(0.0);
        self.write_index = 0;
    }

    /// Preallocated state memory in bytes.
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        self.buffers
            .iter()
            .map(|buffer| buffer.len() * std::mem::size_of::<f32>())
            .sum::<usize>()
            + self.damped.len() * std::mem::size_of::<f32>()
            + self.delayed.len() * std::mem::size_of::<f32>()
    }

    /// Wet mix in `0.0..=1.0`.
    #[must_use]
    pub fn wet_mix(&self) -> f32 {
        self.wet_mix
    }

    /// Feedback amount in `0.0..=0.9`.
    #[must_use]
    pub fn feedback(&self) -> f32 {
        self.feedback
    }

    /// Delay length in frames.
    #[must_use]
    pub fn delay_frames(&self) -> usize {
        self.delay_frames
    }
}

#[derive(Clone, Debug)]
struct CombFilter {
    buffer: Vec<f32>,
    index: usize,
    filter_store: f32,
}

impl CombFilter {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length.max(1)],
            index: 0,
            filter_store: 0.0,
        }
    }

    fn process(&mut self, input: f32, feedback: f32, damping: f32) -> f32 {
        let index = self.index.min(self.buffer.len().saturating_sub(1));
        let Some(slot) = self.buffer.get_mut(index) else {
            return 0.0;
        };
        let output = finite_or_zero(*slot);
        self.filter_store = finite_or_zero(output * (1.0 - damping) + self.filter_store * damping);
        *slot = finite_or_zero(input + self.filter_store * feedback);
        self.index = if index + 1 >= self.buffer.len() {
            0
        } else {
            index + 1
        };
        output
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
        self.filter_store = 0.0;
    }

    fn memory_bytes(&self) -> usize {
        self.buffer.len() * std::mem::size_of::<f32>()
    }
}

#[derive(Clone, Debug)]
struct AllpassFilter {
    buffer: Vec<f32>,
    index: usize,
}

impl AllpassFilter {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length.max(1)],
            index: 0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let index = self.index.min(self.buffer.len().saturating_sub(1));
        let Some(slot) = self.buffer.get_mut(index) else {
            return 0.0;
        };
        let buffered = finite_or_zero(*slot);
        let output = -input + buffered;
        *slot = finite_or_zero(input + buffered * 0.5);
        self.index = if index + 1 >= self.buffer.len() {
            0
        } else {
            index + 1
        };
        output
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
    }

    fn memory_bytes(&self) -> usize {
        self.buffer.len() * std::mem::size_of::<f32>()
    }
}

/// Deterministic Freeverb-style reverb network (8 damped combs + 4 series allpasses per channel).
#[derive(Clone, Debug)]
pub struct ReverbEffect {
    combs: Vec<Vec<CombFilter>>,
    allpasses: Vec<Vec<AllpassFilter>>,
    channels: usize,
    wet_mix: f32,
    feedback: f32,
    damping: f32,
    tail_frames: u64,
    elapsed_frames: u64,
}

impl ReverbEffect {
    /// Creates a preallocated sanitized reverb network.
    #[must_use]
    pub fn new(
        sample_rate: u32,
        channels: u16,
        room_size: f32,
        damping: f32,
        wet_mix: f32,
        tail_secs: f32,
    ) -> Self {
        let sample_rate = sample_rate.clamp(1, MAX_EFFECT_SAMPLE_RATE);
        let channels = usize::from(channels.max(1)).min(MAX_EFFECT_CHANNELS);
        let room_size = clamp_or(room_size, 0.0, 1.0, REVERB_DEFAULT_ROOM_SIZE);
        let damping = clamp_or(damping, 0.0, 1.0, REVERB_DEFAULT_DAMPING);
        let wet_mix = clamp_or(wet_mix, 0.0, 1.0, REVERB_DEFAULT_WET_MIX);
        let tail_secs = clamp_or(
            tail_secs,
            REVERB_MIN_TAIL_SECS,
            REVERB_MAX_TAIL_SECS,
            REVERB_DEFAULT_TAIL_SECS,
        );
        let scale = f64::from(sample_rate) / 44_100.0;
        let scaled = |length: usize| ((length as f64 * scale).round() as usize).max(1);
        let combs = (0..channels)
            .map(|channel| {
                let spread = if channel % 2 == 1 {
                    scaled(FREEVERB_STEREO_SPREAD)
                } else {
                    0
                };
                FREEVERB_COMBS
                    .iter()
                    .map(|length| CombFilter::new(scaled(*length) + spread))
                    .collect()
            })
            .collect();
        let allpasses = (0..channels)
            .map(|channel| {
                let spread = if channel % 2 == 1 {
                    scaled(FREEVERB_STEREO_SPREAD)
                } else {
                    0
                };
                FREEVERB_ALLPASSES
                    .iter()
                    .map(|length| AllpassFilter::new(scaled(*length) + spread))
                    .collect()
            })
            .collect();
        Self {
            combs,
            allpasses,
            channels,
            wet_mix,
            feedback: 0.7 + 0.28 * room_size,
            damping: damping * 0.4,
            tail_frames: (f64::from(sample_rate) * f64::from(tail_secs)).round() as u64,
            elapsed_frames: 0,
        }
    }

    /// Processes one interleaved frame; `wet_fade` fades the wet tail in `0.0..=1.0`.
    pub fn process_frame(&mut self, frame: &mut [f32], wet_fade: f32) {
        let wet_fade = if wet_fade.is_finite() {
            wet_fade.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let tail_env = if self.tail_frames > 0 && self.elapsed_frames >= self.tail_frames {
            0.0
        } else {
            1.0
        };
        for channel in 0..self.channels {
            let Some(sample) = frame.get_mut(channel) else {
                break;
            };
            let dry = finite_or_zero(*sample);
            let input = dry * 0.015;
            let mut sum = 0.0_f32;
            if let Some(combs) = self.combs.get_mut(channel) {
                for comb in combs {
                    sum += comb.process(input, self.feedback, self.damping);
                }
            }
            if let Some(allpasses) = self.allpasses.get_mut(channel) {
                for allpass in allpasses {
                    sum = allpass.process(sum);
                }
            }
            let wet = finite_or_zero(sum) * self.wet_mix * wet_fade * tail_env;
            *sample = finite_or_zero(dry + wet);
        }
        self.elapsed_frames = self.elapsed_frames.saturating_add(1);
    }

    /// Clears all comb/allpass state deterministically.
    pub fn reset(&mut self) {
        for combs in &mut self.combs {
            for comb in combs {
                comb.reset();
            }
        }
        for allpasses in &mut self.allpasses {
            for allpass in allpasses {
                allpass.reset();
            }
        }
        self.elapsed_frames = 0;
    }

    /// Preallocated state memory in bytes.
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        let combs: usize = self
            .combs
            .iter()
            .flatten()
            .map(CombFilter::memory_bytes)
            .sum();
        let allpasses: usize = self
            .allpasses
            .iter()
            .flatten()
            .map(AllpassFilter::memory_bytes)
            .sum();
        combs + allpasses
    }

    /// Bounded tail length in frames.
    #[must_use]
    pub fn tail_frames(&self) -> u64 {
        self.tail_frames
    }
}

/// Soft-clip saturation with optional fixed 2x oversampling (preallocated state).
#[derive(Clone, Debug)]
pub struct SaturationEffect {
    channels: usize,
    drive: f32,
    drive_norm: f32,
    mix: f32,
    oversample: bool,
    previous: Vec<f32>,
}

impl SaturationEffect {
    /// Creates a sanitized saturation processor.
    #[must_use]
    pub fn new(
        _sample_rate: u32,
        channels: u16,
        drive_db: f32,
        mix: f32,
        oversample: bool,
    ) -> Self {
        let channels = usize::from(channels.max(1)).min(MAX_EFFECT_CHANNELS);
        let drive_db = clamp_or(
            drive_db,
            0.0,
            SATURATION_MAX_DRIVE_DB,
            SATURATION_DEFAULT_DRIVE_DB,
        );
        let mix = clamp_or(mix, 0.0, 1.0, SATURATION_DEFAULT_MIX);
        let drive = 10.0_f32.powf(drive_db / 20.0);
        let drive_norm = if drive > 1e-4 { drive.tanh() } else { 1.0 };
        Self {
            channels,
            drive,
            drive_norm: drive_norm.max(1e-4),
            mix,
            oversample,
            previous: vec![0.0; channels],
        }
    }

    fn shape(&self, value: f32) -> f32 {
        let driven = self.drive * finite_or_zero(value);
        let shaped = if driven.is_finite() {
            driven.tanh() / self.drive_norm
        } else {
            0.0
        };
        finite_or_zero(shaped)
    }

    /// Processes one interleaved frame; `wet_fade` fades the effect to bypass.
    pub fn process_frame(&mut self, frame: &mut [f32], wet_fade: f32) {
        let wet_fade = if wet_fade.is_finite() {
            wet_fade.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let effective_mix = self.mix * wet_fade;
        for channel in 0..self.channels {
            let Some(sample) = frame.get_mut(channel) else {
                break;
            };
            let dry = finite_or_zero(*sample);
            let wet = if self.oversample {
                let previous = self.previous[channel];
                let mid = (previous + dry) * 0.5;
                (self.shape(previous) + 2.0 * self.shape(mid) + self.shape(dry)) * 0.25
            } else {
                self.shape(dry)
            };
            self.previous[channel] = dry;
            *sample = finite_or_zero(dry * (1.0 - effective_mix) + wet * effective_mix);
        }
    }

    /// Clears oversampling history.
    pub fn reset(&mut self) {
        self.previous.fill(0.0);
    }

    /// Preallocated state memory in bytes.
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        self.previous.len() * std::mem::size_of::<f32>()
    }
}

/// Deterministic seeded noise/oscillator band-sweep riser with bounded duration.
#[derive(Clone, Debug)]
pub struct RiserEffect {
    channels: usize,
    sample_rate: f32,
    duration_frames: u64,
    elapsed_frames: u64,
    start_hz: f32,
    end_hz: f32,
    gain: f32,
    initial_seed: u32,
    rng_state: u32,
    phase: f64,
    current_hz: f32,
    frequency_countdown: u32,
    band_low: Vec<f32>,
    band_band: Vec<f32>,
    noise: Vec<f32>,
}

impl RiserEffect {
    /// Creates a sanitized preallocated riser processor.
    #[must_use]
    pub fn new(
        sample_rate: u32,
        channels: u16,
        duration_secs: f32,
        start_hz: f32,
        end_hz: f32,
        gain_db: f32,
        seed: u32,
    ) -> Self {
        let sample_rate = sample_rate.clamp(1, MAX_EFFECT_SAMPLE_RATE);
        let channels = usize::from(channels.max(1)).min(MAX_EFFECT_CHANNELS);
        let duration_secs = clamp_or(
            duration_secs,
            RISER_MIN_DURATION_SECS,
            RISER_MAX_DURATION_SECS,
            RISER_MAX_DURATION_SECS.min(2.0),
        );
        let start_hz = clamp_or(start_hz, RISER_MIN_HZ, RISER_MAX_HZ, RISER_DEFAULT_START_HZ);
        let end_hz = clamp_or(end_hz, RISER_MIN_HZ, RISER_MAX_HZ, RISER_DEFAULT_END_HZ);
        let gain_db = clamp_or(
            gain_db,
            RISER_MIN_GAIN_DB,
            RISER_MAX_GAIN_DB,
            RISER_DEFAULT_GAIN_DB,
        );
        let seed = if seed == 0 { RISER_DEFAULT_SEED } else { seed };
        Self {
            channels,
            sample_rate: sample_rate as f32,
            duration_frames: (f64::from(sample_rate) * f64::from(duration_secs))
                .round()
                .max(1.0) as u64,
            elapsed_frames: 0,
            start_hz,
            end_hz,
            gain: 10.0_f32.powf(gain_db / 20.0),
            initial_seed: seed,
            rng_state: seed,
            phase: 0.0,
            current_hz: start_hz,
            frequency_countdown: 0,
            band_low: vec![0.0; channels],
            band_band: vec![0.0; channels],
            noise: vec![0.0; channels],
        }
    }

    fn next_noise(&mut self) -> f32 {
        let mut state = self.rng_state;
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        self.rng_state = if state == 0 {
            RISER_DEFAULT_SEED
        } else {
            state
        };
        let normalized = (self.rng_state as f64) / (u32::MAX as f64);
        ((normalized * 2.0 - 1.0) as f32).clamp(-1.0, 1.0)
    }

    /// Processes one interleaved frame as an additive overlay; `wet_fade` in `0.0..=1.0`.
    pub fn process_frame(&mut self, frame: &mut [f32], wet_fade: f32) {
        if self.elapsed_frames >= self.duration_frames {
            return;
        }
        let wet_fade = if wet_fade.is_finite() {
            wet_fade.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let progress =
            (self.elapsed_frames as f32 / self.duration_frames.max(1) as f32).clamp(0.0, 1.0);
        if self.frequency_countdown == 0 {
            let ratio = (self.end_hz / self.start_hz).max(1e-3);
            self.current_hz =
                (self.start_hz * ratio.powf(progress)).clamp(RISER_MIN_HZ, RISER_MAX_HZ);
            self.frequency_countdown = 63;
        } else {
            self.frequency_countdown -= 1;
        }
        let envelope = progress * progress;
        let sin = (2.0 * std::f64::consts::PI * self.phase).sin() as f32;
        self.phase += f64::from(self.current_hz) / f64::from(self.sample_rate);
        if self.phase >= 1.0 {
            self.phase -= self.phase.floor();
        }
        for channel in 0..self.channels {
            let noise = self.next_noise();
            self.noise[channel] = noise;
            let f = (2.0 * PI * self.current_hz / self.sample_rate).clamp(0.001, 0.49);
            let q = 0.5_f32;
            let low = self.band_low[channel] + f * self.band_band[channel];
            let high = noise - low - q * self.band_band[channel];
            let band = self.band_band[channel] + f * high;
            self.band_low[channel] = finite_or_zero(low);
            self.band_band[channel] = finite_or_zero(band);
            let value = (sin * 0.4 + finite_or_zero(band) * 0.6) * envelope * self.gain * wet_fade;
            if let Some(sample) = frame.get_mut(channel) {
                *sample = finite_or_zero(finite_or_zero(*sample) + value);
            }
        }
        self.elapsed_frames = self.elapsed_frames.saturating_add(1);
    }

    /// Returns `true` after the bounded duration has elapsed.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.elapsed_frames >= self.duration_frames
    }

    /// Clears all filter/oscillator state deterministically.
    pub fn reset(&mut self) {
        self.elapsed_frames = 0;
        self.rng_state = self.initial_seed;
        self.phase = 0.0;
        self.current_hz = self.start_hz;
        self.frequency_countdown = 0;
        self.band_low.fill(0.0);
        self.band_band.fill(0.0);
        self.noise.fill(0.0);
    }

    /// Preallocated state memory in bytes.
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        (self.band_low.len() + self.band_band.len() + self.noise.len()) * std::mem::size_of::<f32>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo_frame(left: f32, right: f32) -> [f32; 2] {
        [left, right]
    }

    #[test]
    fn delay_is_preallocated_bounded_and_decays() {
        let mut delay = DelayEffect::new(1_000, 2, 0.1, 0.5, 0.5, false, 20_000.0);
        assert_eq!(delay.delay_frames(), 100);
        assert!(delay.memory_bytes() >= 2 * 100 * 4);
        let mut peak = 0.0_f32;
        for index in 0..2_000 {
            let input = if index == 0 { 1.0 } else { 0.0 };
            let mut frame = stereo_frame(input, input);
            delay.process_frame(&mut frame, 1.0);
            assert!(frame.iter().all(|sample| sample.is_finite()));
            peak = peak.max(frame[0].abs());
            if index == 100 {
                assert!((frame[0] - 0.5).abs() < 1e-4);
            }
            if index == 200 {
                assert!((frame[0] - 0.25).abs() < 1e-4);
            }
            if index == 300 {
                assert!((frame[0] - 0.125).abs() < 1e-4);
            }
        }
        assert!(peak <= 1.5);
        // Invalid parameters sanitize to finite bounded state.
        let mut sanitized =
            DelayEffect::new(48_000, 2, f32::NAN, f32::INFINITY, f32::NAN, true, -5.0);
        let mut frame = stereo_frame(f32::NAN, f32::INFINITY);
        sanitized.process_frame(&mut frame, f32::NAN);
        assert!(frame.iter().all(|sample| sample.is_finite()));
    }

    #[test]
    fn ping_pong_delay_crossfeeds_stereo_channels_deterministically() {
        let mut left_delay = DelayEffect::new(1_000, 2, 0.05, 0.5, 0.5, true, 20_000.0);
        let mut right_delay = DelayEffect::new(1_000, 2, 0.05, 0.5, 0.5, true, 20_000.0);
        let mut left_frames = Vec::new();
        let mut right_frames = Vec::new();
        for index in 0..100 {
            let input = if index == 0 { 1.0 } else { 0.0 };
            let mut a = stereo_frame(input, 0.0);
            let mut b = stereo_frame(input, 0.0);
            left_delay.process_frame(&mut a, 1.0);
            right_delay.process_frame(&mut b, 1.0);
            assert_eq!(a, b, "repeated runs must be bit-identical");
            left_frames.push(a[0]);
            right_frames.push(a[1]);
        }
        assert!(left_frames[0] > 0.9);
        // The first repeat appears on the opposite channel after the 50-frame delay.
        assert!(right_frames[50].abs() > 0.4);
        assert!(left_frames[50].abs() < 0.1);
    }

    #[test]
    fn reverb_has_bounded_memory_and_decaying_tail() {
        let mut reverb = ReverbEffect::new(48_000, 2, 0.5, 0.4, 0.5, 1.0);
        assert!(reverb.memory_bytes() < 512 * 1024);
        assert!(reverb.tail_frames() <= 4 * 48_000);
        let mut energy_early = 0.0_f64;
        let mut energy_late = 0.0_f64;
        let mut left = reverb.clone();
        for index in 0..48_000 {
            let input = if index == 0 { 1.0 } else { 0.0 };
            let mut frame = stereo_frame(input, input);
            left.process_frame(&mut frame, 1.0);
            assert!(frame.iter().all(|sample| sample.is_finite()));
            let energy = f64::from(frame[0]) * f64::from(frame[0])
                + f64::from(frame[1]) * f64::from(frame[1]);
            if (1_000..8_000).contains(&index) {
                energy_early += energy;
            }
            if (30_000..40_000).contains(&index) {
                energy_late += energy;
            }
        }
        assert!(energy_early > energy_late, "reverb tail must decay");
        for _ in 0..64 {
            let mut frame = stereo_frame(0.0, 0.0);
            reverb.process_frame(&mut frame, 1.0);
            assert!(frame.iter().all(|sample| sample.is_finite()));
        }
        // Invalid parameters still produce finite output.
        let mut invalid = ReverbEffect::new(1_000, 2, f32::NAN, f32::INFINITY, f32::NAN, -4.0);
        let mut frame = stereo_frame(f32::NAN, 1.0);
        invalid.process_frame(&mut frame, 1.0);
        assert!(frame.iter().all(|sample| sample.is_finite()));
    }

    #[test]
    fn saturation_limits_harmonics_and_mix_zero_is_bypass() {
        let mut bypass = SaturationEffect::new(48_000, 1, 12.0, 0.0, false);
        let mut shaped = SaturationEffect::new(48_000, 1, 12.0, 1.0, false);
        let mut oversampled = SaturationEffect::new(48_000, 1, 12.0, 1.0, true);
        for step in 0..128 {
            let input = (step as f32 / 128.0) * 4.0 - 2.0;
            let mut dry = [input];
            let mut wet = [input];
            let mut over = [input];
            bypass.process_frame(&mut dry, 1.0);
            shaped.process_frame(&mut wet, 1.0);
            oversampled.process_frame(&mut over, 1.0);
            assert!(dry.iter().all(|sample| sample.is_finite()));
            assert!(wet.iter().all(|sample| sample.is_finite()));
            assert!(over.iter().all(|sample| sample.is_finite()));
            assert!((dry[0] - input).abs() < 1e-6, "mix=0 must bypass exactly");
            assert!(wet[0].abs() <= 1.05, "soft clip output must stay bounded");
            assert!(over[0].abs() <= 1.05);
        }
        // Larger drive is less linear than smaller drive.
        let mut low = SaturationEffect::new(48_000, 1, 0.0, 1.0, false);
        let mut high = SaturationEffect::new(48_000, 1, 18.0, 1.0, false);
        let mut low_out = [0.8_f32];
        let mut high_out = [0.8_f32];
        low.process_frame(&mut low_out, 1.0);
        high.process_frame(&mut high_out, 1.0);
        assert!(high_out[0] > low_out[0]);
    }

    #[test]
    fn riser_is_seeded_bounded_and_silent_after_duration() {
        let mut first = RiserEffect::new(8_000, 2, 0.25, 200.0, 4_000.0, -6.0, 42);
        let mut second = RiserEffect::new(8_000, 2, 0.25, 200.0, 4_000.0, -6.0, 42);
        let mut output = Vec::new();
        for _ in 0..3_000 {
            let mut a = stereo_frame(0.0, 0.0);
            let mut b = stereo_frame(0.0, 0.0);
            let finished = first.is_finished();
            first.process_frame(&mut a, 1.0);
            second.process_frame(&mut b, 1.0);
            assert_eq!(a, b, "riser must be deterministic for a given seed");
            assert!(a.iter().all(|sample| sample.is_finite()));
            if finished {
                assert_eq!(a, [0.0, 0.0], "riser must stop after bounded duration");
            }
            output.push(a[0]);
        }
        assert!(first.is_finished());
        let early: f32 = output[..200].iter().map(|sample| sample.abs()).sum();
        let late: f32 = output[1_500..2_000].iter().map(|sample| sample.abs()).sum();
        assert!(late > early, "riser envelope should rise");
        let mut paused = RiserEffect::new(8_000, 1, 0.5, 200.0, 1_000.0, -6.0, 7);
        let mut frame = [1.0_f32];
        paused.process_frame(&mut frame, 1.0);
        paused.reset();
        let mut fresh = RiserEffect::new(8_000, 1, 0.5, 200.0, 1_000.0, -6.0, 7);
        let mut fresh_frame = [1.0_f32];
        fresh.process_frame(&mut fresh_frame, 1.0);
        assert!((frame[0] - fresh_frame[0]).abs() < 1e-6);
    }
}
