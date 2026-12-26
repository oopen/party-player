//! Tauri shell for the Party Player Master app (Linux arm64 first).
//!
//! The app auto-starts the party runtime (embedded guest web server, mDNS, OpenTunnel, QR code)
//! and an automatic playback controller: when the queue is non-empty the next turn is resolved,
//! downloaded through the in-process `innertube-rs` session and played with fades; when a track
//! ends or is skipped the next turn starts automatically without blocking on a failed track.

mod media_controls;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use party_analysis::{AnalysisEngine, AnalysisOptions, TrackAnalysisData};
use party_audio::{AudioPlayer, PlaybackStatus, StreamingInput, TransitionPhase};
use party_core::{
    AutoDjDirector, AutoDjProfile, AutoDjSettings, BeatGrid, CuePoint, JoinPolicy, ParticipantId,
    PlaybackId, ProposalId, SkipVoteChoice, TrackAnalysis, TransitionDecision, VoteOutcome,
};
use party_media::{
    DownloadProgress, GrowingFile, InnertubeDownloadJob, InnertubeProvider, MAX_AUDIO_BYTES,
    MAX_THUMBNAIL_BYTES, MediaError, SearchRequest, SoundCloudAnonDownload, SoundCloudAnonProvider,
    SoundCloudDownloadJob, SoundCloudDownloadStart, WaitOutcome, cleanup_partial_downloads,
    download_thumbnail_to_file, normalize_video_id, thumbnail_content_type, youtube_thumbnail_urls,
};
use party_node::{PartyService, PartySnapshot, PlaybackView};
use party_server::{
    GuestPlaybackView, GuestPresence, GuestSearchItem, GuestSearchPage, GuestSearchProvider,
    GuestServer, GuestServerConfig, GuestServerHandle, GuestServerInfo, GuestThumbnail,
    GuestThumbnailProvider,
};
use party_tunnel::{OpenTunnelProvider, TunnelError, TunnelManager, TunnelStatus};
use serde::{Deserialize, Serialize};
use std::fs;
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
    thumbnail_dir: Arc<OnceLock<PathBuf>>,
    host_participant: ParticipantId,
    waveform: Arc<Mutex<WaveformState>>,
    media_controls: Arc<Mutex<Option<media_controls::MediaService>>>,
    analysis: Arc<Mutex<AnalysisEngine>>,
    analysis_records: Arc<Mutex<HashMap<String, TrackAnalysisData>>>,
    analysis_meta_attempted: Arc<Mutex<HashSet<String>>>,
    analysis_local_done: Arc<Mutex<HashSet<String>>>,
    analysis_inflight: Arc<Mutex<HashSet<String>>>,
    analysis_errors: Arc<Mutex<HashMap<String, String>>>,
    settings: Arc<Mutex<AppSettings>>,
    settings_path: Arc<OnceLock<PathBuf>>,
    planned_mixes: Arc<Mutex<HashMap<String, PlannedMix>>>,
    app: Arc<OnceLock<tauri::AppHandle>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct AppSettings {
    auto_dj_profile: AutoDjProfile,
    reccobeats_enabled: bool,
    allow_audio_upload: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auto_dj_profile: AutoDjProfile::Smart,
            reccobeats_enabled: true,
            allow_audio_upload: false,
        }
    }
}

#[derive(Clone, Debug)]
struct PlannedMix {
    next_key: (String, String),
    next_path: PathBuf,
    decision: TransitionDecision,
    attached: bool,
    failed: bool,
}

fn track_key(provider: &str, source_id: &str) -> String {
    format!("{provider}:{source_id}")
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct WaveformState {
    playback_id: Option<String>,
    path: Option<String>,
    peaks: Vec<f32>,
    ready: bool,
    duration_secs: Option<f64>,
    /// `loading`, `ready` or `unavailable` (empty before any track starts).
    status: String,
    error: Option<String>,
}

#[derive(Debug, Default)]
struct RuntimeState {
    active: bool,
    error: Option<String>,
    generation: u64,
    qr_url: Option<String>,
    qr_svg: Option<String>,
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
    last_presence: Option<Vec<GuestPresence>>,
    last_insights: Option<Vec<TrackInsightDto>>,
    last_playback_emit: Option<std::time::Instant>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct TransitionInsightDto {
    next_key: String,
    next_title: Option<String>,
    style: String,
    attached: bool,
    failed: bool,
    overlap_secs: f64,
    outgoing_start_secs: f64,
    outgoing_end_secs: f64,
    incoming_start_secs: f64,
    reasons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct TrackInsightDto {
    key: String,
    provider: String,
    source_id: String,
    title: String,
    cache_state: String,
    cache_bytes: Option<u64>,
    prefetch_progress: Option<f64>,
    prefetch_bytes: Option<u64>,
    analysis_state: String,
    analysis_source: String,
    bpm: Option<f64>,
    bpm_confidence: Option<f32>,
    style_tags: Vec<String>,
    confidence: f32,
    error: Option<String>,
    transition: Option<TransitionInsightDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct PlaybackStatusDto {
    playing: bool,
    paused: bool,
    path: Option<String>,
    position_secs: Option<f64>,
    duration_secs: Option<f64>,
    volume: f32,
    preparing: bool,
    prepare_progress: Option<f64>,
    prepare_bytes: u64,
    xruns: u64,
    seekable: bool,
}

fn waveform_duration_for_path(state: &AppState, path: Option<&str>) -> Option<f64> {
    let path = path?;
    let waveform = state.waveform.lock().ok()?;
    // Keep the decoded duration fallback even when peaks are unavailable (for example a silent
    // or partially undecodable stream): the measured duration is independent of peak rendering.
    if waveform.status != "loading"
        && waveform.path.as_deref() == Some(path)
        && waveform
            .duration_secs
            .is_some_and(|duration| duration.is_finite() && duration > 0.0)
    {
        waveform.duration_secs
    } else {
        None
    }
}

fn playback_status(state: &AppState) -> PlaybackStatusDto {
    let status: PlaybackStatus = state.audio.status();
    let loading = state
        .loading
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();
    let waveform_duration = waveform_duration_for_path(state, status.path.as_deref());
    PlaybackStatusDto {
        playing: status.playing,
        paused: status.paused,
        path: status.path,
        position_secs: status.position_secs,
        duration_secs: status.duration_secs.or(waveform_duration),
        volume: status.volume,
        preparing: loading.playback_id.is_some(),
        prepare_progress: loading.progress,
        prepare_bytes: loading.bytes,
        xruns: status.xruns,
        seekable: status.seekable,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct RuntimeStatusDto {
    active: bool,
    guest_running: bool,
    info: Option<GuestServerInfo>,
    tunnel: TunnelStatus,
    public_invite_url: Option<String>,
    public_qr_svg: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct AppInfoDto {
    name: String,
    version: String,
    target: String,
}

#[derive(Clone, Debug, Serialize)]
struct MusicSearchItemDto {
    provider: String,
    source_id: String,
    title: String,
    author: Option<String>,
    duration_secs: Option<u64>,
    thumbnail_url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct MusicSearchPageDto {
    results: Vec<MusicSearchItemDto>,
    next_cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct WaveformDto {
    playback_id: Option<String>,
    peaks: Vec<f32>,
    ready: bool,
    duration_secs: Option<f64>,
    status: String,
    error: Option<String>,
}

fn waveform_dto(waveform: &WaveformState) -> WaveformDto {
    WaveformDto {
        playback_id: waveform.playback_id.clone(),
        peaks: waveform.peaks.clone(),
        ready: waveform.ready,
        duration_secs: waveform.duration_secs,
        status: if waveform.status.is_empty() {
            "idle".to_owned()
        } else {
            waveform.status.clone()
        },
        error: waveform.error.clone(),
    }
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
        let mut service = PartyService::new("Party Player");
        let host_participant = service
            .ensure_host_member("Host")
            .unwrap_or_else(|_| ParticipantId::new("host"));
        Self {
            party: Arc::new(Mutex::new(service)),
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
            thumbnail_dir: Arc::new(OnceLock::new()),
            host_participant,
            waveform: Arc::new(Mutex::new(WaveformState::default())),
            media_controls: Arc::new(Mutex::new(None)),
            analysis: Arc::new(Mutex::new(AnalysisEngine::new(AnalysisOptions::new(
                std::env::temp_dir().join("party-player-models"),
            )))),
            analysis_records: Arc::new(Mutex::new(HashMap::new())),
            analysis_meta_attempted: Arc::new(Mutex::new(HashSet::new())),
            analysis_local_done: Arc::new(Mutex::new(HashSet::new())),
            analysis_inflight: Arc::new(Mutex::new(HashSet::new())),
            analysis_errors: Arc::new(Mutex::new(HashMap::new())),
            settings: Arc::new(Mutex::new(AppSettings::default())),
            settings_path: Arc::new(OnceLock::new()),
            planned_mixes: Arc::new(Mutex::new(HashMap::new())),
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
            self.sync_guest_invite(status.public_invite_url.as_deref());
            self.emit_event("party://runtime", &status);
        }
    }

    fn sync_guest_invite(&self, public_invite_url: Option<&str>) {
        if let Ok(guard) = self.guest_server.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.set_public_invite_url(public_invite_url.map(str::to_owned));
        }
    }

    fn publish_presence(&self) {
        let presence = current_presence(self);
        if let Ok(mut monitor) = self.monitor.lock() {
            if monitor.last_presence.as_ref() == Some(&presence) {
                return;
            }
            monitor.last_presence = Some(presence.clone());
        }
        self.emit_event("party://presence", &presence);
    }

    fn publish_guest_playback(&self, status: &PlaybackStatusDto) {
        let current_id = current_playback_id(self);
        let peaks = self
            .waveform
            .lock()
            .ok()
            .filter(|waveform| {
                waveform.ready
                    && waveform.playback_id.is_some()
                    && waveform.playback_id == current_id
                    && waveform
                        .peaks
                        .iter()
                        .any(|peak| peak.is_finite() && *peak > 0.0)
            })
            .map(|waveform| waveform.peaks.clone())
            .unwrap_or_default();
        if let Ok(guard) = self.guest_server.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.set_playback(GuestPlaybackView {
                playing: status.playing,
                paused: status.paused,
                preparing: status.preparing,
                position_secs: status.position_secs,
                duration_secs: status.duration_secs,
                prepare_progress: status.prepare_progress,
                peaks,
            });
        }
    }
}

fn runtime_status(state: &AppState) -> Result<RuntimeStatusDto, String> {
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "runtime state lock is poisoned".to_owned())?;
    let guard = state
        .guest_server
        .lock()
        .map_err(|_| "guest server lock is poisoned".to_owned())?;
    let info = guard.as_ref().map(|handle| handle.info().clone());
    let guest_running = info.is_some();
    let tunnel = state.tunnel.status();
    let public_invite_url = info.as_ref().and_then(|info| {
        let public_url = tunnel.public_url.as_deref()?.trim_end_matches('/');
        let fragment = info
            .invite_url
            .split_once('#')
            .map(|(_, fragment)| fragment);
        fragment.map(|fragment| format!("{public_url}/join#{fragment}"))
    });
    let public_qr_svg = match public_invite_url.as_deref() {
        Some(url) => {
            if runtime.qr_url.as_deref() != Some(url) {
                runtime.qr_svg = party_server::qr_svg(url).ok();
                runtime.qr_url = Some(url.to_owned());
            }
            runtime.qr_svg.clone()
        }
        None => {
            runtime.qr_url = None;
            runtime.qr_svg = None;
            None
        }
    };
    Ok(RuntimeStatusDto {
        active: runtime.active && guest_running,
        guest_running,
        info,
        tunnel,
        public_invite_url,
        public_qr_svg,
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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct CompositeCursor {
    #[serde(default)]
    yt: Option<String>,
    #[serde(default)]
    sc: Option<String>,
}

/// Bridges the guest server and Master search commands to the shared lazy `innertube-rs` and
/// `rsoundcloud` clients, interleaving results from both providers with pagination and
/// suggestions. Callers invoke it from blocking worker threads.
struct CompositeGuestSearch {
    innertube: InnertubeSlot,
    soundcloud: SoundCloudSlot,
}

impl CompositeGuestSearch {
    fn decode_cursor(cursor: Option<&str>) -> Result<CompositeCursor, String> {
        let Some(cursor) = cursor.map(str::trim).filter(|value| !value.is_empty()) else {
            return Ok(CompositeCursor::default());
        };
        serde_json::from_str(cursor).map_err(|_| "invalid search cursor".to_owned())
    }

    fn encode_cursor(cursor: CompositeCursor) -> Option<String> {
        if cursor.yt.is_none() && cursor.sc.is_none() {
            None
        } else {
            serde_json::to_string(&cursor).ok()
        }
    }

    fn youtube_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GuestSearchPage, String> {
        let provider = innertube_from_slot(&self.innertube)?;
        let page = provider
            .search_page(SearchRequest::new(query, limit), cursor)
            .map_err(|error| error.to_string())?;
        Ok(GuestSearchPage {
            results: page
                .results
                .into_iter()
                .map(|result| GuestSearchItem {
                    thumbnail_url: Some(format!("/api/thumbnail/youtube/{}", result.source_id)),
                    provider: "youtube".to_owned(),
                    source_id: result.source_id,
                    title: result.title,
                    author: result.author,
                    duration_secs: result.duration_secs,
                })
                .collect(),
            next_cursor: page.next_cursor,
        })
    }

    fn soundcloud_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GuestSearchPage, String> {
        let provider = soundcloud_from_slot(&self.soundcloud)?;
        let page = provider
            .search_page(SearchRequest::new(query, limit), cursor)
            .map_err(|error| error.to_string())?;
        Ok(GuestSearchPage {
            results: page
                .results
                .into_iter()
                .map(|result| GuestSearchItem {
                    thumbnail_url: Some(format!("/api/thumbnail/soundcloud/{}", result.source_id)),
                    provider: "soundcloud".to_owned(),
                    source_id: result.source_id,
                    title: result.title,
                    author: result.author,
                    duration_secs: result.duration_secs,
                })
                .collect(),
            next_cursor: page.next_cursor,
        })
    }
}

impl GuestSearchProvider for CompositeGuestSearch {
    fn search(&self, query: &str, limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        self.search_page(query, None, limit)
            .map(|page| page.results)
    }

    fn search_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GuestSearchPage, String> {
        if limit == 0 {
            return Ok(GuestSearchPage::default());
        }
        let cursor = Self::decode_cursor(cursor)?;
        let per_provider = (limit / 2).max(1);
        let (youtube, soundcloud) = std::thread::scope(|scope| {
            let youtube =
                scope.spawn(|| self.youtube_page(query, cursor.yt.as_deref(), per_provider));
            let soundcloud =
                scope.spawn(|| self.soundcloud_page(query, cursor.sc.as_deref(), per_provider));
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
        let (youtube, next_yt) = match youtube {
            Ok(page) => (page.results, page.next_cursor),
            Err(error) => {
                errors.push(format!("youtube: {error}"));
                (Vec::new(), None)
            }
        };
        let (soundcloud, next_sc) = match soundcloud {
            Ok(page) => (page.results, page.next_cursor),
            Err(error) => {
                errors.push(format!("soundcloud: {error}"));
                (Vec::new(), None)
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
        Ok(GuestSearchPage {
            results: combined,
            next_cursor: Self::encode_cursor(CompositeCursor {
                yt: next_yt,
                sc: next_sc,
            }),
        })
    }

    fn suggestions(&self, query: &str, limit: usize) -> Result<Vec<String>, String> {
        let provider = innertube_from_slot(&self.innertube)?;
        let mut suggestions = provider
            .search_suggestions(query)
            .map_err(|error| error.to_string())?;
        suggestions.truncate(limit);
        Ok(suggestions)
    }
}

/// Host-side thumbnail proxy: resolves provider artwork URLs, downloads over allowlisted hosts
/// and caches the image bytes on disk for both the guest page and Master console.
struct HostThumbnails {
    soundcloud: SoundCloudSlot,
    cache_dir: PathBuf,
}

impl GuestThumbnailProvider for HostThumbnails {
    fn thumbnail(&self, provider: &str, source_id: &str) -> Result<Option<GuestThumbnail>, String> {
        let provider = provider.trim().to_ascii_lowercase();
        let safe_id = source_id.trim().replace(':', "_");
        if safe_id.is_empty()
            || !safe_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Ok(None);
        }
        let dest = self.cache_dir.join(format!("{provider}-{safe_id}-v2.img"));
        if let Ok(bytes) = fs::read(&dest)
            && !bytes.is_empty()
        {
            if let Some(content_type) = thumbnail_content_type(&bytes) {
                return Ok(Some(GuestThumbnail {
                    content_type: content_type.to_owned(),
                    bytes,
                }));
            }
            let _ = fs::remove_file(&dest);
        }
        let upstream_urls = match provider.as_str() {
            "youtube" => match youtube_thumbnail_urls(source_id) {
                Ok(urls) => urls,
                Err(_) => return Ok(None),
            },
            "soundcloud" => {
                let provider = soundcloud_from_slot(&self.soundcloud)?;
                match provider.artwork_url(source_id) {
                    Ok(Some(url)) => vec![url],
                    Ok(None) | Err(_) => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        for upstream_url in upstream_urls {
            if download_thumbnail_to_file(&upstream_url, &dest, MAX_THUMBNAIL_BYTES).is_err() {
                let _ = fs::remove_file(&dest);
                continue;
            }
            let bytes = match fs::read(&dest) {
                Ok(bytes) => bytes,
                Err(_) => continue,
            };
            let Some(content_type) = thumbnail_content_type(&bytes) else {
                let _ = fs::remove_file(&dest);
                continue;
            };
            return Ok(Some(GuestThumbnail {
                content_type: content_type.to_owned(),
                bytes,
            }));
        }
        Ok(None)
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

fn current_presence(state: &AppState) -> Vec<GuestPresence> {
    state
        .guest_server
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(GuestServerHandle::presence))
        .unwrap_or_default()
}

fn build_track_insights(state: &AppState, snapshot: &PartySnapshot) -> Vec<TrackInsightDto> {
    let mut tracks: Vec<(String, String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    if let Some(current) = snapshot.current_playback.as_ref() {
        let key = track_key(&current.provider, &current.source_id);
        if seen.insert(key.clone()) {
            tracks.push((current.provider.clone(), current.source_id.clone(), current.title.clone()));
        }
    }
    for proposal in &snapshot.pending_proposals {
        let key = track_key(&proposal.provider, &proposal.source_id);
        if seen.insert(key) {
            tracks.push((
                proposal.provider.clone(),
                proposal.source_id.clone(),
                proposal.title.clone(),
            ));
        }
    }
    let current_playback_id = snapshot
        .current_playback
        .as_ref()
        .map(|playback| playback.playback_id.to_string());
    let next_title = snapshot
        .pending_proposals
        .first()
        .map(|proposal| proposal.title.clone());
    let current_plan = current_playback_id
        .as_deref()
        .and_then(|playback_id| current_auto_dj_plan(state, playback_id));
    let transition = current_plan.as_ref().map(|plan| TransitionInsightDto {
        next_key: track_key(&plan.next_key.0, &plan.next_key.1),
        next_title: next_title.clone(),
        style: serde_json::to_value(plan.decision.style)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| "fade_out_in".to_owned()),
        attached: plan.attached,
        failed: plan.failed,
        overlap_secs: plan.decision.overlap_secs,
        outgoing_start_secs: plan.decision.outgoing_start_secs,
        outgoing_end_secs: plan.decision.outgoing_end_secs,
        incoming_start_secs: plan.decision.incoming_start_secs,
        reasons: plan.decision.reasons.clone(),
    });

    let prefetch_snapshot = state
        .prefetch
        .lock()
        .ok()
        .map(|prefetch| {
            (
                prefetch.in_flight.clone(),
                prefetch.failed.clone(),
                prefetch.progress,
                prefetch.bytes,
            )
        })
        .unwrap_or_default();
    let records = state
        .analysis_records
        .lock()
        .ok()
        .map(|records| records.clone())
        .unwrap_or_default();
    let inflight = state
        .analysis_inflight
        .lock()
        .ok()
        .map(|inflight| inflight.clone())
        .unwrap_or_default();
    let errors = state
        .analysis_errors
        .lock()
        .ok()
        .map(|errors| errors.clone())
        .unwrap_or_default();

    tracks
        .into_iter()
        .map(|(provider, source_id, title)| {
            let key = track_key(&provider, &source_id);
            let is_current_track = snapshot.current_playback.as_ref().is_some_and(|playback| {
                playback.provider == provider && playback.source_id == source_id
            });
            let cached = cached_audio_path(state, &provider, &source_id);
            let cache_bytes = cached
                .as_ref()
                .and_then(|path| fs::metadata(path).ok())
                .map(|metadata| metadata.len());
            let prefetching = prefetch_snapshot
                .0
                .as_ref()
                .is_some_and(|active| active == &(provider.clone(), source_id.clone()));
            let prefetch_failed = prefetch_snapshot
                .1
                .iter()
                .any(|failed| failed == &(provider.clone(), source_id.clone()));
            let cache_state = if cached.is_some() {
                "cached"
            } else if prefetching {
                "prefetching"
            } else if prefetch_failed {
                "failed"
            } else {
                "missing"
            }
            .to_owned();
            let record = records.get(&key);
            let analysis_state = if record.is_some() {
                "done"
            } else if inflight.contains(&key) {
                "analyzing"
            } else if errors.contains_key(&key) {
                "failed"
            } else {
                "pending"
            }
            .to_owned();
            let error = errors.get(&key).cloned().or_else(|| {
                prefetch_failed
                    .then_some("Audio prefetch failed".to_owned())
            });
            TrackInsightDto {
                key: key.clone(),
                provider,
                source_id,
                title,
                cache_state,
                cache_bytes,
                prefetch_progress: if prefetching {
                    prefetch_snapshot.2
                } else {
                    None
                },
                prefetch_bytes: if prefetching {
                    Some(prefetch_snapshot.3)
                } else {
                    None
                },
                analysis_state,
                analysis_source: record
                    .map(|record| record.source.clone())
                    .unwrap_or_default(),
                bpm: record.and_then(|record| record.bpm),
                bpm_confidence: record
                    .filter(|record| record.bpm.is_some())
                    .map(|record| record.bpm_confidence),
                style_tags: record
                    .map(|record| record.style_tags.clone())
                    .unwrap_or_default(),
                confidence: record.map_or(0.0, |record| record.confidence),
                error,
                transition: is_current_track
                    .then(|| transition.clone())
                    .flatten(),
            }
        })
        .collect()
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
    let thumbnails: Arc<dyn GuestThumbnailProvider> = Arc::new(HostThumbnails {
        soundcloud: Arc::clone(&state.soundcloud),
        cache_dir: state
            .thumbnail_dir
            .get()
            .cloned()
            .unwrap_or_else(|| std::env::temp_dir().join("party-player-thumbnails")),
    });
    let handle = GuestServer::start_with_services(
        Arc::clone(&state.party),
        GuestServerConfig::default(),
        Some(search),
        Some(thumbnails),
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
    clear_auto_dj_plans(state);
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
    clear_auto_dj_plans(state);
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

const MAX_AUDIO_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

const WAVEFORM_SIDECAR_VERSION: u32 = 3;
const WAVEFORM_BINS: usize = 128;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct WaveformSidecar {
    version: u32,
    file_size: u64,
    duration_secs: f64,
    peaks: Vec<f32>,
}

fn waveform_sidecar_path(audio_path: &std::path::Path) -> PathBuf {
    let mut name = audio_path.as_os_str().to_os_string();
    name.push(".waveform.v3");
    PathBuf::from(name)
}

fn legacy_waveform_sidecar_paths(audio_path: &std::path::Path) -> [PathBuf; 2] {
    let mut v2 = audio_path.as_os_str().to_os_string();
    v2.push(".waveform.v2");
    let mut legacy = audio_path.as_os_str().to_os_string();
    legacy.push(".waveform");
    [PathBuf::from(v2), PathBuf::from(legacy)]
}

fn valid_waveform_peaks(peaks: &[f32]) -> bool {
    (16..=512).contains(&peaks.len())
        && peaks.iter().all(|peak| peak.is_finite())
        && peaks.iter().any(|peak| *peak > 0.0)
}

fn load_or_compute_waveform(
    audio_path: &std::path::Path,
    duration_hint_secs: Option<f64>,
) -> Result<party_audio::WaveformAnalysis, String> {
    let sidecar = waveform_sidecar_path(audio_path);
    let file_size = fs::metadata(audio_path)
        .map_err(|error| format!("waveform metadata failed: {error}"))?
        .len();
    if let Ok(text) = fs::read_to_string(&sidecar)
        && let Ok(metadata) = serde_json::from_str::<WaveformSidecar>(&text)
        && metadata.version == WAVEFORM_SIDECAR_VERSION
        && metadata.file_size == file_size
        && metadata.duration_secs.is_finite()
        && metadata.duration_secs > 0.0
        && valid_waveform_peaks(&metadata.peaks)
    {
        return Ok(party_audio::WaveformAnalysis {
            peaks: metadata.peaks,
            duration_secs: metadata.duration_secs,
        });
    }
    if sidecar.exists() {
        let _ = fs::remove_file(&sidecar);
    }
    let analysis =
        party_audio::analyze_waveform_with_duration(audio_path, WAVEFORM_BINS, duration_hint_secs)
            .map_err(|error| error.to_string())?;
    if analysis.duration_secs.is_finite()
        && analysis.duration_secs > 0.0
        && valid_waveform_peaks(&analysis.peaks)
    {
        let metadata = WaveformSidecar {
            version: WAVEFORM_SIDECAR_VERSION,
            file_size,
            duration_secs: analysis.duration_secs,
            peaks: analysis.peaks.clone(),
        };
        if let Ok(text) = serde_json::to_string(&metadata) {
            let _ = fs::write(&sidecar, text);
        }
        for legacy in legacy_waveform_sidecar_paths(audio_path) {
            if legacy.exists() {
                let _ = fs::remove_file(legacy);
            }
        }
    }
    Ok(analysis)
}

fn reset_waveform(state: &AppState, playback_id: &str) {
    if let Ok(mut waveform) = state.waveform.lock() {
        *waveform = WaveformState {
            playback_id: Some(playback_id.to_owned()),
            path: None,
            peaks: Vec::new(),
            ready: false,
            duration_secs: None,
            status: "loading".to_owned(),
            error: None,
        };
    }
}

fn prune_audio_cache(cache_dir: &std::path::Path, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter_map(|path| {
            let metadata = fs::metadata(&path).ok()?;
            let modified = metadata.modified().ok()?;
            Some((modified, metadata.len(), path))
        })
        .filter(|(_, _, path)| {
            !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".part"))
        })
        .collect();
    let total: u64 = files.iter().map(|(_, len, _)| *len).sum();
    if total <= max_bytes {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    let mut remaining = total;
    for (_, len, path) in files {
        if remaining <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            remaining = remaining.saturating_sub(len);
            if let Some(stem) = path.file_stem().and_then(|name| name.to_str()) {
                let _ = fs::remove_file(cache_dir.join(format!("{stem}.duration")));
            }
            let _ = fs::remove_file(waveform_sidecar_path(&path));
            for legacy in legacy_waveform_sidecar_paths(&path) {
                let _ = fs::remove_file(legacy);
            }
        }
    }
}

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
    cached_audio_path(state, provider, source_id).is_some()
}

fn cached_audio_path(state: &AppState, provider: &str, source_id: &str) -> Option<PathBuf> {
    let cache_dir = audio_cache_dir(state);
    match provider {
        "youtube" => normalize_video_id(source_id).ok().and_then(|video_id| {
            let webm = cache_dir.join(format!("{video_id}.webm"));
            if cached_file_usable(&webm) {
                return Some(webm);
            }
            let m4a = cache_dir.join(format!("{video_id}.m4a"));
            cached_file_usable(&m4a).then_some(m4a)
        }),
        "soundcloud" => party_media::soundcloud_anon::parse_source_id(source_id)
            .ok()
            .and_then(|id| {
                let m4a = cache_dir.join(format!("soundcloud-{id}.m4a"));
                if cached_file_usable(&m4a) {
                    return Some(m4a);
                }
                let mp3 = cache_dir.join(format!("soundcloud-{id}.mp3"));
                cached_file_usable(&mp3).then_some(mp3)
            }),
        _ => None,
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

const STREAM_PREBUFFER_BYTES: u64 = 16 * 1024;
const STREAM_PREBUFFER_TIMEOUT: Duration = Duration::from_secs(20);

enum PreparedAudio {
    Complete {
        path: PathBuf,
        duration_hint: Option<f64>,
    },
    Streaming(StreamingJob),
}

enum StreamingJob {
    SoundCloud(Box<SoundCloudDownloadJob>),
    YouTube {
        job: Box<InnertubeDownloadJob>,
        dest: PathBuf,
    },
}

impl StreamingJob {
    fn growing(&self) -> &GrowingFile {
        match self {
            Self::SoundCloud(job) => job.growing_file(),
            Self::YouTube { job, .. } => job.growing_file(),
        }
    }

    fn temp_path(&self) -> PathBuf {
        match self {
            Self::SoundCloud(job) => job.temp_path().to_path_buf(),
            Self::YouTube { job, .. } => job.temp_path().to_path_buf(),
        }
    }

    fn duration_hint(&self) -> Option<f64> {
        match self {
            Self::SoundCloud(job) => job.duration_secs(),
            Self::YouTube { .. } => None,
        }
    }

    fn decoder_extension(&self) -> Option<String> {
        match self {
            Self::SoundCloud(job) => Some(extension_for_mime(job.mime_type())),
            Self::YouTube { job, .. } => Some(extension_for_mime(&job.stream().mime_type)),
        }
    }
}

fn extension_for_mime(mime_type: &str) -> String {
    let mime = mime_type.to_ascii_lowercase();
    if mime.contains("webm") {
        "webm".to_owned()
    } else if mime.contains("mp4") || mime.contains("m4a") {
        "m4a".to_owned()
    } else if mime.contains("mpeg") || mime.contains("mp3") {
        "mp3".to_owned()
    } else if mime.contains("ogg") {
        "ogg".to_owned()
    } else {
        "bin".to_owned()
    }
}

type DownloadCompletion = Result<(PathBuf, Option<f64>), String>;

fn prepare_audio_download(
    state: &AppState,
    provider: &str,
    source_id: &str,
) -> Result<PreparedAudio, String> {
    let cache_dir = audio_cache_dir(state);
    fs::create_dir_all(&cache_dir)
        .map_err(|error| format!("cannot create audio cache dir: {error}"))?;
    match provider {
        "youtube" => {
            let video_id = normalize_video_id(source_id).map_err(|error| error.to_string())?;
            let webm_path = cache_dir.join(format!("{video_id}.webm"));
            if cached_file_usable(&webm_path) {
                return Ok(PreparedAudio::Complete {
                    path: webm_path,
                    duration_hint: None,
                });
            }
            let m4a_path = cache_dir.join(format!("{video_id}.m4a"));
            if cached_file_usable(&m4a_path) {
                return Ok(PreparedAudio::Complete {
                    path: m4a_path,
                    duration_hint: None,
                });
            }
            let provider = innertube_from_slot(&state.innertube)?;
            let dest = webm_path;
            let job = provider
                .start_streaming_download(&video_id, Some("webm"), &dest, MAX_AUDIO_BYTES)
                .map_err(|error| format!("youtube streaming preparation failed: {error}"))?;
            Ok(PreparedAudio::Streaming(StreamingJob::YouTube {
                job: Box::new(job),
                dest,
            }))
        }
        "soundcloud" => {
            let provider = soundcloud_from_slot(&state.soundcloud)?;
            match provider
                .start_download_audio(source_id, &cache_dir, MAX_AUDIO_BYTES)
                .map_err(|error| format!("soundcloud streaming preparation failed: {error}"))?
            {
                SoundCloudDownloadStart::Cached(download) => Ok(PreparedAudio::Complete {
                    path: download.path,
                    duration_hint: download.duration_secs,
                }),
                SoundCloudDownloadStart::Streaming(job) => {
                    Ok(PreparedAudio::Streaming(StreamingJob::SoundCloud(job)))
                }
            }
        }
        other => Err(format!(
            "provider '{other}' has no playable audio source yet"
        )),
    }
}

fn spawn_stream_download(
    state: &AppState,
    job: StreamingJob,
    playback_id: &str,
    cancel: Arc<AtomicBool>,
    job_cancel: Arc<AtomicBool>,
) -> tauri::async_runtime::JoinHandle<DownloadCompletion> {
    let progress_state = state.clone();
    let progress_id = playback_id.to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let mut on_progress = |progress: DownloadProgress| {
            if cancel.load(Ordering::SeqCst) || job_cancel.load(Ordering::SeqCst) {
                return false;
            }
            update_loading_progress(&progress_state, &progress_id, progress);
            true
        };
        match job {
            StreamingJob::SoundCloud(job) => (*job)
                .run(&mut on_progress)
                .map(|download| (download.path, download.duration_secs))
                .map_err(|error| error.to_string()),
            StreamingJob::YouTube { job, dest } => (*job)
                .run(&mut on_progress)
                .map(|_| (dest, None))
                .map_err(|error| error.to_string()),
        }
    })
}

async fn try_play_stream(
    state: &AppState,
    growing: GrowingFile,
    temp_path: PathBuf,
    extension: Option<String>,
    duration_hint: Option<f64>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    if cancel.load(Ordering::SeqCst) {
        return Err("playback cancelled".to_owned());
    }
    let audio = state.audio.clone();
    tauri::async_runtime::spawn_blocking(move || {
        match growing.wait_for_bytes(STREAM_PREBUFFER_BYTES, STREAM_PREBUFFER_TIMEOUT) {
            WaitOutcome::Ready => {}
            WaitOutcome::Failed(message) => return Err(message),
            WaitOutcome::TimedOut => {
                return Err("timed out waiting for initial audio data".to_owned());
            }
        }
        let byte_len = growing.total_bytes();
        let reader_file = growing.clone();
        let stream = StreamingInput::new(
            temp_path,
            extension,
            byte_len,
            move || -> party_audio::StreamReader { Box::new(reader_file.reader()) },
        );
        audio
            .play_stream_with_fades_and_duration(stream, 1.5, 2.0, duration_hint)
            .map_err(|error| format!("playback failed: {error}"))
    })
    .await
    .map_err(|error| format!("playback task failed: {error}"))?
}

async fn play_complete_file(
    state: &AppState,
    path: PathBuf,
    start_secs: f64,
    duration_hint: Option<f64>,
    playback_id: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<PlayOutcome, String> {
    if cancel.load(Ordering::SeqCst)
        || !runtime_active(state)
        || !playback_is_current(state, playback_id)
    {
        return Ok(PlayOutcome::Aborted);
    }
    let audio = state.audio.clone();
    let play_path = path.clone();
    let play_result = tauri::async_runtime::spawn_blocking(move || {
        if start_secs > 0.25 {
            audio.play_file_with_fades_duration_from(&play_path, start_secs, 0.5, 2.0, duration_hint)
        } else {
            audio.play_file_with_fades_and_duration(&play_path, 1.5, 2.0, duration_hint)
        }
    })
    .await
    .map_err(|error| format!("playback task failed: {error}"))?;
    play_result.map_err(|error| format!("playback failed: {error}"))?;

    if cancel.load(Ordering::SeqCst)
        || !runtime_active(state)
        || !playback_is_current(state, playback_id)
    {
        state.audio.stop_with_fade(0.3);
        return Ok(PlayOutcome::Aborted);
    }
    spawn_waveform_task(state, &path, playback_id, duration_hint);
    Ok(PlayOutcome::Started)
}

fn spawn_waveform_task(
    state: &AppState,
    path: &Path,
    playback_id: &str,
    duration_hint_secs: Option<f64>,
) {
    if !playback_is_current(state, playback_id) {
        return;
    }
    if let Ok(mut waveform) = state.waveform.lock()
        && waveform.playback_id.as_deref() == Some(playback_id)
    {
        waveform.path = Some(path.display().to_string());
        waveform.status = "loading".to_owned();
        waveform.error = None;
        waveform.ready = false;
        waveform.duration_secs = None;
    }
    if state.app.get().is_some() {
        let dto = state
            .waveform
            .lock()
            .map(|guard| waveform_dto(&guard))
            .unwrap_or(WaveformDto {
                playback_id: Some(playback_id.to_owned()),
                peaks: Vec::new(),
                ready: false,
                duration_secs: None,
                status: "loading".to_owned(),
                error: None,
            });
        state.emit_event("party://waveform", &dto);
    }
    let waveform_state = state.clone();
    let waveform_path = path.to_path_buf();
    let waveform_status_path = waveform_path.clone();
    let waveform_playback_id = playback_id.to_owned();
    tauri::async_runtime::spawn(async move {
        let computed = tauri::async_runtime::spawn_blocking(move || {
            load_or_compute_waveform(&waveform_path, duration_hint_secs)
        })
        .await;
        let mut emitted_dto: Option<WaveformDto> = None;
        match computed {
            Ok(Ok(analysis)) => {
                let duration = (analysis.duration_secs.is_finite() && analysis.duration_secs > 0.0)
                    .then_some(analysis.duration_secs);
                let peaks_ready = valid_waveform_peaks(&analysis.peaks);
                if let Ok(mut waveform) = waveform_state.waveform.lock()
                    && waveform.playback_id.as_deref() == Some(waveform_playback_id.as_str())
                {
                    waveform.peaks = analysis.peaks;
                    waveform.duration_secs = duration;
                    waveform.ready = peaks_ready;
                    waveform.status = if peaks_ready { "ready" } else { "unavailable" }.to_owned();
                    waveform.error = if peaks_ready {
                        None
                    } else {
                        Some("decoded waveform is empty".to_owned())
                    };
                    emitted_dto = Some(waveform_dto(&waveform));
                }
                if let Some(duration) = duration {
                    waveform_state
                        .audio
                        .set_duration_hint_if_missing(&waveform_status_path, duration);
                }
            }
            Ok(Err(error)) => {
                eprintln!(
                    "waveform analysis failed for playback {waveform_playback_id}: {error}"
                );
                if let Ok(mut waveform) = waveform_state.waveform.lock()
                    && waveform.playback_id.as_deref() == Some(waveform_playback_id.as_str())
                {
                    waveform.peaks.clear();
                    waveform.ready = false;
                    waveform.duration_secs = None;
                    waveform.status = "unavailable".to_owned();
                    waveform.error = Some(error);
                    emitted_dto = Some(waveform_dto(&waveform));
                }
            }
            Err(error) => {
                let message = format!("waveform task failed: {error}");
                eprintln!(
                    "waveform analysis failed for playback {waveform_playback_id}: {message}"
                );
                if let Ok(mut waveform) = waveform_state.waveform.lock()
                    && waveform.playback_id.as_deref() == Some(waveform_playback_id.as_str())
                {
                    waveform.peaks.clear();
                    waveform.ready = false;
                    waveform.duration_secs = None;
                    waveform.status = "unavailable".to_owned();
                    waveform.error = Some(message);
                    emitted_dto = Some(waveform_dto(&waveform));
                }
            }
        }
        if let Some(dto) = emitted_dto {
            waveform_state.emit_event("party://waveform", &dto);
            let status = playback_status(&waveform_state);
            waveform_state.publish_guest_playback(&status);
            // Let the Master refresh duration/seekable fallback immediately as well.
            waveform_state.emit_event("party://playback", &status);
        }
    });
}

async fn handle_stream_download_failure(
    state: &AppState,
    playback_id: &str,
    title: &str,
    error: &str,
) {
    eprintln!("audio stream download failed for playback {playback_id} ({title:?}): {error}");
    if !playback_is_current(state, playback_id) {
        return;
    }
    state.audio.stop_immediate();
    clear_loading_for(state, playback_id);
    {
        let mut controller = state.controller.lock().await;
        if controller.active_playback_id.as_deref() == Some(playback_id) {
            controller.active_playback_id = None;
        }
        if controller.handled_playback_id.as_deref() == Some(playback_id) {
            controller.handled_playback_id = None;
        }
        controller.busy = false;
    }
    if runtime_active(state) && playback_is_current(state, playback_id) {
        state.emit_notice(
            "error",
            format!("Couldn't play \"{title}\" — skipped to the next track."),
        );
        if let Err(error) = advance_party_locked(state) {
            eprintln!("auto-advance after stream failure failed: {error}");
        }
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
    let start_secs = smart_intro_cut_secs(state, playback);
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

    // 1. Try progressive playback while the download is still running.
    let prep_state = state.clone();
    let prep_provider = provider_name.clone();
    let prep_source = source_id.clone();
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        prepare_audio_download(&prep_state, &prep_provider, &prep_source)
    })
    .await
    .unwrap_or_else(|error| Err(format!("download preparation task failed: {error}")));
    match prepared {
        Ok(PreparedAudio::Complete {
            path,
            duration_hint,
        }) => {
            return play_complete_file(
                state,
                path,
                start_secs,
                duration_hint,
                &playback_id,
                &cancel,
            )
            .await;
        }
        Ok(PreparedAudio::Streaming(job)) => {
            let growing = job.growing().clone();
            let temp_path = job.temp_path();
            let extension = job.decoder_extension();
            let duration_hint = job.duration_hint();
            let job_cancel = Arc::new(AtomicBool::new(false));
            let job_handle = spawn_stream_download(
                state,
                job,
                &playback_id,
                Arc::clone(&cancel),
                Arc::clone(&job_cancel),
            );
            let stream_result = try_play_stream(
                state,
                growing,
                temp_path.clone(),
                extension,
                duration_hint,
                &cancel,
            )
            .await;
            if let Err(error) = stream_result {
                job_cancel.store(true, Ordering::SeqCst);
                eprintln!(
                    "progressive playback unavailable for playback {playback_id} (provider={provider_name}, source_id={source_id}): {error}; falling back to complete download"
                );
                // Detach the job: it observes `job_cancel`, removes its temporary file and exits.
                drop(job_handle);
            } else {
                if cancel.load(Ordering::SeqCst)
                    || !runtime_active(state)
                    || !playback_is_current(state, &playback_id)
                {
                    job_cancel.store(true, Ordering::SeqCst);
                    state.audio.stop_with_fade(0.3);
                    drop(job_handle);
                    return Ok(PlayOutcome::Aborted);
                }
                let finish_state = state.clone();
                let finish_id = playback_id.clone();
                let finish_title = playback.title.clone();
                let finish_temp = temp_path;
                tauri::async_runtime::spawn(async move {
                    match job_handle.await {
                        Ok(Ok((final_path, duration_hint))) => {
                            finish_state
                                .audio
                                .relink_stream_path(&finish_temp, &final_path);
                            spawn_waveform_task(
                                &finish_state,
                                &final_path,
                                &finish_id,
                                duration_hint,
                            );
                        }
                        Ok(Err(error)) => {
                            handle_stream_download_failure(
                                &finish_state,
                                &finish_id,
                                &finish_title,
                                &error,
                            )
                            .await;
                        }
                        Err(error) => {
                            handle_stream_download_failure(
                                &finish_state,
                                &finish_id,
                                &finish_title,
                                &format!("download task failed: {error}"),
                            )
                            .await;
                        }
                    }
                });
                return Ok(PlayOutcome::Started);
            }
        }
        Err(error) => {
            eprintln!(
                "progressive preparation failed for playback {playback_id} (provider={provider_name}, source_id={source_id}): {error}; falling back to complete download"
            );
        }
    }

    // 2. Fallback: download the complete file, then play it.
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
    play_complete_file(
        state,
        path,
        start_secs,
        duration_hint,
        &playback_id,
        &cancel,
    )
    .await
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

fn complete_and_advance_party(
    state: &AppState,
    completed_playback_id: &str,
) -> Result<PartySnapshot, String> {
    remove_auto_dj_plan(state, completed_playback_id);
    let snapshot = {
        let mut party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned".to_owned())?;
        let playback_id = PlaybackId::new(completed_playback_id);
        let _ = party.mark_playback_completed(&playback_id);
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
    clear_auto_dj_plans(state);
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
    reset_waveform(&state, &id);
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
        // Run independently from playback state so upcoming tracks are downloaded (and can then
        // be analyzed) as early as possible, even while paused or before a track starts.
        tokio::time::sleep(Duration::from_millis(350)).await;
        if !runtime_active(&state) {
            continue;
        }
        let Ok(snapshot) = current_party_snapshot(&state) else {
            continue;
        };
        let Some(current_playback) = snapshot.current_playback.as_ref() else {
            continue;
        };
        // Prioritize the current track's initial audio preparation; once it is playing (or
        // paused), prefetch follows the queue order round by round.
        if state
            .loading
            .lock()
            .map(|loading| loading.playback_id.is_some())
            .unwrap_or(false)
        {
            continue;
        }
        let current_source = (
            current_playback.provider.as_str(),
            current_playback.source_id.as_str(),
        );
        let mut candidate = None;
        for proposal in &snapshot.pending_proposals {
            if proposal.provider != "youtube" && proposal.provider != "soundcloud" {
                continue;
            }
            if (proposal.provider.as_str(), proposal.source_id.as_str()) == current_source {
                continue;
            }
            if cached_audio_usable(&state, &proposal.provider, &proposal.source_id) {
                continue;
            }
            let key = (proposal.provider.clone(), proposal.source_id.clone());
            let failed = state
                .prefetch
                .lock()
                .map(|prefetch| prefetch.failed.contains(&key) || prefetch.in_flight.is_some())
                .unwrap_or(true);
            if failed {
                continue;
            }
            candidate = Some(key);
            break;
        }
        let Some((provider, source_id)) = candidate else {
            continue;
        };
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

fn apply_analysis_features(
    state: &AppState,
    provider: &str,
    source_id: &str,
    data: &TrackAnalysisData,
) {
    let features = data.to_track_features();
    if !features.has_signal() {
        return;
    }
    let snapshot = {
        let Ok(mut party) = state.party.lock() else {
            return;
        };
        party.set_track_features(provider, source_id, features);
        party.snapshot()
    };
    state.publish_snapshot(&snapshot);
}

fn store_analysis_record(state: &AppState, key: &str, data: &TrackAnalysisData) {
    if let Ok(mut records) = state.analysis_records.lock() {
        records.insert(key.to_owned(), data.clone());
    }
}

async fn analysis_loop(state: AppState) {
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        if !runtime_active(&state) {
            continue;
        }
        let Ok(snapshot) = current_party_snapshot(&state) else {
            continue;
        };
        let mut candidates: Vec<(String, String, String)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        if let Some(current) = &snapshot.current_playback {
            let key = track_key(&current.provider, &current.source_id);
            if seen.insert(key.clone()) {
                candidates.push((current.provider.clone(), current.source_id.clone(), current.title.clone()));
            }
        }
        for proposal in &snapshot.pending_proposals {
            let provider = proposal.provider.clone();
            let source_id = proposal.source_id.clone();
            let key = track_key(&provider, &source_id);
            if seen.insert(key) {
                candidates.push((provider, source_id, proposal.title.clone()));
            }
        }

        // Phase 1: local ONNX/DSP analysis for any already-cached track (no network wait).
        let mut worked = false;
        'local: for (provider, source_id, title) in &candidates {
            let key = track_key(provider, source_id);
            let has_local = state
                .analysis_local_done
                .lock()
                .map(|done| done.contains(&key))
                .unwrap_or(false);
            let cached = cached_audio_path(&state, provider, source_id);
            if let Some(path) = cached.filter(|_| !has_local) {
                let inserted = state
                    .analysis_inflight
                    .lock()
                    .map(|mut inflight| inflight.insert(key.clone()))
                    .unwrap_or(false);
                if !inserted {
                    continue;
                }
                let task_state = state.clone();
                let task_title = title.clone();
                let result = tauri::async_runtime::spawn_blocking(move || {
                    // A malformed track or model crash must never poison the engine for the rest
                    // of the party: recover poisoned mutexes and turn panics into per-track errors.
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let mut engine = task_state
                            .analysis
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        engine.analyze_file(&path, &task_title, None)
                    }));
                    match outcome {
                        Ok(result) => result,
                        Err(_) => Err("local analysis panicked".to_owned()),
                    }
                })
                .await;
                if let Ok(mut inflight) = state.analysis_inflight.lock() {
                    inflight.remove(&key);
                }
                match result {
                    Ok(Ok(data)) => {
                        if let Ok(mut done) = state.analysis_local_done.lock() {
                            done.insert(key.clone());
                        }
                        if let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
                            attempted.insert(key.clone());
                        }
                        if let Ok(mut errors) = state.analysis_errors.lock() {
                            errors.remove(&key);
                        }
                        store_analysis_record(&state, &key, &data);
                        apply_analysis_features(&state, provider, source_id, &data);
                    }
                    Ok(Err(error)) => {
                        eprintln!("local analysis failed for {key}: {error}");
                        if let Ok(mut done) = state.analysis_local_done.lock() {
                            done.insert(key.clone());
                        }
                        if let Ok(mut errors) = state.analysis_errors.lock() {
                            errors.insert(key.clone(), error);
                        }
                    }
                    Err(error) => {
                        eprintln!("analysis task failed for {key}: {error}");
                        if let Ok(mut errors) = state.analysis_errors.lock() {
                            errors.insert(key.clone(), format!("analysis task failed: {error}"));
                        }
                    }
                }
                worked = true;
                break 'local;
            }
        }
        if worked {
            continue;
        }

        // Phase 2: catalogue metadata (ReccoBeats) for tracks not cached yet.
        for (provider, source_id, title) in &candidates {
            let key = track_key(provider, source_id);
            let attempted = state
                .analysis_meta_attempted
                .lock()
                .map(|attempted| attempted.contains(&key))
                .unwrap_or(true);
            if attempted {
                continue;
            }
            if let Ok(mut attempted) = state.analysis_meta_attempted.lock()
                && !attempted.insert(key.clone())
            {
                continue;
            }
            let task_state = state.clone();
            let task_title = title.clone();
            let result = tauri::async_runtime::spawn_blocking(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut engine = task_state
                        .analysis
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    engine.metadata_only(&task_title, None)
                }));
                Ok::<TrackAnalysisData, String>(outcome.unwrap_or_default())
            })
            .await;
            if let Ok(Ok(data)) = result
                && data.source != "none"
            {
                store_analysis_record(&state, &key, &data);
                apply_analysis_features(&state, provider, source_id, &data);
            }
            break;
        }
    }
}

fn analysis_record_to_track(record: &TrackAnalysisData) -> TrackAnalysis {
    let grid = match (record.bpm, record.beats.is_empty()) {
        (Some(bpm), false) if bpm.is_finite() && bpm > 0.0 => Some(BeatGrid {
            bpm,
            beats: record.beats.iter().map(|value| f64::from(*value)).collect(),
            downbeats: record
                .downbeats
                .iter()
                .map(|value| f64::from(*value))
                .collect(),
            confidence: f64::from(record.bpm_confidence.clamp(0.0, 1.0)),
        }),
        _ => None,
    };
    let intro_cue = record
        .intro_cue_secs
        .filter(|secs| secs.is_finite() && *secs > 0.0)
        .map(|time_secs| CuePoint {
            time_secs,
            confidence: if record.downbeats.len() >= 2 { 0.9 } else { 0.4 },
        });
    TrackAnalysis {
        duration_secs: record.duration_secs,
        grid,
        intro_cue,
        intro_energy: record.energy.unwrap_or(0.5),
        outro_energy: record.energy.unwrap_or(0.5),
        low_band_energy: record.low_band_energy,
    }
}

/// Returns the trusted Smart intro cut for single-track fallback playback, or 0.0.
fn smart_intro_cut_secs(state: &AppState, playback: &PlaybackView) -> f64 {
    let profile = state
        .settings
        .lock()
        .map(|settings| settings.auto_dj_profile)
        .unwrap_or_default();
    if profile != AutoDjProfile::Smart {
        return 0.0;
    }
    let Some(record) = state
        .analysis_records
        .lock()
        .ok()
        .and_then(|records| records.get(&track_key(&playback.provider, &playback.source_id)).cloned())
    else {
        return 0.0;
    };
    let Some(cue) = record.intro_cue_secs else {
        return 0.0;
    };
    let max_cut = 60.0_f64.min(record.duration_secs * 0.4);
    let quantized = record
        .downbeats
        .iter()
        .any(|downbeat| (f64::from(*downbeat) - cue).abs() <= 0.05);
    if record.duration_secs > 1.0
        && cue.is_finite()
        && cue > 0.0
        && cue <= max_cut
        && record.downbeats.len() >= 2
        && quantized
    {
        cue
    } else {
        0.0
    }
}

fn current_auto_dj_plan(state: &AppState, playback_id: &str) -> Option<PlannedMix> {
    state
        .planned_mixes
        .lock()
        .ok()
        .and_then(|plans| plans.get(playback_id).cloned())
}

fn store_auto_dj_plan(state: &AppState, playback_id: &str, plan: PlannedMix) {
    if let Ok(mut plans) = state.planned_mixes.lock() {
        plans.insert(playback_id.to_owned(), plan);
    }
}

fn remove_auto_dj_plan(state: &AppState, playback_id: &str) {
    if let Ok(mut plans) = state.planned_mixes.lock() {
        plans.remove(playback_id);
    }
}

fn clear_auto_dj_plans(state: &AppState) {
    if let Ok(mut plans) = state.planned_mixes.lock() {
        plans.clear();
    }
}

fn compute_auto_dj_plan(
    state: &AppState,
    playback: &PlaybackView,
    snapshot: &PartySnapshot,
) -> Option<PlannedMix> {
    let profile = state
        .settings
        .lock()
        .map(|settings| settings.auto_dj_profile)
        .unwrap_or_default();
    if profile == AutoDjProfile::Off {
        return None;
    }
    let next = snapshot.pending_proposals.first()?;
    let next_key = (next.provider.clone(), next.source_id.clone());
    let next_path = cached_audio_path(state, &next.provider, &next.source_id)?;
    let current_key = track_key(&playback.provider, &playback.source_id);
    let next_record_key = track_key(&next.provider, &next.source_id);
    let (current_record, next_record) = {
        let records = state.analysis_records.lock().ok()?;
        (
            records.get(&current_key)?.clone(),
            records.get(&next_record_key)?.clone(),
        )
    };
    let outgoing = analysis_record_to_track(&current_record);
    let incoming = analysis_record_to_track(&next_record);
    if outgoing.duration_secs <= 1.0 || incoming.duration_secs <= 1.0 {
        return None;
    }
    let auto_settings = AutoDjSettings {
        profile,
        intro_cut_enabled: profile == AutoDjProfile::Smart,
        ..AutoDjSettings::default()
    };
    let decision = AutoDjDirector::plan(&outgoing, &incoming, &auto_settings);
    Some(PlannedMix {
        next_key,
        next_path,
        decision,
        attached: false,
        failed: false,
    })
}

fn next_matches_plan(snapshot: &PartySnapshot, plan: &PlannedMix) -> bool {
    snapshot.pending_proposals.first().is_some_and(|next| {
        (next.provider.as_str(), next.source_id.as_str())
            == (plan.next_key.0.as_str(), plan.next_key.1.as_str())
    })
}

fn auto_dj_enabled(state: &AppState) -> bool {
    state
        .settings
        .lock()
        .map(|settings| settings.auto_dj_profile != AutoDjProfile::Off)
        .unwrap_or(false)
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
            cancel_active_download(&state);
            clear_loading(&state);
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
            // 1. An Auto-DJ transition is active for this playback: follow its phase.
            if let Some(transition) = state.audio.transition_status() {
                match transition.phase {
                    TransitionPhase::OutgoingOnly => {
                        let plan_ok = current_auto_dj_plan(&state, playback.playback_id.as_str())
                            .is_some_and(|plan| {
                                next_matches_plan(&snapshot, &plan) && auto_dj_enabled(&state)
                            });
                        if !plan_ok {
                            if let Err(error) = state.audio.cancel_pending_transition() {
                                eprintln!(
                                    "auto-dj cancel pending transition failed for {}: {error}",
                                    playback.playback_id
                                );
                            }
                            remove_auto_dj_plan(&state, playback.playback_id.as_str());
                        }
                        return;
                    }
                    TransitionPhase::Overlapping => return,
                    TransitionPhase::IncomingOnly => {
                        let planned_next = current_auto_dj_plan(
                            &state,
                            playback.playback_id.as_str(),
                        )
                        .map(|plan| plan.next_key);
                        if let Err(error) = state.audio.promote_incoming_to_single() {
                            eprintln!(
                                "auto-dj promote incoming failed for {}: {error}",
                                playback.playback_id
                            );
                            return;
                        }
                        let old_id = playback.playback_id.as_str().to_owned();
                        remove_auto_dj_plan(&state, &old_id);
                        let incoming_path = PathBuf::from(&transition.incoming_path);
                        match complete_and_advance_party(&state, &old_id) {
                            Ok(next_snapshot) => {
                                if let Some(next) = next_snapshot.current_playback {
                                    let next_key =
                                        (next.provider.clone(), next.source_id.clone());
                                    if planned_next.as_ref() == Some(&next_key) {
                                        let next_id = next.playback_id.to_string();
                                        controller.active_playback_id = Some(next_id.clone());
                                        controller.handled_playback_id = Some(next_id.clone());
                                        let duration_hint = state
                                            .analysis_records
                                            .lock()
                                            .ok()
                                            .and_then(|records| {
                                                records
                                                    .get(&track_key(
                                                        &next.provider,
                                                        &next.source_id,
                                                    ))
                                                    .map(|record| record.duration_secs)
                                            })
                                            .filter(|duration| {
                                                duration.is_finite() && *duration > 0.0
                                            });
                                        reset_waveform(&state, &next_id);
                                        spawn_waveform_task(
                                            &state,
                                            &incoming_path,
                                            &next_id,
                                            duration_hint,
                                        );
                                    } else {
                                        // Queue changed during the overlap: stop the now-stale
                                        // incoming deck and let the controller start the new next.
                                        state.audio.stop_with_fade(0.2);
                                        controller.active_playback_id = None;
                                        controller.handled_playback_id = None;
                                    }
                                } else {
                                    state.audio.stop_with_fade(0.3);
                                    controller.active_playback_id = None;
                                    controller.handled_playback_id = None;
                                }
                            }
                            Err(error) => {
                                eprintln!("auto-advance after transition failed: {error}");
                                state.audio.stop_with_fade(0.2);
                                controller.active_playback_id = None;
                                controller.handled_playback_id = None;
                            }
                        }
                        return;
                    }
                    TransitionPhase::Finished => {
                        // Both decks ended before the promotion tick (very short incoming):
                        // complete the current playback; the next tick handles the incoming one.
                        remove_auto_dj_plan(&state, playback.playback_id.as_str());
                        controller.active_playback_id = None;
                        controller.handled_playback_id = None;
                        if let Err(error) =
                            complete_and_advance_party(&state, playback.playback_id.as_str())
                        {
                            eprintln!("auto-advance after finished transition failed: {error}");
                        }
                        return;
                    }
                }
            }

            if audio.playing || audio.paused {
                // 2. Single-track playback: attach the prepared Auto-DJ transition as early as
                // possible so outgoing/incoming automation can settle before the handoff.
                if auto_dj_enabled(&state) {
                    let mut plan = current_auto_dj_plan(&state, playback.playback_id.as_str());
                    if plan
                        .as_ref()
                        .is_some_and(|plan| !next_matches_plan(&snapshot, plan))
                    {
                        remove_auto_dj_plan(&state, playback.playback_id.as_str());
                        plan = None;
                    }
                    if plan.is_none()
                        && let Some(computed) =
                            compute_auto_dj_plan(&state, &playback, &snapshot)
                    {
                        store_auto_dj_plan(
                            &state,
                            playback.playback_id.as_str(),
                            computed.clone(),
                        );
                        plan = Some(computed);
                    }
                    if let Some(mut plan) = plan {
                        if !plan.attached && !plan.failed {
                            match state.audio.start_tail_transition(
                                &plan.next_path,
                                &plan.decision,
                            ) {
                                Ok(()) => {
                                    plan.attached = true;
                                    store_auto_dj_plan(
                                        &state,
                                        playback.playback_id.as_str(),
                                        plan,
                                    );
                                }
                                Err(error) => {
                                    plan.failed = true;
                                    let next_key = plan.next_key.clone();
                                    store_auto_dj_plan(
                                        &state,
                                        playback.playback_id.as_str(),
                                        plan,
                                    );
                                    eprintln!(
                                        "auto-dj transition unavailable for {} (next {}:{}): {error}",
                                        playback.playback_id, next_key.0, next_key.1
                                    );
                                }
                            }
                        } else if plan.attached {
                            // Transition disappeared unexpectedly without promotion; clear it so
                            // the next tick can rebuild/fallback cleanly.
                            remove_auto_dj_plan(&state, playback.playback_id.as_str());
                        }
                    }
                }
                return;
            }

            // The active track finished on its own (no attached transition): count it as played,
            // then advance.
            controller.active_playback_id = None;
            controller.handled_playback_id = None;
            remove_auto_dj_plan(&state, playback.playback_id.as_str());
            match complete_and_advance_party(&state, playback.playback_id.as_str()) {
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
        tokio::time::sleep(Duration::from_millis(500)).await;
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
        let mut emit_playback = false;
        if let Ok(mut monitor) = state.monitor.lock()
            && monitor.last_playback.as_ref() != Some(&playback)
        {
            let position_only_running = playback.playing
                && !playback.paused
                && !playback.preparing
                && monitor.last_playback.as_ref().is_some_and(|previous| {
                    previous.playing == playback.playing
                        && previous.paused == playback.paused
                        && previous.preparing == playback.preparing
                        && previous.path == playback.path
                        && previous.volume == playback.volume
                        && previous.duration_secs == playback.duration_secs
                });
            let throttle_due = monitor
                .last_playback_emit
                .map(|instant| instant.elapsed() >= Duration::from_millis(900))
                .unwrap_or(true);
            if !position_only_running || throttle_due {
                monitor.last_playback = Some(playback.clone());
                monitor.last_playback_emit = Some(std::time::Instant::now());
                emit_playback = true;
            }
        }
        if emit_playback {
            state.publish_guest_playback(&playback);
            state.emit_event("party://playback", &playback);
        }
        state.publish_presence();
        media_controls::sync_media_controls(&state);

        if let Ok(snapshot) = current_party_snapshot(&state) {
            let insights = build_track_insights(&state, &snapshot);
            let should_emit_insights = match state.monitor.lock() {
                Ok(mut monitor) => {
                    if monitor.last_insights.as_ref() != Some(&insights) {
                        monitor.last_insights = Some(insights.clone());
                        true
                    } else {
                        false
                    }
                }
                Err(_) => false,
            };
            if should_emit_insights {
                state.emit_event("party://insights", &insights);
            }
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
                state.sync_guest_invite(runtime.public_invite_url.as_deref());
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
fn get_track_insights(state: State<'_, AppState>) -> Result<Vec<TrackInsightDto>, String> {
    let snapshot = current_party_snapshot(&state)?;
    Ok(build_track_insights(&state, &snapshot))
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

pub(crate) async fn host_skip_action(state: &AppState) -> Result<PartySnapshot, String> {
    cancel_active_download(state);
    clear_loading(state);
    {
        let mut controller = state.controller.lock().await;
        controller.active_playback_id = None;
        controller.handled_playback_id = None;
    }
    skip_and_advance(state, true)
}

#[tauri::command]
async fn skip_current(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    host_skip_action(state.inner()).await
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
async fn seek_playback(
    state: State<'_, AppState>,
    position_secs: f64,
) -> Result<PlaybackStatusDto, String> {
    let state = state.inner().clone();
    let audio = state.audio.clone();
    tauri::async_runtime::spawn_blocking(move || audio.seek(position_secs))
        .await
        .map_err(|error| format!("seek task failed: {error}"))?
        .map_err(|error| format!("seek failed: {error}"))?;
    Ok(playback_status(&state))
}

#[tauri::command]
fn get_current_waveform(state: State<'_, AppState>) -> WaveformDto {
    state
        .waveform
        .lock()
        .map(|guard| waveform_dto(&guard))
        .unwrap_or(WaveformDto {
            playback_id: None,
            peaks: Vec::new(),
            ready: false,
            duration_secs: None,
            status: "idle".to_owned(),
            error: None,
        })
}

#[tauri::command]
fn open_skip_vote(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    let elapsed = state.audio.status().position_secs.unwrap_or(0.0);
    with_party(&state, |party| {
        party.open_skip_motion(elapsed)?;
        Ok(())
    })
}

#[tauri::command]
fn host_add_track(
    state: State<'_, AppState>,
    provider: String,
    source_id: String,
    title: String,
) -> Result<PartySnapshot, String> {
    let host = state.host_participant.clone();
    with_party(&state, |party| {
        party.submit_external_proposal(&host, title, provider, source_id)?;
        Ok(())
    })
}

#[tauri::command]
fn remove_pending_proposal(
    state: State<'_, AppState>,
    proposal_id: String,
) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.remove_pending_proposal(&ProposalId::new(proposal_id))?;
        Ok(())
    })
}

#[tauri::command]
async fn search_music_page(
    state: State<'_, AppState>,
    query: String,
    cursor: Option<String>,
    limit: Option<usize>,
) -> Result<MusicSearchPageDto, String> {
    let state = state.inner().clone();
    let limit = limit.unwrap_or(8).clamp(1, 20);
    let page = tauri::async_runtime::spawn_blocking(move || {
        let search = CompositeGuestSearch {
            innertube: Arc::clone(&state.innertube),
            soundcloud: Arc::clone(&state.soundcloud),
        };
        search.search_page(&query, cursor.as_deref(), limit)
    })
    .await
    .map_err(|error| format!("search task failed: {error}"))??;
    Ok(MusicSearchPageDto {
        results: page
            .results
            .into_iter()
            .map(|item| MusicSearchItemDto {
                provider: item.provider,
                source_id: item.source_id,
                title: item.title,
                author: item.author,
                duration_secs: item.duration_secs,
                thumbnail_url: item.thumbnail_url,
            })
            .collect(),
        next_cursor: page.next_cursor,
    })
}

#[tauri::command]
async fn search_music_suggestions(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<String>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let search = CompositeGuestSearch {
            innertube: Arc::clone(&state.innertube),
            soundcloud: Arc::clone(&state.soundcloud),
        };
        search.suggestions(&query, 8)
    })
    .await
    .map_err(|error| format!("suggestion task failed: {error}"))?
}

#[tauri::command]
fn make_qr_svg(url: String) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() || url.len() > 2048 {
        return Err("invalid QR URL".to_owned());
    }
    party_server::qr_svg(url).map_err(|error| error.to_string())
}

#[tauri::command]
fn get_presence(state: State<'_, AppState>) -> Result<Vec<GuestPresence>, String> {
    let guard = state
        .guest_server
        .lock()
        .map_err(|_| "guest server lock is poisoned".to_owned())?;
    Ok(guard
        .as_ref()
        .map(GuestServerHandle::presence)
        .unwrap_or_default())
}

#[tauri::command]
fn host_vote_skip(state: State<'_, AppState>, choice: String) -> Result<PartySnapshot, String> {
    let choice = match choice.trim().to_ascii_lowercase().as_str() {
        "yes" | "skip" => SkipVoteChoice::Yes,
        "no" | "keep" => SkipVoteChoice::No,
        _ => return Err("invalid vote choice".to_owned()),
    };
    let host = state.host_participant.clone();
    with_party(&state, |party| {
        party.cast_vote(&host, choice)?;
        Ok(())
    })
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

/// Builds the loopback party-screen URL (with the invite token fragment) served by the embedded
/// guest server, so the Master window displays the exact same `/screen` page as TVs and clients.
fn local_party_screen_url(info: &GuestServerInfo) -> Result<tauri::Url, String> {
    let fragment = info
        .invite_url
        .split_once('#')
        .map(|(_, fragment)| fragment)
        .unwrap_or("");
    let raw = format!("{}/screen#{}", info.local_url.trim_end_matches('/'), fragment);
    raw.parse::<tauri::Url>()
        .map_err(|error| format!("invalid party screen URL: {error}"))
}

/// Opens (or focuses) the unique read-only party screen served by the embedded guest server.
#[tauri::command]
fn open_kiosk_window(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<(), String> {
    let screen_url = {
        let guard = state
            .guest_server
            .lock()
            .map_err(|_| "guest server lock is poisoned".to_owned())?;
        let handle = guard
            .as_ref()
            .ok_or_else(|| "Start the party to open the party screen.".to_owned())?;
        local_party_screen_url(handle.info())?
    };
    if let Some(existing) = app.get_webview_window("kiosk") {
        existing
            .navigate(screen_url)
            .map_err(|error| format!("failed to refresh party screen window: {error}"))?;
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }
    WebviewWindowBuilder::new(&app, "kiosk", WebviewUrl::External(screen_url))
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

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> AppSettings {
    state
        .settings
        .lock()
        .map(|settings| settings.clone())
        .unwrap_or_default()
}

fn persist_settings(state: &AppState) {
    let Some(path) = state.settings_path.get() else {
        return;
    };
    let Ok(settings) = state.settings.lock().map(|settings| settings.clone()) else {
        return;
    };
    if let Ok(text) = serde_json::to_string_pretty(&settings) {
        let _ = fs::write(path, text);
    }
}

#[tauri::command]
fn set_auto_dj_profile(
    state: State<'_, AppState>,
    profile: String,
) -> Result<AppSettings, String> {
    let parsed = match profile.trim().to_ascii_lowercase().as_str() {
        "off" => AutoDjProfile::Off,
        "smooth" => AutoDjProfile::Smooth,
        "smart" => AutoDjProfile::Smart,
        _ => return Err("invalid Auto-DJ profile".to_owned()),
    };
    let updated = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        settings.auto_dj_profile = parsed;
        settings.clone()
    };
    clear_auto_dj_plans(&state);
    if state
        .audio
        .transition_status()
        .is_some_and(|status| status.phase == TransitionPhase::OutgoingOnly)
    {
        let _ = state.audio.cancel_pending_transition();
    }
    persist_settings(&state);
    Ok(updated)
}

#[tauri::command]
async fn set_reccobeats_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AppSettings, String> {
    let state = state.inner().clone();
    let updated = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        settings.reccobeats_enabled = enabled;
        settings.clone()
    };
    if enabled && let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
        attempted.clear();
    }
    persist_settings(&state);
    let analysis = Arc::clone(&state.analysis);
    tauri::async_runtime::spawn_blocking(move || {
        let mut engine = analysis
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        engine.set_reccobeats_enabled(enabled);
    })
    .await
    .map_err(|error| format!("settings task failed: {error}"))?;
    Ok(updated)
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
            state.start_media_controls();
            let cache_root = app
                .path()
                .app_cache_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("party-player-cache"));
            let cache_dir = cache_root.join("audio");
            let thumbnail_dir = cache_root.join("thumbnails");
            let cleaned =
                cleanup_partial_downloads(&cache_dir) + cleanup_partial_downloads(&thumbnail_dir);
            if cleaned > 0 {
                eprintln!("removed {cleaned} orphaned partial download(s) from cache");
            }
            prune_audio_cache(&cache_dir, MAX_AUDIO_CACHE_BYTES);
            let models_dir = cache_root.join("models");
            if let Ok(mut engine) = state.analysis.lock() {
                engine.set_models_dir(models_dir);
            }
            let settings_path = cache_root.join("settings.json");
            if let Ok(text) = fs::read_to_string(&settings_path)
                && let Ok(loaded) = serde_json::from_str::<AppSettings>(&text)
            {
                if let Ok(mut settings) = state.settings.lock() {
                    *settings = loaded.clone();
                }
                if let Ok(mut engine) = state.analysis.lock() {
                    engine.set_reccobeats_enabled(loaded.reccobeats_enabled);
                }
            }
            let _ = state.settings_path.set(settings_path);
            let _ = state.cache_dir.set(cache_dir);
            let _ = state.thumbnail_dir.set(thumbnail_dir);

            // Warm Beat This!/PANNs models in the background as soon as the app starts so the
            // first queued track does not pay model download/load latency.
            let warm_state = state.clone();
            tauri::async_runtime::spawn(async move {
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    let mut engine = warm_state
                        .analysis
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    engine.warm_models();
                })
                .await;
            });

            if let Err(error) = start_party_sync(&state) {
                eprintln!("party auto-start failed: {error}");
                state.emit_notice(
                    "error",
                    "Couldn't open the guest invite automatically. Use Start party to try again.",
                );
            }
            tauri::async_runtime::spawn(monitor_loop(state.clone()));
            tauri::async_runtime::spawn(controller_loop(state.clone()));
            tauri::async_runtime::spawn(analysis_loop(state.clone()));
            tauri::async_runtime::spawn(prefetch_loop(state));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            get_playback_status,
            get_track_insights,
            get_runtime_status,
            start_party,
            stop_party,
            pause_playback,
            resume_playback,
            skip_current,
            set_playback_volume,
            seek_playback,
            get_current_waveform,
            open_skip_vote,
            host_add_track,
            remove_pending_proposal,
            search_music_page,
            search_music_suggestions,
            make_qr_svg,
            get_presence,
            host_vote_skip,
            set_join_policy,
            kick_participant,
            approve_join,
            reject_join,
            open_kiosk_window,
            get_app_info,
            get_settings,
            set_auto_dj_profile,
            set_reccobeats_enabled,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "party-player-master-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test dir");
        dir
    }

    #[test]
    fn waveform_peak_validation_rejects_empty_zero_and_invalid_values() {
        assert!(!valid_waveform_peaks(&[]));
        assert!(!valid_waveform_peaks(&vec![0.0; 128]));
        assert!(!valid_waveform_peaks(&[0.5; 8]));
        assert!(!valid_waveform_peaks(&vec![f32::NAN; 128]));
        assert!(valid_waveform_peaks(&vec![0.5; 128]));
    }

    #[test]
    fn waveform_sidecar_v3_is_written_validated_and_regenerated() {
        let dir = temp_dir("sidecar");
        let audio = dir.join("tone.webm");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/party-audio/tests/fixtures/opus_stereo_tone.webm");
        fs::copy(&fixture, &audio).expect("copy fixture");

        let first = load_or_compute_waveform(&audio, None).expect("compute waveform");
        assert_eq!(first.peaks.len(), WAVEFORM_BINS);
        assert!(first.duration_secs > 0.0);
        assert!(valid_waveform_peaks(&first.peaks));

        let sidecar = waveform_sidecar_path(&audio);
        let metadata: WaveformSidecar =
            serde_json::from_str(&fs::read_to_string(&sidecar).expect("read sidecar"))
                .expect("parse sidecar");
        assert_eq!(metadata.version, WAVEFORM_SIDECAR_VERSION);
        assert_eq!(
            metadata.file_size,
            fs::metadata(&audio).expect("audio metadata").len()
        );
        assert_eq!(metadata.peaks, first.peaks);

        // Stale metadata (wrong file size) is rejected and the cache is regenerated.
        let stale = WaveformSidecar {
            version: WAVEFORM_SIDECAR_VERSION,
            file_size: metadata.file_size.saturating_add(1),
            duration_secs: 1.0,
            peaks: vec![0.5; WAVEFORM_BINS],
        };
        fs::write(&sidecar, serde_json::to_string(&stale).expect("serialize stale")).expect("write");
        let second = load_or_compute_waveform(&audio, None).expect("recompute stale waveform");
        assert_eq!(second.peaks, first.peaks);
        assert_ne!(second.peaks, stale.peaks);
        let refreshed: WaveformSidecar =
            serde_json::from_str(&fs::read_to_string(&sidecar).expect("read refreshed sidecar"))
                .expect("parse refreshed sidecar");
        assert_eq!(refreshed.version, WAVEFORM_SIDECAR_VERSION);
        assert_eq!(refreshed.file_size, metadata.file_size);

        // All-zero/empty caches are rejected as well.
        let zeroed = WaveformSidecar {
            version: WAVEFORM_SIDECAR_VERSION,
            file_size: metadata.file_size,
            duration_secs: metadata.duration_secs,
            peaks: vec![0.0; WAVEFORM_BINS],
        };
        fs::write(&sidecar, serde_json::to_string(&zeroed).expect("serialize zeroed")).expect("write");
        let third = load_or_compute_waveform(&audio, None).expect("recompute zeroed waveform");
        assert_eq!(third.peaks, first.peaks);
        assert!(valid_waveform_peaks(&third.peaks));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_dj_plan_handles_off_smooth_smart_and_smart_intro_cut() {
        let state = AppState::new();
        let dir = temp_dir("auto-dj-plan");
        state
            .cache_dir
            .set(dir.clone())
            .expect("cache dir once");
        fs::write(dir.join("aaaaaaaaaaa.webm"), b"a").expect("outgoing cache");
        fs::write(dir.join("bbbbbbbbbbb.webm"), b"b").expect("incoming cache");
        let (snapshot, playback) = {
            let mut party = state.party.lock().expect("party");
            let host = state.host_participant.clone();
            party
                .submit_external_proposal(&host, "Outgoing", "youtube", "aaaaaaaaaaa")
                .expect("outgoing proposal");
            party.auto_advance().expect("advance").expect("turn");
            party
                .submit_external_proposal(&host, "Incoming", "youtube", "bbbbbbbbbbb")
                .expect("incoming proposal");
            let snapshot = party.snapshot();
            let playback = snapshot.current_playback.clone().expect("current");
            (snapshot, playback)
        };
        let make_record = |bpm: f64, intro: f64| TrackAnalysisData {
            duration_secs: 120.0,
            bpm: Some(bpm),
            bpm_confidence: 0.85,
            beats: (0..240).map(|index| index as f32 * 0.5).collect(),
            downbeats: (0..60).map(|index| (index * 2) as f32).collect(),
            intro_cue_secs: Some(intro),
            energy: Some(0.6),
            low_band_energy: 0.5,
            confidence: 0.8,
            source: "local".to_owned(),
            ..TrackAnalysisData::default()
        };
        {
            let mut records = state.analysis_records.lock().expect("records");
            records.insert(
                "youtube:aaaaaaaaaaa".to_owned(),
                make_record(120.0, 2.0),
            );
            records.insert(
                "youtube:bbbbbbbbbbb".to_owned(),
                make_record(122.0, 0.0),
            );
        }

        assert_eq!(smart_intro_cut_secs(&state, &playback), 2.0);
        let smart = compute_auto_dj_plan(&state, &playback, &snapshot).expect("smart plan");
        assert!(smart.decision.style != party_core::TransitionStyle::FadeOutIn);
        assert!((smart.decision.outgoing_end_secs - 120.0).abs() < 60.0);

        state.settings.lock().expect("settings").auto_dj_profile = AutoDjProfile::Smooth;
        assert_eq!(smart_intro_cut_secs(&state, &playback), 0.0);
        let smooth = compute_auto_dj_plan(&state, &playback, &snapshot).expect("smooth plan");
        assert_eq!(smooth.decision.incoming_start_secs, 0.0);
        assert!(smooth.decision.effects.is_empty());

        state.settings.lock().expect("settings").auto_dj_profile = AutoDjProfile::Off;
        assert!(compute_auto_dj_plan(&state, &playback, &snapshot).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_party_screen_url_uses_loopback_and_preserves_invite_fragment() {
        let info = GuestServerInfo {
            base_url: "http://192.168.1.20:43123".to_owned(),
            local_url: "http://127.0.0.1:43123".to_owned(),
            invite_url: "http://192.168.1.20:43123/join#abcdef".to_owned(),
            screen_url: "http://192.168.1.20:43123/screen#abcdef".to_owned(),
            qr_svg: "<svg/>".to_owned(),
            port: 43123,
            mdns_service_name: None,
            mdns_host: None,
            mdns_error: None,
        };
        let url = local_party_screen_url(&info).expect("screen URL");
        assert_eq!(url.as_str(), "http://127.0.0.1:43123/screen#abcdef");
    }
}
