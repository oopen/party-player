//! Bounded next-track preload handle and lifecycle types.
//!
//! Preloading is strictly bounded (duration, bytes, at most one active handle), cancellable and
//! designed to run off the UI/audio threads. The decoder-dependent worker is compiled behind the
//! `rodio` feature; the pure state/limits/cancellation APIs are always available and testable.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Default preload duration cap in seconds.
pub const PRELOAD_DEFAULT_MAX_SECS: f32 = 4.0;
/// Alias for the default preload duration cap.
pub const PRELOAD_MAX_SECS: f32 = PRELOAD_DEFAULT_MAX_SECS;
/// Default preload byte cap per deck (8 MiB).
pub const PRELOAD_DEFAULT_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Alias for the default preload byte cap.
pub const PRELOAD_MAX_BYTES: usize = PRELOAD_DEFAULT_MAX_BYTES;
/// Maximum simultaneous active preloads.
pub const PRELOAD_MAX_ACTIVE: usize = 1;

/// Sanitized preload resource limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreloadLimits {
    /// Maximum decoded duration in seconds (`0.1..=30.0`).
    pub max_secs: f32,
    /// Maximum decoded PCM bytes (`64 KiB ..= 64 MiB`).
    pub max_bytes: usize,
    /// Maximum active preloads (always clamped to 1 in the single-slot manager).
    pub max_active: usize,
}

impl Default for PreloadLimits {
    fn default() -> Self {
        Self {
            max_secs: PRELOAD_DEFAULT_MAX_SECS,
            max_bytes: PRELOAD_DEFAULT_MAX_BYTES,
            max_active: PRELOAD_MAX_ACTIVE,
        }
    }
}

impl PreloadLimits {
    /// Sanitizes limits into safe bounded ranges.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let max_secs = if self.max_secs.is_finite() {
            self.max_secs.clamp(0.1, 30.0)
        } else {
            PRELOAD_DEFAULT_MAX_SECS
        };
        let max_bytes = self.max_bytes.clamp(64 * 1024, 64 * 1024 * 1024);
        Self {
            max_secs,
            max_bytes,
            max_active: 1,
        }
    }

    /// Maximum decoded frames for a given sample rate/channel count, bounded by both caps.
    #[must_use]
    pub fn max_frames(&self, sample_rate: u32, channels: u16) -> usize {
        let limits = self.sanitized();
        let sample_rate = sample_rate.max(1);
        let channels = usize::from(channels.max(1));
        let by_secs = (f64::from(sample_rate) * f64::from(limits.max_secs)).floor() as usize;
        let bytes_per_frame = channels.saturating_mul(std::mem::size_of::<f32>()).max(1);
        let by_bytes = limits.max_bytes / bytes_per_frame;
        by_secs.min(by_bytes)
    }
}

/// Lifecycle state of a preload request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreloadState {
    /// Worker is still opening/seeking/decoding.
    Pending,
    /// Bounded PCM window is ready for adoption.
    Ready,
    /// Preparation failed (caller must fall back safely).
    Failed(String),
    /// Cancelled by queue/seek/profile/override/plan change or drop.
    Cancelled,
}

/// Diagnostics snapshot of a preload handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreloadStatus {
    /// Current lifecycle state.
    pub state: PreloadState,
    /// Whether cancellation was requested.
    pub cancelled: bool,
    /// Decoded frames currently buffered.
    pub frames: usize,
    /// Decoded bytes currently buffered.
    pub bytes: usize,
    /// Maximum frames allowed by the limits for the buffer sample rate/channels.
    pub max_frames: usize,
    /// Whether the ready buffer was already adopted.
    pub consumed: bool,
}

/// Bounded decoded PCM window prepared for the incoming transition deck.
#[derive(Clone, Debug, PartialEq)]
pub struct PreloadBuffer {
    /// Decoded sample rate in Hz.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
    /// Number of complete frames stored.
    pub frames: usize,
    /// Cue position in the incoming file corresponding to frame 0.
    pub incoming_start_secs: f64,
    /// Interleaved PCM samples (`frames * channels`, truncated to the byte cap).
    pub samples: Vec<f32>,
}

impl PreloadBuffer {
    /// Creates a bounded buffer, truncating samples to the limits and sanitizing non-finite values.
    #[must_use]
    pub fn new(
        sample_rate: u32,
        channels: u16,
        incoming_start_secs: f64,
        limits: PreloadLimits,
        mut samples: Vec<f32>,
    ) -> Self {
        let sample_rate = sample_rate.max(1);
        let channels = channels.max(1);
        let max_frames = limits.max_frames(sample_rate, channels);
        let max_samples = max_frames.saturating_mul(usize::from(channels));
        if samples.len() > max_samples {
            samples.truncate(max_samples);
        }
        let frames = samples.len() / usize::from(channels);
        let aligned_samples = frames.saturating_mul(usize::from(channels));
        samples.truncate(aligned_samples);
        for sample in &mut samples {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
        Self {
            sample_rate,
            channels,
            frames,
            incoming_start_secs: if incoming_start_secs.is_finite() && incoming_start_secs > 0.0 {
                incoming_start_secs
            } else {
                0.0
            },
            samples,
        }
    }

    /// Interleaved samples.
    #[must_use]
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// Consumes the buffer into its sample vector.
    #[must_use]
    pub fn into_samples(self) -> Vec<f32> {
        self.samples
    }

    /// Buffered memory in bytes.
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        self.samples.len() * std::mem::size_of::<f32>()
    }
}

struct PreloadInner {
    limits: PreloadLimits,
    state: PreloadState,
    buffer: Option<PreloadBuffer>,
    consumed: bool,
    generation: u64,
}

/// Cloneable handle for a single bounded preload request.
#[derive(Clone)]
pub struct PreloadHandle {
    inner: Arc<Mutex<PreloadInner>>,
    cancel: Arc<AtomicBool>,
}

impl std::fmt::Debug for PreloadHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreloadHandle")
            .field("status", &self.status())
            .finish()
    }
}

impl PreloadHandle {
    /// Creates a pending preload handle.
    #[must_use]
    pub fn new_pending(limits: PreloadLimits) -> Self {
        Self::with_generation(limits, 0)
    }

    /// Creates a pending preload handle tagged with a caller generation.
    #[must_use]
    pub fn with_generation(limits: PreloadLimits, generation: u64) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        Self {
            inner: Arc::new(Mutex::new(PreloadInner {
                limits: limits.sanitized(),
                state: PreloadState::Pending,
                buffer: None,
                consumed: false,
                generation,
            })),
            cancel,
        }
    }

    /// Requests cancellation; decoding workers must poll [`Self::is_cancelled`] periodically.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !matches!(inner.state, PreloadState::Failed(_)) {
            inner.state = PreloadState::Cancelled;
        }
        inner.buffer = None;
    }

    /// Whether cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Shared cancellation flag for worker loops.
    #[must_use]
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    /// Limit snapshot used by this handle.
    #[must_use]
    pub fn limits(&self) -> PreloadLimits {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .limits
    }

    /// Caller generation tag.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .generation
    }

    /// Current lifecycle state.
    #[must_use]
    pub fn state(&self) -> PreloadState {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .state
            .clone()
    }

    /// Whether the preload is still pending.
    #[must_use]
    pub fn is_pending(&self) -> bool {
        matches!(self.state(), PreloadState::Pending)
    }

    /// Whether a ready buffer is available to adopt.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        matches!(inner.state, PreloadState::Ready) && inner.buffer.is_some()
    }

    /// Diagnostic snapshot.
    #[must_use]
    pub fn status(&self) -> PreloadStatus {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (frames, bytes, max_frames) = match &inner.buffer {
            Some(buffer) => (
                buffer.frames,
                buffer.memory_bytes(),
                inner.limits.max_frames(buffer.sample_rate, buffer.channels),
            ),
            None => (0, 0, inner.limits.max_frames(48_000, 2)),
        };
        PreloadStatus {
            state: inner.state.clone(),
            cancelled: self.is_cancelled(),
            frames,
            bytes,
            max_frames,
            consumed: inner.consumed,
        }
    }

    /// Publishes a prepared buffer; ignored when cancelled or already failed.
    pub fn set_ready(&self, buffer: PreloadBuffer) -> bool {
        if self.is_cancelled() {
            return false;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !matches!(inner.state, PreloadState::Pending) {
            return false;
        }
        inner.state = PreloadState::Ready;
        inner.buffer = Some(buffer);
        inner.consumed = false;
        true
    }

    /// Publishes a preparation failure (ignored when cancelled).
    pub fn set_failed(&self, message: impl Into<String>) {
        if self.is_cancelled() {
            return;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(inner.state, PreloadState::Pending) {
            inner.state = PreloadState::Failed(message.into());
            inner.buffer = None;
        }
    }

    /// Adopts the ready buffer once, clearing the internal memory promptly.
    pub fn take_ready(&self) -> Option<PreloadBuffer> {
        if self.is_cancelled() {
            return None;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !matches!(inner.state, PreloadState::Ready) {
            return None;
        }
        let buffer = inner.buffer.take();
        if buffer.is_some() {
            inner.consumed = true;
        }
        buffer
    }

    /// Releases any buffered PCM immediately while keeping the state as cancelled.
    pub fn release_memory(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.buffer = None;
    }
}

/// Single-slot manager enforcing at most one in-flight preload and cancellation on replacement.
#[derive(Debug, Default)]
pub struct PreloadManager {
    current: Mutex<Option<PreloadHandle>>,
    next_generation: AtomicU64,
}

impl PreloadManager {
    /// Creates an empty single-slot preload manager.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the active preload (cancelling and dropping the previous handle).
    pub fn replace(&self, limits: PreloadLimits) -> PreloadHandle {
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed) + 1;
        let handle = PreloadHandle::with_generation(limits, generation);
        let mut current = self
            .current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(previous) = current.replace(handle.clone()) {
            previous.cancel();
            previous.release_memory();
        }
        handle
    }

    /// Cancels and clears the current preload, releasing its memory promptly.
    pub fn cancel_current(&self) -> bool {
        let mut current = self
            .current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(handle) = current.take() {
            handle.cancel();
            handle.release_memory();
            true
        } else {
            false
        }
    }

    /// Returns the active handle, if any.
    #[must_use]
    pub fn current(&self) -> Option<PreloadHandle> {
        self.current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Number of active preloads (0 or 1).
    #[must_use]
    pub fn active_count(&self) -> usize {
        usize::from(
            self.current
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some(),
        )
    }
}

/// Spawns a bounded background preload worker for `path` under the `rodio` feature.
///
/// The worker opens/seeks the incoming file, decodes at most `limits.max_frames` frames into
/// preallocated storage, applies the static incoming gain and publishes the result through the
/// returned handle. Cancellation is polled during decoding and releases memory promptly.
#[cfg(feature = "rodio")]
#[must_use]
pub fn spawn_preload_for_path(
    path: std::path::PathBuf,
    incoming_start_secs: f64,
    gain: f32,
    limits: PreloadLimits,
) -> PreloadHandle {
    let handle = PreloadHandle::new_pending(limits);
    let worker_handle = handle.clone();
    let limits = limits.sanitized();
    let cancel = handle.cancel_flag();
    let spawn_result = std::thread::Builder::new()
        .name("party-audio-preload".to_owned())
        .spawn(move || {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            match crate::playback::preload_transition_frames(
                &path,
                incoming_start_secs,
                gain,
                limits,
                cancel.as_ref(),
            ) {
                Ok(buffer) => {
                    let _ = worker_handle.set_ready(buffer);
                }
                Err(error) => {
                    if !cancel.load(Ordering::Relaxed) {
                        worker_handle.set_failed(error.to_string());
                    }
                }
            }
        });
    if let Err(error) = spawn_result {
        handle.set_failed(format!("preload thread spawn failed: {error}"));
    }
    handle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_cap_frames_by_duration_and_bytes() {
        let limits = PreloadLimits::default();
        let frames = limits.max_frames(48_000, 2);
        // 4 s at 48 kHz = 192000 frames = 1.5 MiB < 8 MiB cap.
        assert_eq!(frames, 192_000);
        let by_bytes = PreloadLimits {
            max_secs: 30.0,
            max_bytes: 64 * 1024,
            max_active: 1,
        };
        assert_eq!(by_bytes.max_frames(48_000, 2), 64 * 1024 / 8);
        let sanitized = PreloadLimits {
            max_secs: f32::NAN,
            max_bytes: 0,
            max_active: 9,
        }
        .sanitized();
        assert_eq!(sanitized.max_secs, PRELOAD_DEFAULT_MAX_SECS);
        assert_eq!(sanitized.max_bytes, 64 * 1024);
        assert_eq!(sanitized.max_active, 1);
    }

    #[test]
    fn buffer_truncates_and_sanitizes_to_bounds() {
        let limits = PreloadLimits {
            max_secs: 1.0,
            max_bytes: 64 * 1024, // sanitized minimum: 8192 frames stereo
            max_active: 1,
        };
        let mut samples = vec![0.5_f32; 1_000_000];
        samples[0] = f32::NAN;
        samples[1] = f32::INFINITY;
        let buffer = PreloadBuffer::new(48_000, 2, 12.5, limits, samples);
        assert_eq!(buffer.frames, 8192);
        assert_eq!(buffer.samples.len(), 16_384);
        assert!(buffer.memory_bytes() <= 64 * 1024);
        assert!(buffer.samples.iter().all(|sample| sample.is_finite()));
        assert_eq!(buffer.samples[0], 0.0);
        assert_eq!(buffer.samples[1], 0.0);
    }

    #[test]
    fn handle_lifecycle_cancel_ready_failed_and_adoption() {
        let handle = PreloadHandle::new_pending(PreloadLimits::default());
        assert!(handle.is_pending());
        let buffer = PreloadBuffer::new(48_000, 2, 0.0, PreloadLimits::default(), vec![0.25; 16]);
        assert!(handle.set_ready(buffer));
        assert!(handle.is_ready());
        let status = handle.status();
        assert_eq!(status.state, PreloadState::Ready);
        assert_eq!(status.frames, 8);
        assert!(status.bytes > 0);
        let adopted = handle.take_ready().expect("ready buffer adopted");
        assert_eq!(adopted.frames, 8);
        assert!(
            handle.take_ready().is_none(),
            "buffer can only be adopted once"
        );

        // Cancellation before readiness rejects late results and releases memory.
        let cancelled = PreloadHandle::new_pending(PreloadLimits::default());
        cancelled.cancel();
        assert!(cancelled.is_cancelled());
        assert_eq!(cancelled.state(), PreloadState::Cancelled);
        assert!(!cancelled.set_ready(PreloadBuffer::new(
            48_000,
            2,
            0.0,
            PreloadLimits::default(),
            vec![0.0; 8],
        )));
        assert!(cancelled.take_ready().is_none());

        // Failure state is terminal for pending requests.
        let failed = PreloadHandle::new_pending(PreloadLimits::default());
        failed.set_failed("decode failed");
        assert_eq!(
            failed.state(),
            PreloadState::Failed("decode failed".to_owned())
        );
        assert!(!failed.set_ready(PreloadBuffer::new(
            48_000,
            2,
            0.0,
            PreloadLimits::default(),
            vec![0.0; 8],
        )));

        // Dropping a ready handle releases its memory when drops propagate.
        let ready = PreloadHandle::new_pending(PreloadLimits::default());
        let buffer = PreloadBuffer::new(48_000, 2, 0.0, PreloadLimits::default(), vec![0.5; 1024]);
        assert!(ready.set_ready(buffer));
        let weak = Arc::downgrade(&ready.inner);
        ready.release_memory();
        assert_eq!(ready.status().bytes, 0);
        drop(ready);
        assert!(
            weak.upgrade()
                .is_none_or(|inner| inner.lock().is_ok_and(|inner| inner.buffer.is_none()))
        );
    }

    #[test]
    fn manager_enforces_single_active_preload_and_cancels_on_replace_and_drop() {
        let manager = PreloadManager::new();
        assert_eq!(manager.active_count(), 0);
        let first = manager.replace(PreloadLimits::default());
        assert_eq!(manager.active_count(), 1);
        assert!(first.is_pending());
        let second = manager.replace(PreloadLimits::default());
        assert_eq!(manager.active_count(), 1);
        assert!(first.is_cancelled(), "replaced preload must be cancelled");
        assert!(!second.is_cancelled());
        assert_eq!(second.generation(), 2);
        let buffer = PreloadBuffer::new(48_000, 2, 0.0, PreloadLimits::default(), vec![0.1; 32]);
        assert!(second.set_ready(buffer));
        assert!(manager.cancel_current());
        assert!(second.is_cancelled());
        assert_eq!(second.status().bytes, 0);
        assert_eq!(manager.active_count(), 0);
        assert!(!manager.cancel_current());
    }
}
