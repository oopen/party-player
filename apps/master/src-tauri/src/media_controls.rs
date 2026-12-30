//! OS media controls integration (MPRIS on Linux, native backends on other desktops via
//! `souvlaki`). Publishes the current track metadata/playback state and maps system media
//! keys/controls (play, pause, next, previous, seek, volume) onto the existing host actions.

use std::time::Duration;

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};
use tauri::Manager;

use super::{AppState, current_party_snapshot, host_vote_skip_action, playback_status};

#[derive(Clone, Debug, Default)]
struct PublishedState {
    playback_id: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    artwork_url: Option<String>,
    duration_ms: Option<u64>,
    status: &'static str,
    volume_milli: u32,
    progress_secs: Option<u64>,
}

pub(crate) struct MediaService {
    controls: MediaControls,
    last: Option<PublishedState>,
}

fn session_bus_available() -> bool {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|value| !value.is_empty()) {
        return true;
    }
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .map(|dir| dir.join("bus").exists())
        .unwrap_or(false)
}

fn media_controls_supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        session_bus_available()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

impl AppState {
    pub(crate) fn start_media_controls(&self) {
        if !media_controls_supported() {
            return;
        }
        let mut controls = match MediaControls::new(PlatformConfig {
            display_name: "Party Player",
            dbus_name: "partyplayer",
            hwnd: None,
        }) {
            Ok(controls) => controls,
            Err(error) => {
                eprintln!("media controls unavailable: {error}");
                return;
            }
        };
        let event_state = self.clone();
        if let Err(error) = controls.attach(move |event| {
            let state = event_state.clone();
            tauri::async_runtime::spawn(async move {
                handle_media_control_event(&state, event).await;
                sync_media_controls(&state);
            });
        }) {
            eprintln!("media controls attach failed: {error}");
            return;
        }
        if let Ok(mut slot) = self.media_controls.lock() {
            *slot = Some(MediaService {
                controls,
                last: None,
            });
        }
        sync_media_controls(self);
    }
}

async fn handle_media_control_event(state: &AppState, event: MediaControlEvent) {
    match event {
        MediaControlEvent::Play => state.audio.resume(),
        MediaControlEvent::Pause | MediaControlEvent::Stop => state.audio.pause(),
        MediaControlEvent::Toggle => {
            let status = state.audio.status();
            if status.paused {
                state.audio.resume();
            } else if status.playing {
                state.audio.pause();
            }
        }
        MediaControlEvent::Next => {
            // Linux MPRIS/desktop media controls use the democratic vote-skip path, never the
            // explicit host override. Errors such as an already-closed/duplicate vote are benign.
            if let Err(error) = host_vote_skip_action(state) {
                let lower = error.to_ascii_lowercase();
                if !lower.contains("already")
                    && !lower.contains("closed")
                    && !lower.contains("no track")
                    && !lower.contains("no skip motion")
                {
                    eprintln!("media control next vote-skip failed: {error}");
                }
            }
        }
        MediaControlEvent::Previous => {
            seek_to_position(state, 0.0).await;
        }
        MediaControlEvent::Seek(direction) => {
            let current = state.audio.status().position_secs.unwrap_or(0.0);
            let delta = 10.0;
            let target = match direction {
                SeekDirection::Forward => current + delta,
                SeekDirection::Backward => current - delta,
            };
            seek_to_position(state, target.max(0.0)).await;
        }
        MediaControlEvent::SeekBy(direction, duration) => {
            let current = state.audio.status().position_secs.unwrap_or(0.0);
            let delta = duration.as_secs_f64();
            let target = match direction {
                SeekDirection::Forward => current + delta,
                SeekDirection::Backward => current - delta,
            };
            seek_to_position(state, target.max(0.0)).await;
        }
        MediaControlEvent::SetPosition(position) => {
            seek_to_position(state, position.0.as_secs_f64()).await;
        }
        MediaControlEvent::SetVolume(volume) => {
            if let Err(error) = state.audio.set_volume(volume as f32) {
                eprintln!("media control volume failed: {error}");
            }
        }
        MediaControlEvent::Raise => {
            if let Some(app) = state.app.get()
                && let Some(window) = app.get_webview_window("main")
            {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
        MediaControlEvent::Quit
        | MediaControlEvent::OpenUri(_)
        | MediaControlEvent::SetShuffle(_) => {}
        _ => {}
    }
}

async fn seek_to_position(state: &AppState, position_secs: f64) {
    let audio = state.audio.clone();
    let target = position_secs.max(0.0);
    let result = tauri::async_runtime::spawn_blocking(move || audio.seek(target)).await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => eprintln!("media control seek failed: {error}"),
        Err(error) => eprintln!("media control seek task failed: {error}"),
    }
}

fn compute_published(state: &AppState) -> PublishedState {
    let snapshot = current_party_snapshot(state).ok();
    let playback = playback_status(state);
    let current = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.current_playback.clone());
    let (playback_id, title, artist, album, duration_ms) = match current.as_ref() {
        Some(current) => {
            let provider = if current.provider == "soundcloud" {
                "SoundCloud"
            } else if current.provider == "youtube" {
                "YouTube"
            } else {
                "Party Player"
            };
            let artist = current
                .display_name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "Guest".to_owned());
            (
                Some(current.playback_id.to_string()),
                Some(current.title.clone()),
                Some(artist),
                Some(format!("Party Player · {provider}")),
                playback
                    .duration_secs
                    .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                    .map(|seconds| (seconds * 1000.0).round().max(0.0) as u64),
            )
        }
        None => (None, None, None, None, None),
    };
    let artwork_url = current.as_ref().and_then(|current| {
        let guard = state.guest_server.lock().ok()?;
        let handle = guard.as_ref()?;
        let local_url = handle.info().local_url.trim_end_matches('/');
        Some(format!(
            "{local_url}/api/thumbnail/{}/{}",
            current.provider, current.source_id
        ))
    });
    let status = if playback.playing && !playback.paused {
        "playing"
    } else if current.is_some() && (playback.playing || playback.paused || playback.preparing) {
        "paused"
    } else {
        "stopped"
    };
    let progress_secs = if status == "stopped" {
        None
    } else {
        playback
            .position_secs
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .map(|seconds| seconds.floor() as u64)
    };
    PublishedState {
        playback_id,
        title,
        artist,
        album,
        artwork_url,
        duration_ms,
        status,
        volume_milli: (playback.volume.clamp(0.0, 1.0) * 1000.0).round() as u32,
        progress_secs,
    }
}

pub(crate) fn sync_media_controls(state: &AppState) {
    let Ok(mut guard) = state.media_controls.lock() else {
        return;
    };
    let Some(service) = guard.as_mut() else {
        return;
    };
    let next = compute_published(state);
    let previous = service.last.clone();
    let metadata_changed = previous.as_ref().is_none_or(|previous| {
        previous.playback_id != next.playback_id
            || previous.title != next.title
            || previous.artist != next.artist
            || previous.album != next.album
            || previous.artwork_url != next.artwork_url
            || previous.duration_ms != next.duration_ms
    });
    if metadata_changed || previous.is_none() {
        let metadata = MediaMetadata {
            title: next.title.as_deref(),
            album: next.album.as_deref(),
            artist: next.artist.as_deref(),
            cover_url: next.artwork_url.as_deref(),
            duration: next.duration_ms.map(Duration::from_millis),
        };
        let _ = service.controls.set_metadata(metadata);
    }
    let playback_changed = metadata_changed
        || previous.as_ref().is_none_or(|previous| {
            previous.status != next.status || previous.progress_secs != next.progress_secs
        });
    if playback_changed {
        let progress = next
            .progress_secs
            .map(|seconds| MediaPosition(Duration::from_secs(seconds)));
        let playback = match next.status {
            "playing" => MediaPlayback::Playing { progress },
            "paused" => MediaPlayback::Paused { progress },
            _ => MediaPlayback::Stopped,
        };
        let _ = service.controls.set_playback(playback);
    }
    #[cfg(target_os = "linux")]
    {
        let volume_changed = previous
            .as_ref()
            .is_none_or(|previous| previous.volume_milli != next.volume_milli);
        if volume_changed {
            let _ = service
                .controls
                .set_volume(f64::from(next.volume_milli) / 1000.0);
        }
    }
    service.last = Some(next);
}
