//! Android background media playback integration.
//!
//! On Android this module registers the `MediaPlugin` Tauri mobile plugin, drives the
//! foreground `MediaPlaybackService` (Media3 notification/session, audio focus, wake lock)
//! from the monitor loop, and forwards media-button/notification/audio-focus events back
//! to Rust through a callback. On every other target the API is a no-op so desktop builds
//! compile unchanged.

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use serde::Serialize;

/// Action requested from Android (notification button, MediaSession/headset button,
/// audio-focus loss, or focus ducking).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaAction {
    Play,
    Pause,
    Toggle,
    Next,
    SkipVote,
    SkipVoteKeep,
    Stop,
    Duck,
    Unduck,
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
    /// Legacy alias for `can_next`, preserved for bridge compatibility.
    pub(crate) has_next: bool,
    /// Whether the Next/vote-skip action is applicable for the current track.
    pub(crate) can_next: bool,
    pub(crate) position_ms: u64,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) skip_vote_open: bool,
    pub(crate) host_voted: bool,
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
            can_next: has_next,
            position_ms: 0,
            duration_ms: None,
            skip_vote_open: false,
            host_voted: false,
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
            can_next: has_next,
            position_ms: 0,
            duration_ms: None,
            skip_vote_open: false,
            host_voted: false,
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

    /// Sets elapsed/duration progress in milliseconds.
    pub(crate) fn with_progress(mut self, position_ms: u64, duration_ms: Option<u64>) -> Self {
        self.position_ms = position_ms;
        self.duration_ms = duration_ms.filter(|duration| *duration > 0);
        self
    }

    /// Sets Next availability and contextual skip-vote action state.
    pub(crate) fn with_skip_vote(
        mut self,
        can_next: bool,
        skip_vote_open: bool,
        host_voted: bool,
    ) -> Self {
        self.can_next = can_next;
        self.has_next = can_next;
        self.skip_vote_open = skip_vote_open;
        self.host_voted = host_voted;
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

/// Queues the current playback state for the Android service/notification. This call is cheap
/// and never blocks the caller on JNI/notification work: a dedicated worker coalesces updates,
/// deduplicates unchanged states and throttles progress-only updates to at most ~1 Hz.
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

/// Parses an action string emitted by the Android media bridge.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn parse_action(action: &str) -> Option<MediaAction> {
    match action {
        "play" => Some(MediaAction::Play),
        "pause" => Some(MediaAction::Pause),
        "toggle" => Some(MediaAction::Toggle),
        "next" => Some(MediaAction::Next),
        "skipVote" => Some(MediaAction::SkipVote),
        "skipVoteKeep" => Some(MediaAction::SkipVoteKeep),
        "stop" => Some(MediaAction::Stop),
        "duck" => Some(MediaAction::Duck),
        "unduck" => Some(MediaAction::Unduck),
        _ => None,
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::sync::{Arc, Mutex, OnceLock, mpsc};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};
    use tauri::Wry;
    use tauri::ipc::{Channel, InvokeResponseBody};
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};

    use super::{AndroidMediaState, MediaAction, parse_action};

    type ActionHandler = Arc<dyn Fn(MediaAction) + Send + Sync>;

    static ACTION_HANDLER: OnceLock<Mutex<Option<ActionHandler>>> = OnceLock::new();
    static ACTION_SENDER: OnceLock<mpsc::Sender<MediaAction>> = OnceLock::new();
    static SYNC_SENDER: OnceLock<mpsc::Sender<AndroidMediaState>> = OnceLock::new();

    struct BridgeState {
        handle: Option<PluginHandle<Wry>>,
        listener_ready: bool,
    }

    static BRIDGE: OnceLock<Mutex<BridgeState>> = OnceLock::new();

    fn bridge() -> &'static Mutex<BridgeState> {
        BRIDGE.get_or_init(|| {
            Mutex::new(BridgeState {
                handle: None,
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

    fn material_change(previous: &AndroidMediaState, next: &AndroidMediaState) -> bool {
        previous.playing != next.playing
            || previous.paused != next.paused
            || previous.title != next.title
            || previous.artist != next.artist
            || previous.artwork_path != next.artwork_path
            || previous.has_next != next.has_next
            || previous.can_next != next.can_next
            || previous.duration_ms != next.duration_ms
            || previous.skip_vote_open != next.skip_vote_open
            || previous.host_voted != next.host_voted
    }

    fn send_state(handle: &PluginHandle<Wry>, state: &AndroidMediaState) -> bool {
        if !ensure_listener(handle) {
            return false;
        }
        match handle.run_mobile_plugin::<Value>("updateState", state) {
            Ok(_) => true,
            Err(error) => {
                eprintln!("android media state update failed: {error}");
                false
            }
        }
    }

    fn start_sync_worker() -> &'static mpsc::Sender<AndroidMediaState> {
        SYNC_SENDER.get_or_init(|| {
            let (sender, receiver) = mpsc::channel::<AndroidMediaState>();
            if let Err(error) = std::thread::Builder::new()
                .name("android-media-sync".to_owned())
                .spawn(move || {
                    let mut pending: Option<AndroidMediaState> = None;
                    let mut last_sent: Option<AndroidMediaState> = None;
                    let mut last_sent_at: Option<Instant> = None;
                    loop {
                        match receiver.recv_timeout(Duration::from_millis(100)) {
                            Ok(state) => pending = Some(state),
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                        while let Ok(state) = receiver.try_recv() {
                            pending = Some(state);
                        }
                        let Some(next) = pending.clone() else {
                            continue;
                        };
                        if last_sent.as_ref() == Some(&next) {
                            pending = None;
                            continue;
                        }
                        let material = last_sent
                            .as_ref()
                            .is_none_or(|last| material_change(last, &next));
                        let due = material
                            || last_sent_at
                                .is_none_or(|at| at.elapsed() >= Duration::from_millis(900));
                        if !due {
                            // Keep the latest position pending; retry on the next tick.
                            continue;
                        }
                        pending = None;
                        let Some(handle) = plugin_handle() else {
                            continue;
                        };
                        if send_state(&handle, &next) {
                            last_sent = Some(next);
                            last_sent_at = Some(Instant::now());
                        }
                    }
                })
            {
                eprintln!("android media sync worker failed to start: {error}");
            }
            sender
        })
    }

    pub(super) fn sync_playback(state: &AndroidMediaState) {
        let _ = start_sync_worker().send(state.clone());
    }

    pub(super) fn stop() {
        let _ = start_sync_worker().send(AndroidMediaState::stopped());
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

    use super::{AndroidMediaState, MediaAction, parse_action};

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

    #[test]
    fn media_state_serializes_additive_fields_and_actions() {
        let state = AndroidMediaState::playing("Track", Some("Artist"), true)
            .with_progress(12_345, Some(180_000))
            .with_skip_vote(true, true, false);
        let json = serde_json::to_value(&state).expect("serialize media state");
        assert_eq!(json["positionMs"], 12_345);
        assert_eq!(json["durationMs"], 180_000);
        assert_eq!(json["canNext"], true);
        assert_eq!(json["skipVoteOpen"], true);
        assert_eq!(json["hostVoted"], false);

        assert_eq!(parse_action("next"), Some(MediaAction::Next));
        assert_eq!(parse_action("skipVote"), Some(MediaAction::SkipVote));
        assert_eq!(
            parse_action("skipVoteKeep"),
            Some(MediaAction::SkipVoteKeep)
        );
        assert_eq!(parse_action("duck"), Some(MediaAction::Duck));
        assert_eq!(parse_action("unduck"), Some(MediaAction::Unduck));
        assert_eq!(parse_action("unknown"), None);
    }
}
