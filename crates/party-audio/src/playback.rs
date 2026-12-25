//! Real audio output backend using `rodio` 0.23 (cpal).
//!
//! This module is compiled only when the `rodio` feature is enabled. It is intentionally thin:
//! the Master app owns a single [`AudioPlayer`] and asks it to play a cached local file with a
//! fade-in, stop with a fade-out, pause/resume, and report its status.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use thiserror::Error;

/// Errors returned by the audio playback backend.
#[derive(Debug, Error)]
pub enum AudioError {
    /// No output device could be opened.
    #[error("audio output unavailable: {0}")]
    OutputUnavailable(String),

    /// The audio file could not be decoded (unsupported codec/container or corrupt file).
    #[error("failed to decode {path}: {message}")]
    Decode {
        /// File that failed to decode.
        path: String,
        /// Decoder error message.
        message: String,
    },

    /// Filesystem error opening the file.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Internal state lock was poisoned.
    #[error("playback state is unavailable")]
    StatePoisoned,
}

/// Serializable-ish status snapshot for the UI.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackStatus {
    /// Whether a track is loaded and not yet finished.
    pub playing: bool,
    /// Whether playback is paused.
    pub paused: bool,
    /// Path of the active file, if any.
    pub path: Option<String>,
    /// Playback position in seconds, if available.
    pub position_secs: Option<f64>,
    /// Current output volume (`0.0..=1.0`).
    pub volume: f32,
}

struct Active {
    player: Player,
    _sink: MixerDeviceSink,
    path: PathBuf,
}

/// Single-track audio player with fades, pause/resume and volume control.
#[derive(Clone)]
pub struct AudioPlayer {
    active: Arc<Mutex<Option<Active>>>,
    volume: Arc<Mutex<f32>>,
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioPlayer {
    /// Creates a player with no active output device; the device is opened lazily on `play_file`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            active: Arc::new(Mutex::new(None)),
            volume: Arc::new(Mutex::new(1.0)),
        }
    }

    /// Plays `path` from the start with a fade-in (seconds; 0 disables the fade).
    ///
    /// Any currently active track is stopped immediately. The device is opened lazily, so
    /// decode errors and missing audio hardware are reported when playback is requested, not at
    /// application startup.
    pub fn play_file(&self, path: &Path, fade_in_secs: f64) -> Result<(), AudioError> {
        let volume = *self.volume.lock().map_err(|_| AudioError::StatePoisoned)?;
        let mut guard = self.active.lock().map_err(|_| AudioError::StatePoisoned)?;
        if let Some(previous) = guard.take() {
            previous.player.stop();
        }

        let sink = DeviceSinkBuilder::open_default_sink()
            .map_err(|error| AudioError::OutputUnavailable(error.to_string()))?;
        let player = Player::connect_new(sink.mixer());
        let file = BufReader::new(File::open(path)?);
        let decoder = Decoder::try_from(file).map_err(|error| AudioError::Decode {
            path: path.display().to_string(),
            message: error.to_string(),
        })?;

        player.set_volume(volume);
        let fade = if fade_in_secs.is_finite() && fade_in_secs > 0.0 {
            fade_in_secs
        } else {
            0.0
        };
        if fade > 0.0 {
            player.append(decoder.fade_in(Duration::from_secs_f64(fade)));
        } else {
            player.append(decoder);
        }

        *guard = Some(Active {
            player,
            _sink: sink,
            path: path.to_path_buf(),
        });
        Ok(())
    }

    /// Stops the current track with a fade-out; returns immediately while the fade runs on a
    /// background thread.
    pub fn stop_with_fade(&self, fade_out_secs: f64) {
        let Ok(mut guard) = self.active.lock() else {
            return;
        };
        let Some(active) = guard.take() else {
            return;
        };
        drop(guard);

        if !fade_out_secs.is_finite() || fade_out_secs <= 0.0 {
            active.player.stop();
            return;
        }
        let steps: u32 = 24;
        let start_volume = active.player.volume();
        let step_duration = Duration::from_secs_f64(fade_out_secs / f64::from(steps));
        thread::spawn(move || {
            for step in 1..=steps {
                let remaining = 1.0 - f32::from(step as u16) / f32::from(steps as u16);
                active.player.set_volume(start_volume * remaining.max(0.0));
                thread::sleep(step_duration);
            }
            active.player.stop();
        });
    }

    /// Stops playback immediately (no fade; used for emergency cleanup).
    pub fn stop_immediate(&self) {
        if let Ok(mut guard) = self.active.lock()
            && let Some(active) = guard.take()
        {
            active.player.stop();
        }
    }

    /// Pauses the active track, if any.
    pub fn pause(&self) {
        if let Ok(guard) = self.active.lock()
            && let Some(active) = guard.as_ref()
        {
            active.player.pause();
        }
    }

    /// Resumes the active track, if any.
    pub fn resume(&self) {
        if let Ok(guard) = self.active.lock()
            && let Some(active) = guard.as_ref()
        {
            active.player.play();
        }
    }

    /// Sets the output volume (`0.0..=1.0`) for the active and future tracks.
    pub fn set_volume(&self, volume: f32) -> Result<(), AudioError> {
        let clamped = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let mut stored = self.volume.lock().map_err(|_| AudioError::StatePoisoned)?;
        *stored = clamped;
        if let Ok(guard) = self.active.lock()
            && let Some(active) = guard.as_ref()
        {
            active.player.set_volume(clamped);
        }
        Ok(())
    }

    /// Returns the current playback status.
    #[must_use]
    pub fn status(&self) -> PlaybackStatus {
        let volume = self.volume.lock().map(|value| *value).unwrap_or(1.0);
        let Ok(guard) = self.active.lock() else {
            return PlaybackStatus {
                playing: false,
                paused: false,
                path: None,
                position_secs: None,
                volume,
            };
        };
        match guard.as_ref() {
            Some(active) => {
                let finished = active.player.empty();
                PlaybackStatus {
                    playing: !finished,
                    paused: active.player.is_paused(),
                    path: Some(active.path.display().to_string()),
                    position_secs: Some(active.player.get_pos().as_secs_f64()),
                    volume,
                }
            }
            None => PlaybackStatus {
                playing: false,
                paused: false,
                path: None,
                position_secs: None,
                volume,
            },
        }
    }
}
