//! Tauri shell for the Party Player Master app (Linux arm64 first).
//!
//! The app auto-starts the party runtime (embedded guest web server, mDNS, OpenTunnel, QR code)
//! and an automatic playback controller: when the queue is non-empty the next turn is resolved,
//! downloaded through the in-process `innertube-rs` session and played with fades; when a track
//! ends or is skipped the next turn starts automatically without blocking on a failed track.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use party_audio::{AudioPlayer, PlaybackStatus};
use party_core::{JoinPolicy, ParticipantId, VoteOutcome};
use party_media::{
    DownloadProgress, InnertubeProvider, MAX_AUDIO_BYTES, MediaError, SearchRequest,
    SoundCloudAnonDownload, SoundCloudAnonProvider, cleanup_partial_downloads, normalize_video_id,
};
use party_node::{PartyService, PartySnapshot, PlaybackView};
use party_server::{
    GuestSearchItem, GuestSearchProvider, GuestServer, GuestServerConfig, GuestServerHandle,
    GuestServerInfo,
};
use party_tunnel::{OpenTunnelProvider, TunnelError, TunnelManager, TunnelStatus};
use serde::Serialize;
use tauri::{Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};

type InnertubeSlot = Arc<Mutex<Option<Arc<InnertubeProvider>>>>;
type SoundCloudSlot = Arc<Mutex<Option<Arc<SoundCloudAnonProvider>>>>;

#[derive(Clone)]
struct AppState {
    party: Arc<Mutex<PartyService>>,
    innertube: InnertubeSlot,
    soundcloud: SoundCloudSlot,
    audio: AudioPlayer,
    guest_server: Arc<Mutex<Option<GuestServerHandle>>>,
    tunnel: Arc<TunnelManager>,
    runtime: Arc<Mutex<RuntimeState>>,
    controller: Arc<tokio::sync::Mutex<ControllerState>>,
    monitor: Arc<Mutex<MonitorState>>,
    loading: Arc<Mutex<LoadingState>>,
    download_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    prefetch_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    prefetch: Arc<Mutex<PrefetchState>>,
    prefetch_notify: Arc<tokio::sync::Notify>,
    cache_dir: Arc<OnceLock<PathBuf>>,
    app: Arc<OnceLock<tauri::AppHandle>>,
}

#[derive(Debug, Default)]
struct RuntimeState {
    active: bool,
    error: Option<String>,
    generation: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct LoadingState {
    playback_id: Option<String>,
    progress: Option<f64>,
    bytes: u64,
}

#[derive(Debug, Default)]
struct PrefetchState {
    in_flight: Option<(String, String)>,
    failed: Vec<(String, String)>,
    bytes: u64,
    progress: Option<f64>,
}

#[derive(Debug, Default)]
struct ControllerState {
    busy: bool,
    handled_playback_id: Option<String>,
    active_playback_id: Option<String>,
}

#[derive(Debug, Default)]
struct MonitorState {
    last_snapshot: Option<PartySnapshot>,
    last_playback: Option<PlaybackStatusDto>,
    last_runtime: Option<RuntimeStatusDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct PlaybackStatusDto {
    playing: bool,
    paused: bool,
    path: Option<String>,
    position_secs: Option<f64>,
    volume: f32,
    preparing: bool,
    prepare_progress: Option<f64>,
    prepare_bytes: u64,
}

fn playback_status(state: &AppState) -> PlaybackStatusDto {
    let status: PlaybackStatus = state.audio.status();
    let loading = state
        .loading
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();
    PlaybackStatusDto {
        playing: status.playing,
        paused: status.paused,
        path: status.path,
        position_secs: status.position_secs,
        volume: status.volume,
        preparing: loading.playback_id.is_some(),
        prepare_progress: loading.progress,
        prepare_bytes: loading.bytes,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct RuntimeStatusDto {
    active: bool,
    guest_running: bool,
    info: Option<GuestServerInfo>,
    tunnel: TunnelStatus,
    error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct AppInfoDto {
    name: String,
    version: String,
    target: String,
}

#[derive(Clone, Debug, Serialize)]
struct NoticeDto {
    level: &'static str,
    message: String,
}

enum PlayOutcome {
    Started,
    Aborted,
}

impl AppState {
    fn new() -> Self {
        Self {
            party: Arc::new(Mutex::new(PartyService::new("Friday Night Party"))),
            innertube: Arc::new(Mutex::new(None)),
            soundcloud: Arc::new(Mutex::new(None)),
            audio: AudioPlayer::new(),
            guest_server: Arc::new(Mutex::new(None)),
            tunnel: Arc::new(TunnelManager::new(OpenTunnelProvider::new())),
            runtime: Arc::new(Mutex::new(RuntimeState::default())),
            controller: Arc::new(tokio::sync::Mutex::new(ControllerState::default())),
            monitor: Arc::new(Mutex::new(MonitorState::default())),
            loading: Arc::new(Mutex::new(LoadingState::default())),
            download_cancel: Arc::new(Mutex::new(None)),
            prefetch_cancel: Arc::new(Mutex::new(None)),
            prefetch: Arc::new(Mutex::new(PrefetchState::default())),
            prefetch_notify: Arc::new(tokio::sync::Notify::new()),
            cache_dir: Arc::new(OnceLock::new()),
            app: Arc::new(OnceLock::new()),
        }
    }

    fn emit_event<T: Serialize + Clone>(&self, event: &str, payload: &T) {
        if let Some(app) = self.app.get() {
            let _ = app.emit(event, payload.clone());
        }
    }

    fn emit_notice(&self, level: &'static str, message: impl Into<String>) {
        self.emit_event(
            "party://notice",
            &NoticeDto {
                level,
                message: message.into(),
            },
        );
    }

    fn notify_guests(&self) {
        if let Ok(guard) = self.guest_server.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.notify_state_changed();
        }
    }

    fn publish_snapshot(&self, snapshot: &PartySnapshot) {
        self.notify_guests();
        self.emit_event("party://state", snapshot);
    }

    fn publish_runtime(&self) {
        if let Ok(status) = runtime_status(self) {
            self.emit_event("party://runtime", &status);
        }
    }
}

fn runtime_status(state: &AppState) -> Result<RuntimeStatusDto, String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "runtime state lock is poisoned".to_owned())?;
    let guard = state
        .guest_server
        .lock()
        .map_err(|_| "guest server lock is poisoned".to_owned())?;
    let info = guard.as_ref().map(|handle| handle.info().clone());
    let guest_running = info.is_some();
    Ok(RuntimeStatusDto {
        active: runtime.active && guest_running,
        guest_running,
        info,
        tunnel: state.tunnel.status(),
        error: runtime.error.clone(),
    })
}

fn runtime_active(state: &AppState) -> bool {
    state
        .runtime
        .lock()
        .map(|runtime| runtime.active)
        .unwrap_or(false)
}

/// Bridges the guest server's search endpoint to the shared lazy `innertube-rs` and
/// `rsoundcloud` clients, interleaving results from both providers. The guest server calls this
/// from a blocking worker thread.
struct CompositeGuestSearch {
    innertube: InnertubeSlot,
    soundcloud: SoundCloudSlot,
}

impl GuestSearchProvider for CompositeGuestSearch {
    fn search(&self, query: &str, limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let (youtube, soundcloud) = std::thread::scope(|scope| {
            let youtube = scope.spawn(|| {
                let provider = innertube_from_slot(&self.innertube)?;
                let results = provider
                    .search_videos(SearchRequest::new(query, limit))
                    .map_err(|error| error.to_string())?;
                Ok::<Vec<GuestSearchItem>, String>(
                    results
                        .into_iter()
                        .map(|result| GuestSearchItem {
                            provider: "youtube".to_owned(),
                            source_id: result.source_id,
                            title: result.title,
                            author: result.author,
                            duration_secs: result.duration_secs,
                        })
                        .collect(),
                )
            });
            let soundcloud = scope.spawn(|| {
                let provider = soundcloud_from_slot(&self.soundcloud)?;
                let results = provider
                    .search(SearchRequest::new(query, limit))
                    .map_err(|error| error.to_string())?;
                Ok::<Vec<GuestSearchItem>, String>(
                    results
                        .into_iter()
                        .map(|result| GuestSearchItem {
                            provider: "soundcloud".to_owned(),
                            source_id: result.source_id,
                            title: result.title,
                            author: result.author,
                            duration_secs: result.duration_secs,
                        })
                        .collect(),
                )
            });
            (
                youtube
                    .join()
                    .unwrap_or_else(|_| Err("YouTube search task failed".to_owned())),
                soundcloud
                    .join()
                    .unwrap_or_else(|_| Err("SoundCloud search task failed".to_owned())),
            )
        });
        let mut errors = Vec::new();
        let youtube = match youtube {
            Ok(results) => results,
            Err(error) => {
                errors.push(format!("youtube: {error}"));
                Vec::new()
            }
        };
        let soundcloud = match soundcloud {
            Ok(results) => results,
            Err(error) => {
                errors.push(format!("soundcloud: {error}"));
                Vec::new()
            }
        };
        if youtube.is_empty() && soundcloud.is_empty() && !errors.is_empty() {
            return Err(errors.join("; "));
        }
        let mut youtube = youtube.into_iter();
        let mut soundcloud = soundcloud.into_iter();
        let mut combined = Vec::with_capacity(limit);
        while combined.len() < limit {
            let mut added = false;
            if let Some(item) = youtube.next() {
                combined.push(item);
                added = true;
                if combined.len() >= limit {
                    break;
                }
            }
            if let Some(item) = soundcloud.next() {
                combined.push(item);
                added = true;
            }
            if !added {
                break;
            }
        }
        Ok(combined)
    }
}

fn innertube_from_slot(slot: &InnertubeSlot) -> Result<Arc<InnertubeProvider>, String> {
    let mut guard = slot
        .lock()
        .map_err(|_| "innertube provider lock is poisoned".to_owned())?;
    if let Some(provider) = guard.as_ref() {
        return Ok(Arc::clone(provider));
    }
    let provider = Arc::new(InnertubeProvider::new().map_err(|error| error.to_string())?);
    *guard = Some(Arc::clone(&provider));
    Ok(provider)
}

fn soundcloud_from_slot(slot: &SoundCloudSlot) -> Result<Arc<SoundCloudAnonProvider>, String> {
    let mut guard = slot
        .lock()
        .map_err(|_| "soundcloud provider lock is poisoned".to_owned())?;
    if let Some(provider) = guard.as_ref() {
        return Ok(Arc::clone(provider));
    }
    let provider = Arc::new(SoundCloudAnonProvider::new().map_err(|error| error.to_string())?);
    *guard = Some(Arc::clone(&provider));
    Ok(provider)
}

fn with_party(
    state: &AppState,
    action: impl FnOnce(&mut PartyService) -> Result<(), party_node::ServiceError>,
) -> Result<PartySnapshot, String> {
    let snapshot = {
        let mut party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned".to_owned())?;
        action(&mut party).map_err(|error| error.to_string())?;
        party.snapshot()
    };
    state.publish_snapshot(&snapshot);
    Ok(snapshot)
}

fn current_party_snapshot(state: &AppState) -> Result<PartySnapshot, String> {
    let party = state
        .party
        .lock()
        .map_err(|_| "party state lock is poisoned".to_owned())?;
    Ok(party.snapshot())
}

fn current_playback_id(state: &AppState) -> Option<String> {
    current_party_snapshot(state).ok().and_then(|snapshot| {
        snapshot
            .current_playback
            .map(|playback| playback.playback_id.to_string())
    })
}

fn playback_is_current(state: &AppState, playback_id: &str) -> bool {
    current_playback_id(state).as_deref() == Some(playback_id)
}

// ---------------------------------------------------------------------------------------------
// Party runtime (guest server + mDNS + QR + OpenTunnel)
// ---------------------------------------------------------------------------------------------

fn ensure_guest_server(state: &AppState) -> Result<u16, String> {
    let mut guard = state
        .guest_server
        .lock()
        .map_err(|_| "guest server lock is poisoned".to_owned())?;
    if let Some(handle) = guard.as_ref() {
        return Ok(handle.info().port);
    }
    let search: Arc<dyn GuestSearchProvider> = Arc::new(CompositeGuestSearch {
        innertube: Arc::clone(&state.innertube),
        soundcloud: Arc::clone(&state.soundcloud),
    });
    let handle = GuestServer::start_with_search(
        Arc::clone(&state.party),
        GuestServerConfig::default(),
        Some(search),
    )
    .map_err(|error| format!("failed to start guest server: {error}"))?;
    let port = handle.info().port;
    *guard = Some(handle);
    Ok(port)
}

fn spawn_tunnel_start(state: AppState, port: u16, generation: u64) {
    tauri::async_runtime::spawn(async move {
        let tunnel = Arc::clone(&state.tunnel);
        let joined = tauri::async_runtime::spawn_blocking(move || tunnel.start(port, None)).await;
        let still_current = state
            .runtime
            .lock()
            .map(|runtime| runtime.active && runtime.generation == generation)
            .unwrap_or(false);
        match joined {
            Ok(Ok(_lease)) => {
                if !still_current {
                    let _ = state.tunnel.stop();
                }
                state.publish_runtime();
            }
            Ok(Err(TunnelError::AlreadyRunning)) => {
                state.publish_runtime();
            }
            Ok(Err(error)) => {
                eprintln!("tunnel unavailable: {error}");
                state.publish_runtime();
                if still_current {
                    state.emit_notice(
                        "error",
                        "Internet access is unavailable right now — guests can still join on this Wi-Fi.",
                    );
                }
            }
            Err(error) => {
                eprintln!("tunnel task failed: {error}");
                state.publish_runtime();
                if still_current {
                    state.emit_notice(
                        "error",
                        "Internet access is unavailable right now — guests can still join on this Wi-Fi.",
                    );
                }
            }
        }
    });
}

fn start_party_sync(state: &AppState) -> Result<RuntimeStatusDto, String> {
    let generation = {
        let mut runtime = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock is poisoned".to_owned())?;
        runtime.generation = runtime.generation.wrapping_add(1);
        runtime.active = false;
        runtime.error = None;
        runtime.generation
    };
    let port = match ensure_guest_server(state) {
        Ok(port) => port,
        Err(error) => {
            if let Ok(mut runtime) = state.runtime.lock() {
                runtime.error = Some(error.clone());
            }
            state.publish_runtime();
            return Err(error);
        }
    };
    if let Ok(mut guard) = state.prefetch_cancel.lock() {
        *guard = None;
    }
    if let Ok(mut prefetch) = state.prefetch.lock() {
        prefetch.failed.clear();
    }
    {
        let mut runtime = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock is poisoned".to_owned())?;
        runtime.active = true;
        runtime.error = None;
    }
    state.publish_runtime();
    spawn_tunnel_start(state.clone(), port, generation);
    runtime_status(state)
}

async fn stop_party_inner(state: &AppState) -> Result<RuntimeStatusDto, String> {
    {
        let mut runtime = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock is poisoned".to_owned())?;
        runtime.generation = runtime.generation.wrapping_add(1);
        runtime.active = false;
        runtime.error = None;
    }
    cancel_prefetch(state);
    cancel_active_download(state);
    clear_loading(state);
    state.audio.stop_with_fade(0.5);
    {
        let mut controller = state.controller.lock().await;
        controller.active_playback_id = None;
        controller.handled_playback_id = None;
    }
    let tunnel = Arc::clone(&state.tunnel);
    let _ = tauri::async_runtime::spawn_blocking(move || tunnel.stop()).await;
    let handle = {
        let mut guard = state
            .guest_server
            .lock()
            .map_err(|_| "guest server lock is poisoned".to_owned())?;
        guard.take()
    };
    if let Some(handle) = handle {
        handle.shutdown();
    }
    state.publish_runtime();
    runtime_status(state)
}

fn cleanup_on_exit(state: &AppState) {
    if let Ok(mut runtime) = state.runtime.lock() {
        runtime.generation = runtime.generation.wrapping_add(1);
        runtime.active = false;
    }
    cancel_prefetch(state);
    cancel_active_download(state);
    state.audio.stop_immediate();
    let _ = state.tunnel.stop();
    let handle = state
        .guest_server
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    if let Some(handle) = handle {
        handle.shutdown();
    }
}

// ---------------------------------------------------------------------------------------------
// Automatic playback controller
// ---------------------------------------------------------------------------------------------

fn audio_cache_dir(state: &AppState) -> PathBuf {
    state
        .cache_dir
        .get()
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().join("party-player-audio"))
}

fn set_loading_start(state: &AppState, playback_id: &str) {
    if let Ok(mut loading) = state.loading.lock() {
        *loading = LoadingState {
            playback_id: Some(playback_id.to_owned()),
            progress: None,
            bytes: 0,
        };
    }
}

fn update_loading_progress(state: &AppState, playback_id: &str, progress: DownloadProgress) {
    if let Ok(mut loading) = state.loading.lock()
        && loading.playback_id.as_deref() == Some(playback_id)
    {
        loading.bytes = progress.bytes;
        loading.progress = if progress.segments_total > 0 {
            Some(
                (progress.segments_completed as f64 / progress.segments_total as f64)
                    .clamp(0.0, 1.0),
            )
        } else {
            None
        };
    }
}

fn clear_loading_for(state: &AppState, playback_id: &str) {
    if let Ok(mut loading) = state.loading.lock()
        && loading.playback_id.as_deref() == Some(playback_id)
    {
        *loading = LoadingState::default();
    }
}

fn clear_loading(state: &AppState) {
    if let Ok(mut loading) = state.loading.lock() {
        *loading = LoadingState::default();
    }
}

fn update_prefetch_progress(state: &AppState, progress: DownloadProgress) {
    if let Ok(mut prefetch) = state.prefetch.lock()
        && prefetch.in_flight.is_some()
    {
        prefetch.bytes = progress.bytes;
        prefetch.progress = if progress.segments_total > 0 {
            Some(
                (progress.segments_completed as f64 / progress.segments_total as f64)
                    .clamp(0.0, 1.0),
            )
        } else {
            None
        };
    }
}

fn cancel_active_download(state: &AppState) {
    if let Ok(mut guard) = state.download_cancel.lock()
        && let Some(token) = guard.take()
    {
        token.store(true, Ordering::SeqCst);
    }
}

fn begin_download_token(state: &AppState) -> Arc<AtomicBool> {
    let token = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = state.download_cancel.lock() {
        if let Some(previous) = guard.take() {
            previous.store(true, Ordering::SeqCst);
        }
        *guard = Some(Arc::clone(&token));
    }
    token
}

fn cancel_prefetch(state: &AppState) {
    if let Ok(mut guard) = state.prefetch_cancel.lock()
        && let Some(token) = guard.take()
    {
        token.store(true, Ordering::SeqCst);
    }
}

fn begin_prefetch_token(state: &AppState) -> Arc<AtomicBool> {
    let token = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = state.prefetch_cancel.lock() {
        if let Some(previous) = guard.take() {
            previous.store(true, Ordering::SeqCst);
        }
        *guard = Some(Arc::clone(&token));
    }
    token
}

fn download_youtube_audio(state: &AppState, source_id: &str) -> Result<PathBuf, String> {
    let video_id = normalize_video_id(source_id).map_err(|error| error.to_string())?;
    let cache_dir = audio_cache_dir(state);
    std::fs::create_dir_all(&cache_dir)
        .map_err(|error| format!("cannot create audio cache dir: {error}"))?;
    let provider = innertube_from_slot(&state.innertube)?;

    let webm_path = cache_dir.join(format!("{video_id}.webm"));
    if cached_file_usable(&webm_path) {
        return Ok(webm_path);
    }
    let webm_error =
        match provider.download_audio_to_file(&video_id, Some("webm"), &webm_path, MAX_AUDIO_BYTES)
        {
            Ok(_) => return Ok(webm_path),
            Err(error) => error,
        };

    let m4a_path = cache_dir.join(format!("{video_id}.m4a"));
    if cached_file_usable(&m4a_path) {
        return Ok(m4a_path);
    }
    match provider.download_audio_to_file(&video_id, Some("mp4"), &m4a_path, MAX_AUDIO_BYTES) {
        Ok(_) => Ok(m4a_path),
        Err(aac_error) => Err(format!(
            "audio download failed (opus: {webm_error}; aac fallback: {aac_error})"
        )),
    }
}

fn cached_file_usable(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.len() > 0)
}

fn cached_audio_usable(state: &AppState, provider: &str, source_id: &str) -> bool {
    let cache_dir = audio_cache_dir(state);
    match provider {
        "youtube" => normalize_video_id(source_id).is_ok_and(|video_id| {
            cached_file_usable(&cache_dir.join(format!("{video_id}.webm")))
                || cached_file_usable(&cache_dir.join(format!("{video_id}.m4a")))
        }),
        "soundcloud" => party_media::soundcloud_anon::parse_source_id(source_id).is_ok_and(|id| {
            cached_file_usable(&cache_dir.join(format!("soundcloud-{id}.m4a")))
                || cached_file_usable(&cache_dir.join(format!("soundcloud-{id}.mp3")))
        }),
        _ => false,
    }
}

enum ResolveFailure {
    Cancelled,
    Failed(String),
}

fn download_soundcloud_audio(
    state: &AppState,
    source_id: &str,
    cancel: Arc<AtomicBool>,
    loading_id: Option<&str>,
    prefetch_progress: bool,
) -> Result<SoundCloudAnonDownload, ResolveFailure> {
    if cancel.load(Ordering::SeqCst) {
        return Err(ResolveFailure::Cancelled);
    }
    let cache_dir = audio_cache_dir(state);
    let provider = soundcloud_from_slot(&state.soundcloud).map_err(ResolveFailure::Failed)?;
    let loading_state = state.clone();
    let loading_id = loading_id.map(str::to_owned);
    provider
        .download_audio_with_progress(source_id, &cache_dir, MAX_AUDIO_BYTES, move |progress| {
            if cancel.load(Ordering::SeqCst) {
                return false;
            }
            if prefetch_progress {
                update_prefetch_progress(&loading_state, progress);
            } else if let Some(target_id) = loading_id.as_deref() {
                update_loading_progress(&loading_state, target_id, progress);
            }
            true
        })
        .map_err(|error| match error {
            MediaError::Cancelled => ResolveFailure::Cancelled,
            other => ResolveFailure::Failed(format!("audio download failed: {other}")),
        })
}

fn resolve_audio_path(
    state: &AppState,
    provider: &str,
    source_id: &str,
    cancel: &Arc<AtomicBool>,
    loading_id: Option<&str>,
    prefetch_progress: bool,
) -> Result<(PathBuf, Option<f64>), ResolveFailure> {
    if cancel.load(Ordering::SeqCst) {
        return Err(ResolveFailure::Cancelled);
    }
    match provider {
        "youtube" => download_youtube_audio(state, source_id)
            .map(|path| (path, None))
            .map_err(ResolveFailure::Failed),
        "soundcloud" => {
            let download = download_soundcloud_audio(
                state,
                source_id,
                Arc::clone(cancel),
                loading_id,
                prefetch_progress,
            )?;
            Ok((download.path, download.duration_secs))
        }
        other => Err(ResolveFailure::Failed(format!(
            "provider '{other}' has no playable audio source yet"
        ))),
    }
}

async fn fetch_and_play(
    state: &AppState,
    playback: &PlaybackView,
    cancel: Arc<AtomicBool>,
) -> Result<PlayOutcome, String> {
    if playback.provider != "youtube" && playback.provider != "soundcloud" {
        return Err(format!(
            "provider '{}' has no playable audio source yet",
            playback.provider
        ));
    }
    if !runtime_active(state) || cancel.load(Ordering::SeqCst) {
        return Ok(PlayOutcome::Aborted);
    }
    let provider_name = playback.provider.clone();
    let source_id = playback.source_id.clone();
    let playback_id = playback.playback_id.as_str().to_owned();
    let prefetch_key = (provider_name.clone(), source_id.clone());
    loop {
        if cancel.load(Ordering::SeqCst)
            || !runtime_active(state)
            || !playback_is_current(state, playback.playback_id.as_str())
        {
            return Ok(PlayOutcome::Aborted);
        }
        let waiting_for_prefetch = state
            .prefetch
            .lock()
            .map(|prefetch| prefetch.in_flight.as_ref() == Some(&prefetch_key))
            .unwrap_or(false);
        if !waiting_for_prefetch {
            break;
        }
        if let Ok(prefetch) = state.prefetch.lock()
            && let Ok(mut loading) = state.loading.lock()
            && loading.playback_id.as_deref() == Some(playback.playback_id.as_str())
        {
            loading.bytes = prefetch.bytes;
            loading.progress = prefetch.progress;
        }
        let _ = tokio::time::timeout(Duration::from_millis(150), state.prefetch_notify.notified())
            .await;
    }
    let provider_name = prefetch_key.0;
    let source_id = prefetch_key.1;
    let download_state = state.clone();
    let download_cancel = Arc::clone(&cancel);
    let download_id = playback_id.clone();
    let resolved = tauri::async_runtime::spawn_blocking(move || {
        resolve_audio_path(
            &download_state,
            &provider_name,
            &source_id,
            &download_cancel,
            Some(&download_id),
            false,
        )
    })
    .await
    .map_err(|error| format!("playback task failed: {error}"))?;
    let (path, duration_hint) = match resolved {
        Ok(resolved) => resolved,
        Err(ResolveFailure::Cancelled) => return Ok(PlayOutcome::Aborted),
        Err(ResolveFailure::Failed(error)) => return Err(error),
    };

    if cancel.load(Ordering::SeqCst)
        || !runtime_active(state)
        || !playback_is_current(state, playback.playback_id.as_str())
    {
        return Ok(PlayOutcome::Aborted);
    }

    let audio = state.audio.clone();
    let play_path = path.clone();
    let play_result = tauri::async_runtime::spawn_blocking(move || {
        audio.play_file_with_fades_and_duration(&play_path, 1.5, 2.0, duration_hint)
    })
    .await
    .map_err(|error| format!("playback task failed: {error}"))?;
    play_result.map_err(|error| format!("playback failed: {error}"))?;

    if cancel.load(Ordering::SeqCst)
        || !runtime_active(state)
        || !playback_is_current(state, playback.playback_id.as_str())
    {
        state.audio.stop_with_fade(0.3);
        return Ok(PlayOutcome::Aborted);
    }
    Ok(PlayOutcome::Started)
}

fn advance_party_locked(state: &AppState) -> Result<PartySnapshot, String> {
    let snapshot = {
        let mut party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned".to_owned())?;
        party.auto_advance().map_err(|error| error.to_string())?;
        party.snapshot()
    };
    state.publish_snapshot(&snapshot);
    Ok(snapshot)
}

fn skip_and_advance(state: &AppState, from_host: bool) -> Result<PartySnapshot, String> {
    let snapshot = {
        let mut party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned".to_owned())?;
        if from_host {
            party
                .host_skip_current()
                .map_err(|error| error.to_string())?;
        } else {
            party
                .consume_passed_skip()
                .map_err(|error| error.to_string())?;
        }
        party.auto_advance().map_err(|error| error.to_string())?;
        party.snapshot()
    };
    state.audio.stop_with_fade(0.8);
    state.publish_snapshot(&snapshot);
    Ok(snapshot)
}

async fn play_and_record(state: AppState, playback: PlaybackView, cancel: Arc<AtomicBool>) {
    let id = playback.playback_id.as_str().to_owned();
    let title = playback.title.clone();
    let provider = playback.provider.clone();
    let source_id = playback.source_id.clone();
    set_loading_start(&state, &id);
    let outcome = fetch_and_play(&state, &playback, cancel).await;
    match outcome {
        Ok(PlayOutcome::Started) => {
            clear_loading_for(&state, &id);
            let mut controller = state.controller.lock().await;
            controller.busy = false;
            if controller.handled_playback_id.as_deref() == Some(id.as_str()) {
                controller.active_playback_id = Some(id);
            }
        }
        Ok(PlayOutcome::Aborted) => {
            clear_loading_for(&state, &id);
            let mut controller = state.controller.lock().await;
            controller.busy = false;
            if controller.handled_playback_id.as_deref() == Some(id.as_str()) {
                controller.handled_playback_id = None;
            }
        }
        Err(error) => {
            clear_loading_for(&state, &id);
            eprintln!(
                "auto-play failed for playback {id} (provider={provider}, source_id={source_id}, title={title:?}): {error}"
            );
            {
                let mut controller = state.controller.lock().await;
                controller.busy = false;
                if controller.handled_playback_id.as_deref() == Some(id.as_str()) {
                    controller.handled_playback_id = None;
                }
                if controller.active_playback_id.as_deref() == Some(id.as_str()) {
                    controller.active_playback_id = None;
                }
            }
            if runtime_active(&state) && playback_is_current(&state, &id) {
                state.emit_notice(
                    "error",
                    format!("Couldn't play \"{title}\" — skipped to the next track."),
                );
                if let Err(error) = advance_party_locked(&state) {
                    eprintln!("auto-advance after failure failed: {error}");
                }
            }
        }
    }
}

async fn prefetch_loop(state: AppState) {
    loop {
        tokio::time::sleep(Duration::from_millis(750)).await;
        if !runtime_active(&state) {
            continue;
        }
        let audio = state.audio.status();
        if !audio.playing || audio.paused {
            continue;
        }
        let next = state
            .party
            .lock()
            .ok()
            .and_then(|party| party.next_pending_track());
        let Some((provider, source_id)) = next else {
            continue;
        };
        if provider != "youtube" && provider != "soundcloud" {
            continue;
        }
        let current_source = current_party_snapshot(&state)
            .ok()
            .and_then(|snapshot| snapshot.current_playback)
            .map(|playback| (playback.provider, playback.source_id));
        if current_source == Some((provider.clone(), source_id.clone())) {
            continue;
        }
        if cached_audio_usable(&state, &provider, &source_id) {
            continue;
        }
        let key = (provider.clone(), source_id.clone());
        {
            let Ok(mut prefetch) = state.prefetch.lock() else {
                continue;
            };
            if prefetch.in_flight.is_some() || prefetch.failed.contains(&key) {
                continue;
            }
            prefetch.in_flight = Some(key.clone());
            prefetch.bytes = 0;
            prefetch.progress = None;
        }
        let token = begin_prefetch_token(&state);
        let task_state = state.clone();
        let task_provider = provider.clone();
        let task_source = source_id.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            resolve_audio_path(
                &task_state,
                &task_provider,
                &task_source,
                &token,
                None,
                true,
            )
        })
        .await;
        let failed = match result {
            Ok(Err(ResolveFailure::Failed(error))) => {
                eprintln!(
                    "prefetch failed (provider={}, source_id={}): {error}",
                    key.0, key.1
                );
                true
            }
            _ => false,
        };
        if let Ok(mut prefetch) = state.prefetch.lock() {
            if prefetch.in_flight.as_ref() == Some(&key) {
                prefetch.in_flight = None;
                prefetch.bytes = 0;
                prefetch.progress = None;
            }
            if failed && !prefetch.failed.contains(&key) {
                if prefetch.failed.len() >= 32 {
                    prefetch.failed.remove(0);
                }
                prefetch.failed.push(key);
            }
        }
        state.prefetch_notify.notify_waiters();
    }
}

async fn controller_tick(state: AppState) {
    if !runtime_active(&state) {
        return;
    }
    enum Step {
        Idle,
        Play(PlaybackView, Arc<AtomicBool>),
    }

    let step = {
        let mut controller = state.controller.lock().await;
        if controller.busy {
            return;
        }
        let snapshot = match current_party_snapshot(&state) {
            Ok(snapshot) => snapshot,
            Err(_) => return,
        };

        if let Some(current) = snapshot.current_playback.as_ref()
            && let Some(skip) = snapshot.skip.as_ref()
            && skip.playback_id == current.playback_id
            && skip.outcome == VoteOutcome::Passed
            && !skip.open
        {
            controller.active_playback_id = None;
            controller.handled_playback_id = None;
            drop(controller);
            if let Err(error) = skip_and_advance(&state, false) {
                eprintln!("applying passed skip vote failed: {error}");
            }
            return;
        }

        let mut snapshot = snapshot;
        if snapshot.current_playback.is_none() {
            if snapshot.pending_proposals.is_empty() {
                return;
            }
            snapshot = match advance_party_locked(&state) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    eprintln!("auto-advance failed: {error}");
                    return;
                }
            };
        }
        let Some(playback) = snapshot.current_playback.clone() else {
            return;
        };
        let audio = state.audio.status();

        if controller.active_playback_id.as_deref() == Some(playback.playback_id.as_str()) {
            if audio.playing || audio.paused {
                return;
            }
            // The active track finished on its own: advance to the next turn/round.
            controller.active_playback_id = None;
            controller.handled_playback_id = None;
            match advance_party_locked(&state) {
                Ok(next_snapshot) => match next_snapshot.current_playback {
                    Some(next) => {
                        controller.busy = true;
                        controller.handled_playback_id = Some(next.playback_id.to_string());
                        let cancel = begin_download_token(&state);
                        Step::Play(next, cancel)
                    }
                    None => Step::Idle,
                },
                Err(error) => {
                    eprintln!("auto-advance after track end failed: {error}");
                    return;
                }
            }
        } else if controller.handled_playback_id.as_deref() == Some(playback.playback_id.as_str()) {
            // A previous start was aborted without clearing its marker; allow a retry.
            controller.handled_playback_id = None;
            if audio.playing {
                return;
            }
            controller.busy = true;
            controller.handled_playback_id = Some(playback.playback_id.to_string());
            let cancel = begin_download_token(&state);
            Step::Play(playback, cancel)
        } else {
            controller.busy = true;
            controller.handled_playback_id = Some(playback.playback_id.to_string());
            let cancel = begin_download_token(&state);
            Step::Play(playback, cancel)
        }
    };

    match step {
        Step::Play(playback, cancel) => play_and_record(state, playback, cancel).await,
        Step::Idle => {}
    }
}

async fn monitor_loop(state: AppState) {
    loop {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Ok(snapshot) = current_party_snapshot(&state) {
            let should_emit = match state.monitor.lock() {
                Ok(mut monitor) => {
                    if monitor.last_snapshot.as_ref() != Some(&snapshot) {
                        monitor.last_snapshot = Some(snapshot.clone());
                        true
                    } else {
                        false
                    }
                }
                Err(_) => false,
            };
            if should_emit {
                state.emit_event("party://state", &snapshot);
            }
        }

        let playback = playback_status(&state);
        let should_emit_playback = match state.monitor.lock() {
            Ok(mut monitor) => {
                if monitor.last_playback.as_ref() != Some(&playback) {
                    monitor.last_playback = Some(playback.clone());
                    true
                } else {
                    false
                }
            }
            Err(_) => false,
        };
        if should_emit_playback {
            state.emit_event("party://playback", &playback);
        }

        if let Ok(runtime) = runtime_status(&state) {
            let should_emit_runtime = match state.monitor.lock() {
                Ok(mut monitor) => {
                    if monitor.last_runtime.as_ref() != Some(&runtime) {
                        monitor.last_runtime = Some(runtime.clone());
                        true
                    } else {
                        false
                    }
                }
                Err(_) => false,
            };
            if should_emit_runtime {
                state.emit_event("party://runtime", &runtime);
            }
        }
    }
}

async fn controller_loop(state: AppState) {
    loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        controller_tick(state.clone()).await;
    }
}

// ---------------------------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------------------------

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    current_party_snapshot(&state)
}

#[tauri::command]
fn get_playback_status(state: State<'_, AppState>) -> PlaybackStatusDto {
    playback_status(&state)
}

#[tauri::command]
fn get_runtime_status(state: State<'_, AppState>) -> Result<RuntimeStatusDto, String> {
    runtime_status(&state)
}

#[tauri::command]
fn start_party(state: State<'_, AppState>) -> Result<RuntimeStatusDto, String> {
    start_party_sync(&state)
}

#[tauri::command]
async fn stop_party(state: State<'_, AppState>) -> Result<RuntimeStatusDto, String> {
    let state = state.inner().clone();
    stop_party_inner(&state).await
}

#[tauri::command]
fn pause_playback(state: State<'_, AppState>) -> PlaybackStatusDto {
    state.audio.pause();
    playback_status(&state)
}

#[tauri::command]
fn resume_playback(state: State<'_, AppState>) -> PlaybackStatusDto {
    state.audio.resume();
    playback_status(&state)
}

#[tauri::command]
async fn skip_current(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    let state = state.inner().clone();
    cancel_active_download(&state);
    clear_loading(&state);
    {
        let mut controller = state.controller.lock().await;
        controller.active_playback_id = None;
        controller.handled_playback_id = None;
    }
    skip_and_advance(&state, true)
}

#[tauri::command]
fn set_playback_volume(
    state: State<'_, AppState>,
    volume: f32,
) -> Result<PlaybackStatusDto, String> {
    state
        .audio
        .set_volume(volume)
        .map_err(|error| error.to_string())?;
    Ok(playback_status(&state))
}

#[tauri::command]
fn set_join_policy(
    state: State<'_, AppState>,
    policy: JoinPolicy,
) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.set_join_policy(policy);
        Ok(())
    })
}

#[tauri::command]
fn approve_join(state: State<'_, AppState>, participant: String) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.approve_join(&ParticipantId::new(participant))?;
        Ok(())
    })
}

#[tauri::command]
fn reject_join(state: State<'_, AppState>, participant: String) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.reject_join(&ParticipantId::new(participant))?;
        Ok(())
    })
}

#[tauri::command]
async fn kick_participant(
    state: State<'_, AppState>,
    participant: String,
) -> Result<PartySnapshot, String> {
    let state = state.inner().clone();
    let participant = ParticipantId::new(participant);
    let previous_id = current_playback_id(&state);
    let snapshot = {
        let mut party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned".to_owned())?;
        party
            .kick_participant(&participant)
            .map_err(|error| error.to_string())?;
        let after_kick = party.snapshot();
        let cleared_current = previous_id.is_some() && after_kick.current_playback.is_none();
        if cleared_current && !after_kick.pending_proposals.is_empty() {
            party.auto_advance().map_err(|error| error.to_string())?;
        }
        party.snapshot()
    };
    let after_id = snapshot
        .current_playback
        .as_ref()
        .map(|playback| playback.playback_id.to_string());
    if previous_id != after_id || after_id.is_none() {
        cancel_active_download(&state);
        clear_loading(&state);
        state.audio.stop_with_fade(0.8);
        let mut controller = state.controller.lock().await;
        controller.active_playback_id = None;
        controller.handled_playback_id = None;
    }
    state.publish_snapshot(&snapshot);
    Ok(snapshot)
}

/// Opens (or focuses) the read-only kiosk / party screen window.
#[tauri::command]
fn open_kiosk_window(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window("kiosk") {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }
    WebviewWindowBuilder::new(&app, "kiosk", WebviewUrl::App("kiosk".into()))
        .title("Party Player — Party screen")
        .inner_size(1280.0, 800.0)
        .min_inner_size(960.0, 600.0)
        .resizable(true)
        .build()
        .map(|_| ())
        .map_err(|error| format!("failed to open kiosk window: {error}"))
}

#[tauri::command]
fn get_app_info() -> AppInfoDto {
    AppInfoDto {
        name: "Party Player".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        target: compile_target().to_owned(),
    }
}

fn compile_target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("android", "aarch64") => "aarch64-linux-android",
        ("android", "x86_64") => "x86_64-linux-android",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        _ => "unsupported",
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .manage(AppState::new())
        .setup(|app| {
            let state = app.state::<AppState>().inner().clone();
            let _ = state.app.set(app.handle().clone());
            let cache_dir = app
                .path()
                .app_cache_dir()
                .map(|dir| dir.join("audio"))
                .unwrap_or_else(|_| std::env::temp_dir().join("party-player-audio"));
            let cleaned = cleanup_partial_downloads(&cache_dir);
            if cleaned > 0 {
                eprintln!("removed {cleaned} orphaned partial download(s) from cache");
            }
            let _ = state.cache_dir.set(cache_dir);

            if let Err(error) = start_party_sync(&state) {
                eprintln!("party auto-start failed: {error}");
                state.emit_notice(
                    "error",
                    "Couldn't open the guest invite automatically. Use Start party to try again.",
                );
            }
            tauri::async_runtime::spawn(monitor_loop(state.clone()));
            tauri::async_runtime::spawn(controller_loop(state.clone()));
            tauri::async_runtime::spawn(prefetch_loop(state));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            get_playback_status,
            get_runtime_status,
            start_party,
            stop_party,
            pause_playback,
            resume_playback,
            skip_current,
            set_playback_volume,
            set_join_policy,
            kick_participant,
            approve_join,
            reject_join,
            open_kiosk_window,
            get_app_info,
        ]);

    let app = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("party-player-master failed to build: {error}");
            return;
        }
    };
    app.run(|app_handle, event| {
        if matches!(event, RunEvent::Exit)
            && let Some(state) = app_handle.try_state::<AppState>()
        {
            cleanup_on_exit(state.inner());
        }
    });
}
