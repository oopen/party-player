//! Android background media playback integration.
//!
//! On Android this module registers the `MediaPlugin` Tauri mobile plugin, drives the
//! foreground `MediaPlaybackService` (notification, MediaSession, audio focus, wake lock)
//! from the monitor loop, and forwards media-button/notification/audio-focus events back
//! to Rust through a callback. On every other target the API is a no-op so desktop builds
//! compile unchanged.
//!
//! Integration points (see `lib.rs`):
//! - add the plugin in the Tauri builder: `.plugin(android_media::plugin())`
//! - register a callback once in `setup`: `android_media::set_action_handler(...)`
//! - call `android_media::sync_playback(&state)` whenever playback metadata/state changes
//!   (the monitor loop is sufficient; it deduplicates unchanged state)
//! - call `android_media::stop()` when tearing playback down completely

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use serde::Serialize;

/// Action requested from Android (notification button, MediaSession/headset button, or
/// audio-focus loss).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaAction {
    Play,
    Pause,
    Toggle,
    Next,
    Stop,
}

/// Playback state mirrored into the Android foreground service/notification.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AndroidMediaState {
    /// True only while audio is actively running (keeps the foreground service alive).
    pub(crate) playing: bool,
    /// True while a track is loaded but paused (notification stays available).
    pub(crate) paused: bool,
    pub(crate) title: Option<String>,
    pub(crate) artist: Option<String>,
    /// Local path to the cached track thumbnail, if any (shown as notification/lock-screen art).
    pub(crate) artwork_path: Option<String>,
    /// Whether a next queue item exists (enables the next action).
    pub(crate) has_next: bool,
}

impl AndroidMediaState {
    pub(crate) fn playing(title: impl Into<String>, artist: Option<&str>, has_next: bool) -> Self {
        Self {
            playing: true,
            paused: false,
            title: Some(title.into()),
            artist: artist.map(str::to_owned),
            artwork_path: None,
            has_next,
        }
    }

    pub(crate) fn paused(title: impl Into<String>, artist: Option<&str>, has_next: bool) -> Self {
        Self {
            playing: false,
            paused: true,
            title: Some(title.into()),
            artist: artist.map(str::to_owned),
            artwork_path: None,
            has_next,
        }
    }

    pub(crate) fn stopped() -> Self {
        Self::default()
    }

    /// Attaches (or clears) the cached thumbnail path displayed as artwork.
    pub(crate) fn with_artwork(mut self, artwork_path: Option<&std::path::Path>) -> Self {
        self.artwork_path = artwork_path.map(|path| path.to_string_lossy().into_owned());
        self
    }
}

/// Registers the Android mobile plugin. Safe to call on every platform (desktop is a no-op
/// Tauri plugin).
pub(crate) fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    #[cfg(target_os = "android")]
    {
        imp::plugin()
    }
    #[cfg(not(target_os = "android"))]
    {
        tauri::plugin::Builder::new("android-media").build()
    }
}

/// Registers the callback invoked for actions coming from Android media controls.
///
/// The callback runs on a dedicated background worker thread, never on the Android UI/JNI
/// thread, so it may block or call back into `sync_playback`.
pub(crate) fn set_action_handler<F>(handler: F)
where
    F: Fn(MediaAction) + Send + Sync + 'static,
{
    #[cfg(target_os = "android")]
    imp::set_action_handler(handler);
    #[cfg(not(target_os = "android"))]
    let _ = handler;
}

/// Mirrors the current playback state into the Android service/notification. Unchanged
/// states are ignored, so this is cheap to call from the monitor loop.
pub(crate) fn sync_playback(state: &AndroidMediaState) {
    #[cfg(target_os = "android")]
    imp::sync_playback(state);
    #[cfg(not(target_os = "android"))]
    let _ = state;
}

/// Stops the Android playback service and clears its notification/media session.
pub(crate) fn stop() {
    #[cfg(target_os = "android")]
    imp::stop();
}

#[cfg(target_os = "android")]
mod imp {
    use std::sync::{Arc, Mutex, OnceLock, mpsc};

    use serde_json::{Value, json};
    use tauri::Wry;
    use tauri::ipc::{Channel, InvokeResponseBody};
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};

    use super::{AndroidMediaState, MediaAction};

    type ActionHandler = Arc<dyn Fn(MediaAction) + Send + Sync>;

    static ACTION_HANDLER: OnceLock<Mutex<Option<ActionHandler>>> = OnceLock::new();
    static ACTION_SENDER: OnceLock<mpsc::Sender<MediaAction>> = OnceLock::new();

    struct BridgeState {
        handle: Option<PluginHandle<Wry>>,
        last: Option<AndroidMediaState>,
        listener_ready: bool,
    }

    static BRIDGE: OnceLock<Mutex<BridgeState>> = OnceLock::new();
    static SYNC_LOCK: Mutex<()> = Mutex::new(());

    fn bridge() -> &'static Mutex<BridgeState> {
        BRIDGE.get_or_init(|| {
            Mutex::new(BridgeState {
                handle: None,
                last: None,
                listener_ready: false,
            })
        })
    }

    pub(super) fn plugin() -> TauriPlugin<Wry> {
        Builder::new("android-media")
            .setup(|_app, api| {
                let handle =
                    api.register_android_plugin("app.partyplayer.master", "MediaPlugin")?;
                let mut guard = bridge()
                    .lock()
                    .map_err(|_| std::io::Error::other("android media bridge lock poisoned"))?;
                guard.handle = Some(handle);
                Ok(())
            })
            .build()
    }

    fn plugin_handle() -> Option<PluginHandle<Wry>> {
        bridge().lock().ok().and_then(|guard| guard.handle.clone())
    }

    fn ensure_listener(handle: &PluginHandle<Wry>) -> bool {
        if bridge().lock().is_ok_and(|guard| guard.listener_ready) {
            return true;
        }

        let channel: Channel<serde_json::Value> = Channel::new(|body| {
            if let InvokeResponseBody::Json(json) = body {
                handle_media_event_json(&json);
            }
            Ok(())
        });
        let payload = json!({ "handler": channel });
        match handle.run_mobile_plugin::<Value>("setEventListener", payload) {
            Ok(_) => {
                if let Ok(mut guard) = bridge().lock() {
                    guard.listener_ready = true;
                }
                true
            }
            Err(error) => {
                eprintln!("android media event listener setup failed: {error}");
                false
            }
        }
    }

    pub(super) fn set_action_handler<F>(handler: F)
    where
        F: Fn(MediaAction) + Send + Sync + 'static,
    {
        let slot = ACTION_HANDLER.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(Arc::new(handler));
        }
    }

    pub(super) fn sync_playback(state: &AndroidMediaState) {
        let Ok(_guard) = SYNC_LOCK.lock() else {
            return;
        };
        let Some(handle) = plugin_handle() else {
            return;
        };
        if !ensure_listener(&handle) {
            return;
        }
        if bridge()
            .lock()
            .is_ok_and(|guard| guard.last.as_ref() == Some(state))
        {
            return;
        }
        match handle.run_mobile_plugin::<Value>("updateState", state) {
            Ok(_) => {
                if let Ok(mut guard) = bridge().lock() {
                    guard.last = Some(state.clone());
                }
            }
            Err(error) => {
                eprintln!("android media state update failed: {error}");
                if let Ok(mut guard) = bridge().lock() {
                    guard.last = None;
                }
            }
        }
    }

    pub(super) fn stop() {
        let Ok(_guard) = SYNC_LOCK.lock() else {
            return;
        };
        let Some(handle) = plugin_handle() else {
            return;
        };
        let stopped = AndroidMediaState::stopped();
        match handle.run_mobile_plugin::<Value>("updateState", &stopped) {
            Ok(_) => {
                if let Ok(mut guard) = bridge().lock() {
                    guard.last = Some(stopped);
                }
            }
            Err(error) => {
                eprintln!("android media stop failed: {error}");
                if let Ok(mut guard) = bridge().lock() {
                    guard.last = None;
                }
            }
        }
    }

    fn handle_media_event_json(json: &str) {
        let Ok(payload) = serde_json::from_str::<Value>(json) else {
            return;
        };
        if payload.get("event").and_then(Value::as_str) != Some("action") {
            return;
        }
        let Some(action) = payload
            .get("action")
            .and_then(Value::as_str)
            .and_then(parse_action)
        else {
            return;
        };
        if let Some(reason) = payload.get("reason").and_then(Value::as_str) {
            eprintln!("android media action {action:?} ({reason})");
        }
        enqueue_action(action);
    }

    fn parse_action(action: &str) -> Option<MediaAction> {
        match action {
            "play" => Some(MediaAction::Play),
            "pause" => Some(MediaAction::Pause),
            "toggle" => Some(MediaAction::Toggle),
            "next" => Some(MediaAction::Next),
            "stop" => Some(MediaAction::Stop),
            _ => None,
        }
    }

    fn enqueue_action(action: MediaAction) {
        let sender = ACTION_SENDER.get_or_init(|| {
            let (sender, receiver) = mpsc::channel::<MediaAction>();
            if let Err(error) = std::thread::Builder::new()
                .name("android-media-events".to_owned())
                .spawn(move || {
                    while let Ok(action) = receiver.recv() {
                        let handler = ACTION_HANDLER
                            .get_or_init(|| Mutex::new(None))
                            .lock()
                            .ok()
                            .and_then(|guard| guard.as_ref().map(Arc::clone));
                        if let Some(handler) = handler {
                            handler(action);
                        }
                    }
                })
            {
                eprintln!("android media event worker failed to start: {error}");
            }
            sender
        });
        let _ = sender.send(action);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::AndroidMediaState;

    #[test]
    fn artwork_path_participates_in_serialization_and_equality() {
        let base = AndroidMediaState::playing("Track", Some("Artist"), true);
        assert!(base.artwork_path.is_none());

        let with_art = base.clone().with_artwork(Some(Path::new("/tmp/thumb.jpg")));
        assert_eq!(with_art.artwork_path.as_deref(), Some("/tmp/thumb.jpg"));
        assert_ne!(base, with_art);

        let json = serde_json::to_value(&with_art).expect("serialize media state");
        assert_eq!(json["artworkPath"], "/tmp/thumb.jpg");

        let cleared = with_art.clone().with_artwork(None);
        assert!(cleared.artwork_path.is_none());
        assert_ne!(with_art, cleared);
    }
}
