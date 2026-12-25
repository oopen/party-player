//! Tauri shell for the Party Player Master console (Linux arm64 first).
//!
//! Commands are thin wrappers around `party-node::PartyService` and `party-toolchain`; domain
//! rules stay in Rust crates so the future guest web server can reuse the same service.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use party_audio::{AudioPlayer, PlaybackStatus};
use party_core::{JoinPolicy, ParticipantId, SkipVoteChoice};
use party_media::{
    InnertubeProvider, MAX_AUDIO_BYTES, SearchRequest, audio_file_extension, download_to_file,
    normalize_video_id,
};
use party_node::{PartyService, PartySnapshot, ServiceError};
use party_server::{
    GuestSearchItem, GuestSearchProvider, GuestServer, GuestServerConfig, GuestServerHandle,
    GuestServerInfo,
};
use party_toolchain::{ToolchainState, current_target};
use party_tunnel::{OpenTunnelProvider, TunnelManager, TunnelStatus};
use serde::Serialize;
use tauri::{Manager, State, WebviewUrl, WebviewWindowBuilder};

struct AppState {
    party: Arc<Mutex<PartyService>>,
    innertube: Arc<Mutex<Option<InnertubeProvider>>>,
    audio: AudioPlayer,
    guest_server: Mutex<Option<GuestServerHandle>>,
    tunnel: Arc<TunnelManager>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GuestServerStatusDto {
    running: bool,
    info: Option<GuestServerInfo>,
    tunnel: TunnelStatus,
}

fn guest_server_status(state: &AppState) -> Result<GuestServerStatusDto, String> {
    let guard = state
        .guest_server
        .lock()
        .map_err(|_| "guest server lock is poisoned".to_owned())?;
    let info = guard.as_ref().map(|handle| handle.info().clone());
    Ok(GuestServerStatusDto {
        running: info.is_some(),
        info,
        tunnel: state.tunnel.status(),
    })
}

impl AppState {
    fn notify_guests(&self) {
        if let Ok(guard) = self.guest_server.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.notify_state_changed();
        }
    }
}

/// Bridges the guest server's search endpoint to the Master's lazy `innertube-rs` client.
/// The guest server already calls this from a blocking worker thread.
struct InnertubeGuestSearch {
    slot: Arc<Mutex<Option<InnertubeProvider>>>,
}

impl GuestSearchProvider for InnertubeGuestSearch {
    fn search(&self, query: &str, limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        let mut guard = self
            .slot
            .lock()
            .map_err(|_| "innertube provider lock is poisoned".to_owned())?;
        if guard.is_none() {
            *guard = Some(InnertubeProvider::new().map_err(|error| error.to_string())?);
        }
        let provider = guard
            .as_ref()
            .ok_or_else(|| "innertube provider is unavailable".to_owned())?;
        let results = provider
            .search_videos(SearchRequest::new(query, limit))
            .map_err(|error| error.to_string())?;
        Ok(results
            .into_iter()
            .map(|result| GuestSearchItem {
                source_id: result.source_id,
                title: result.title,
                author: result.author,
                duration_secs: result.duration_secs,
            })
            .collect())
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaybackStatusDto {
    playing: bool,
    paused: bool,
    path: Option<String>,
    position_secs: Option<f64>,
    volume: f32,
}

fn playback_status_dto(status: PlaybackStatus) -> PlaybackStatusDto {
    PlaybackStatusDto {
        playing: status.playing,
        paused: status.paused,
        path: status.path,
        position_secs: status.position_secs,
        volume: status.volume,
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchResultDto {
    provider: String,
    source_id: String,
    title: String,
    author: Option<String>,
    duration_secs: Option<u64>,
    url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfoDto {
    name: String,
    version: String,
    target: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolchainStatusDto {
    root: String,
    updates_frozen: bool,
    components: Vec<ToolchainComponentDto>,
    error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolchainComponentDto {
    id: String,
    active_version: String,
    target: String,
    dir: String,
    previous_version: Option<String>,
    binaries: Vec<String>,
}

fn with_party(
    state: &State<'_, AppState>,
    action: impl FnOnce(&mut PartyService) -> Result<(), ServiceError>,
) -> Result<PartySnapshot, String> {
    let snapshot = {
        let mut party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned".to_owned())?;
        action(&mut party).map_err(|error| error.to_string())?;
        party.snapshot()
    };
    state.notify_guests();
    Ok(snapshot)
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    let party = state
        .party
        .lock()
        .map_err(|_| "party state lock is poisoned".to_owned())?;
    Ok(party.snapshot())
}

#[tauri::command]
fn request_join(state: State<'_, AppState>, display_name: String) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.request_join(display_name)?;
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
fn set_join_policy(state: State<'_, AppState>, policy: JoinPolicy) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.set_join_policy(policy);
        Ok(())
    })
}

#[tauri::command]
fn submit_proposal(
    state: State<'_, AppState>,
    participant: String,
    title: String,
) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.submit_proposal(&ParticipantId::new(participant), title)?;
        Ok(())
    })
}

#[tauri::command]
fn queue_youtube_result(
    state: State<'_, AppState>,
    participant: String,
    source_id: String,
    title: String,
) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.submit_external_proposal(
            &ParticipantId::new(participant),
            title,
            "youtube",
            source_id,
        )?;
        Ok(())
    })
}

#[tauri::command]
fn start_next_round(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.start_next_round()?;
        Ok(())
    })
}

#[tauri::command]
fn next_turn(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    let snapshot = with_party(&state, |party| {
        party.next_turn()?;
        Ok(())
    })?;
    state.audio.stop_with_fade(0.6);
    Ok(snapshot)
}

#[tauri::command]
fn open_skip_motion(state: State<'_, AppState>, elapsed_secs: f64) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.open_skip_motion(elapsed_secs)?;
        Ok(())
    })
}

#[tauri::command]
fn cast_vote(
    state: State<'_, AppState>,
    voter: String,
    choice: SkipVoteChoice,
) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.cast_vote(&ParticipantId::new(voter), choice)?;
        Ok(())
    })
}

#[tauri::command]
fn host_skip_current(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    state.audio.stop_with_fade(0.6);
    with_party(&state, |party| {
        party.host_skip_current()?;
        Ok(())
    })
}

/// Resolves and downloads the current YouTube proposal (AAC/M4A when available) into the app
/// cache, then plays it with a 1.5 s fade-in through `party-audio` (rodio/cpal).
#[tauri::command]
async fn play_current(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<PlaybackStatusDto, String> {
    let playback = {
        let party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned".to_owned())?;
        party.snapshot().current_playback
    };
    let playback = playback.ok_or_else(|| "no track is currently playing".to_owned())?;
    if playback.provider != "youtube" {
        return Err(format!(
            "provider '{}' has no resolvable audio source yet; queue a YouTube result",
            playback.provider
        ));
    }
    let source_id = normalize_video_id(&playback.source_id).map_err(|error| error.to_string())?;
    let cache_dir = app
        .path()
        .app_cache_dir()
        .map_err(|error| format!("cannot resolve app cache dir: {error}"))?
        .join("audio");
    let innertube = Arc::clone(&state.innertube);
    let audio = state.audio.clone();

    tauri::async_runtime::spawn_blocking(move || -> Result<PlaybackStatusDto, String> {
        let mut guard = innertube
            .lock()
            .map_err(|_| "innertube provider lock is poisoned".to_owned())?;
        if guard.is_none() {
            *guard = Some(InnertubeProvider::new().map_err(|error| error.to_string())?);
        }
        let provider = guard
            .as_ref()
            .ok_or_else(|| "innertube provider is unavailable".to_owned())?;
        // Prefer the best audio stream (Opus/WebM, itag 251); fall back to AAC/M4A only if
        // Opus resolution fails.
        let stream = match provider.resolve_audio_stream(&source_id) {
            Ok(stream) => stream,
            Err(opus_error) => provider
                .resolve_audio_stream_in_container(&source_id, Some("mp4"))
                .map_err(|aac_error| {
                    format!(
                        "audio stream resolution failed (opus: {opus_error}; aac fallback: {aac_error})"
                    )
                })?,
        };
        let extension = audio_file_extension(&stream.mime_type, None);
        let path = cache_dir.join(format!("{source_id}.{extension}"));
        let needs_download = match std::fs::metadata(&path) {
            Ok(metadata) => metadata.len() == 0,
            Err(_) => true,
        };
        if needs_download {
            download_to_file(&stream.url, &path, MAX_AUDIO_BYTES)
                .map_err(|error| format!("audio download failed: {error}"))?;
        }
        audio
            .play_file(&path, 1.5)
            .map_err(|error| format!("playback failed: {error}"))?;
        Ok(playback_status_dto(audio.status()))
    })
    .await
    .map_err(|error| format!("playback task failed: {error}"))?
}

#[tauri::command]
fn stop_playback(
    state: State<'_, AppState>,
    fade_out_secs: Option<f64>,
) -> Result<PlaybackStatusDto, String> {
    state
        .audio
        .stop_with_fade(fade_out_secs.unwrap_or(2.0));
    Ok(playback_status_dto(state.audio.status()))
}

#[tauri::command]
fn get_playback_status(state: State<'_, AppState>) -> Result<PlaybackStatusDto, String> {
    Ok(playback_status_dto(state.audio.status()))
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

fn toolchain_root(app: &tauri::AppHandle) -> PathBuf {
    if let Some(dir) = std::env::var_os("PARTY_PLAYER_TOOLCHAIN_DIR") {
        return PathBuf::from(dir);
    }
    app.path()
        .app_data_dir()
        .map(|dir| dir.join("toolchain"))
        .unwrap_or_else(|_| PathBuf::from(".party-player/toolchain"))
}

#[tauri::command]
fn get_toolchain_status(app: tauri::AppHandle) -> ToolchainStatusDto {
    let root = toolchain_root(&app);
    match ToolchainState::load(&root) {
        Ok(state) => {
            let components = state
                .components
                .iter()
                .map(|(id, component)| ToolchainComponentDto {
                    id: id.clone(),
                    active_version: component.active.version.clone(),
                    target: component.active.target.clone(),
                    dir: component.active.dir.clone(),
                    previous_version: component
                        .previous
                        .as_ref()
                        .map(|previous| previous.version.clone()),
                    binaries: component.active.binaries.keys().cloned().collect(),
                })
                .collect();
            ToolchainStatusDto {
                root: root.display().to_string(),
                updates_frozen: state.updates_frozen,
                components,
                error: None,
            }
        }
        Err(error) => ToolchainStatusDto {
            root: root.display().to_string(),
            updates_frozen: false,
            components: Vec::new(),
            error: Some(error.to_string()),
        },
    }
}

#[tauri::command]
fn get_app_info() -> AppInfoDto {
    AppInfoDto {
        name: "Party Player".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        target: current_target().to_owned(),
    }
}

/// Searches YouTube through the in-process `innertube-rs` client (no external binary).
///
/// The provider is initialized lazily on first use; initialization and the search run on a
/// blocking worker thread so the UI and Tauri runtime stay responsive.
#[tauri::command]
async fn search_youtube(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SearchResultDto>, String> {
    let slot = Arc::clone(&state.innertube);
    let limit = limit.unwrap_or(8).clamp(1, 20);
    tauri::async_runtime::spawn_blocking(move || {
        let mut guard = slot
            .lock()
            .map_err(|_| "innertube provider lock is poisoned".to_owned())?;
        if guard.is_none() {
            *guard = Some(InnertubeProvider::new().map_err(|error| error.to_string())?);
        }
        let provider = guard
            .as_ref()
            .ok_or_else(|| "innertube provider is unavailable".to_owned())?;
        let results = provider
            .search_videos(SearchRequest::new(query, limit))
            .map_err(|error| error.to_string())?;
        Ok(results
            .into_iter()
            .map(|result| SearchResultDto {
                provider: result.provider,
                source_id: result.source_id,
                title: result.title,
                author: result.author,
                duration_secs: result.duration_secs,
                url: result.url,
            })
            .collect())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Starts the embedded guest web server (LAN HTTP + WebSocket + QR invite + mDNS).
#[tauri::command]
fn start_guest_server(state: State<'_, AppState>) -> Result<GuestServerStatusDto, String> {
    {
        let guard = state
            .guest_server
            .lock()
            .map_err(|_| "guest server lock is poisoned".to_owned())?;
        if guard.is_some() {
            drop(guard);
            return guest_server_status(&state);
        }
    }
    // Remote exposure from a previous server run must not survive a restart.
    let _ = state.tunnel.stop();
    let search: Arc<dyn GuestSearchProvider> = Arc::new(InnertubeGuestSearch {
        slot: Arc::clone(&state.innertube),
    });
    let handle = GuestServer::start_with_search(
        Arc::clone(&state.party),
        GuestServerConfig::default(),
        Some(search),
    )
    .map_err(|error| format!("failed to start guest server: {error}"))?;
    let mut guard = state
        .guest_server
        .lock()
        .map_err(|_| "guest server lock is poisoned".to_owned())?;
    *guard = Some(handle);
    drop(guard);
    guest_server_status(&state)
}

/// Stops the guest web server and any active OpenTunnel lease.
#[tauri::command]
fn stop_guest_server(state: State<'_, AppState>) -> Result<GuestServerStatusDto, String> {
    let _ = state.tunnel.stop();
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
    guest_server_status(&state)
}

#[tauri::command]
fn get_guest_server_status(state: State<'_, AppState>) -> Result<GuestServerStatusDto, String> {
    guest_server_status(&state)
}

/// Starts an OpenTunnel route to the local guest server port (requires host consent in the UI).
#[tauri::command]
async fn start_tunnel(state: State<'_, AppState>) -> Result<GuestServerStatusDto, String> {
    let port = {
        let guard = state
            .guest_server
            .lock()
            .map_err(|_| "guest server lock is poisoned".to_owned())?;
        guard
            .as_ref()
            .map(|handle| handle.info().port)
            .ok_or_else(|| "start the guest server before exposing it remotely".to_owned())?
    };
    let tunnel = Arc::clone(&state.tunnel);
    tauri::async_runtime::spawn_blocking(move || tunnel.start(port, None))
        .await
        .map_err(|error| format!("tunnel task failed: {error}"))?
        .map_err(|error| format!("OpenTunnel failed: {error}"))?;
    guest_server_status(&state)
}

#[tauri::command]
fn stop_tunnel(state: State<'_, AppState>) -> Result<GuestServerStatusDto, String> {
    state
        .tunnel
        .stop()
        .map_err(|error| format!("OpenTunnel stop failed: {error}"))?;
    guest_server_status(&state)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .manage(AppState {
            party: Arc::new(Mutex::new(PartyService::new("Friday Night Party"))),
            innertube: Arc::new(Mutex::new(None)),
            audio: AudioPlayer::new(),
            guest_server: Mutex::new(None),
            tunnel: Arc::new(TunnelManager::new(OpenTunnelProvider::new())),
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            request_join,
            approve_join,
            reject_join,
            set_join_policy,
            submit_proposal,
            queue_youtube_result,
            start_next_round,
            next_turn,
            open_skip_motion,
            cast_vote,
            host_skip_current,
            play_current,
            stop_playback,
            get_playback_status,
            open_kiosk_window,
            start_guest_server,
            stop_guest_server,
            get_guest_server_status,
            start_tunnel,
            stop_tunnel,
            get_toolchain_status,
            get_app_info,
            search_youtube,
        ]);

    if let Err(error) = builder.run(tauri::generate_context!()) {
        eprintln!("party-player-master failed to start: {error}");
    }
}
