//! `party-audio` — playback primitives for party-player.
//!
//! - [`fade`] contains pure, backend-independent fade envelopes (tested offline).
//! - [`playback`] (feature `rodio`) contains the cpal/rodio output backend used by the Master.
//!
//! Keeping fade math here rather than inside the backend lets the future Android (AAudio) and
//! desktop engines share identical envelopes.

pub mod fade;

#[cfg(feature = "rodio")]
pub mod playback;

pub use fade::{FadeCurve, FadeEnvelope};

#[cfg(feature = "rodio")]
pub use playback::{AudioError, AudioPlayer, PlaybackStatus};
