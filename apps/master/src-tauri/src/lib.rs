//! Tauri shell for the Party Player Master app (Linux arm64 first).
//!
//! The app auto-starts the party runtime (embedded guest web server, mDNS, OpenTunnel, QR code)
//! and an automatic playback controller: when the queue is non-empty the next turn is resolved,
//! downloaded through the in-process `innertube-rs` session and played with fades; when a track
//! ends or is skipped the next turn starts automatically without blocking on a failed track.

mod android_media;
mod android_update;
#[cfg(desktop)]
mod media_controls;
mod update;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use party_analysis::{AnalysisEngine, AnalysisOptions, AnalysisStage, TrackAnalysisData};
use party_audio::{
    AudioPlayer, PlaybackStatus, SeekOrigin, SeekOutcome, StreamingInput, TransitionPhase,
};
use party_core::autodj::TransitionOption;
use party_core::{
    AutoDjDirector, AutoDjProfile, AutoDjSettings, BeatGrid, CuePoint, JoinPolicy, ParticipantId,
    PlaybackId, ProposalId, SkipVoteChoice, TrackAnalysis, TransitionDecision, TransitionStyle,
    VoteOutcome,
};
use party_media::{
    DownloadProgress, GrowingFile, InnertubeDownloadJob, InnertubeProvider, LyricsClient,
    LyricsResult, LyricsStatus, MAX_AUDIO_BYTES, MAX_THUMBNAIL_BYTES, MediaError, SearchRequest,
    SoundCloudAnonDownload, SoundCloudAnonProvider, SoundCloudDownloadJob, SoundCloudDownloadStart,
    WaitOutcome, cleanup_partial_downloads, download_thumbnail_to_file,
    fetch_youtube_track_metadata, normalize_video_id, thumbnail_content_type,
    youtube_thumbnail_urls,
};
use party_node::{PartyService, PartySnapshot, PlaybackOutcome, PlaybackView};
use party_server::{
    GuestLyrics, GuestLyricsLine, GuestLyricsProvider, GuestPlaybackView, GuestPresence,
    GuestSearchDurationFilter, GuestSearchItem, GuestSearchPage, GuestSearchProvider, GuestServer,
    GuestServerConfig, GuestServerHandle, GuestServerInfo, GuestThumbnail, GuestThumbnailProvider,
};
use party_tunnel::{OpenTunnelProvider, TunnelError, TunnelManager, TunnelStatus};
use serde::{Deserialize, Serialize};
use std::fs;
use tauri::{Emitter, Manager, RunEvent, State};
#[cfg(desktop)]
use tauri::{WebviewUrl, WebviewWindowBuilder};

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
    active_seeks: Arc<AtomicU64>,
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
    waveform_generation: Arc<AtomicU64>,
    waveform_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    #[cfg(desktop)]
    media_controls: Arc<Mutex<Option<media_controls::MediaService>>>,
    analysis_lanes: Arc<Mutex<Vec<AnalysisLane>>>,
    analysis_records: Arc<Mutex<HashMap<String, TrackAnalysisData>>>,
    analysis_meta_attempted: Arc<Mutex<HashSet<String>>>,
    analysis_local_done: Arc<Mutex<HashSet<String>>>,
    analysis_inflight: Arc<Mutex<HashMap<String, AnalysisProgress>>>,
    analysis_errors: Arc<Mutex<HashMap<String, String>>>,
    analysis_retry: Arc<Mutex<HashMap<String, AnalysisRetryState>>>,
    analysis_store_dir: Arc<OnceLock<PathBuf>>,
    analysis_notify: Arc<tokio::sync::Notify>,
    heavy_cpu: Arc<tokio::sync::Semaphore>,
    lyrics: Arc<Mutex<LyricsClient>>,
    settings: Arc<Mutex<AppSettings>>,
    settings_path: Arc<OnceLock<PathBuf>>,
    planned_mixes: Arc<Mutex<HashMap<String, PlannedMix>>>,
    transition_override: Arc<Mutex<Option<(String, TransitionStyle)>>>,
    history: Arc<Mutex<Vec<TrackHistoryEntryDto>>>,
    history_path: Arc<OnceLock<PathBuf>>,
    history_seq: Arc<AtomicU64>,
    session_seen_playbacks: Arc<Mutex<HashMap<String, String>>>,
    likes: Arc<Mutex<BTreeMap<String, Vec<String>>>>,
    likes_path: Arc<OnceLock<PathBuf>>,
    provider_health: Arc<Mutex<ProviderHealthState>>,
    app: Arc<OnceLock<tauri::AppHandle>>,
}

fn default_history_outcome() -> String {
    "completed".to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TrackHistoryEntryDto {
    id: String,
    played_at_secs: u64,
    playback_id: String,
    round: u32,
    participant: String,
    display_name: Option<String>,
    title: String,
    provider: String,
    source_id: String,
    #[serde(default)]
    artist: Option<String>,
    cached: bool,
    #[serde(default = "default_history_outcome")]
    outcome: String,
    #[serde(default)]
    liked: bool,
    #[serde(default)]
    like_count: u32,
    #[serde(default)]
    skip_yes: Option<u32>,
    #[serde(default)]
    skip_no: Option<u32>,
    #[serde(default)]
    skip_eligible: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ProviderStatusDto {
    available: bool,
    reason: Option<String>,
    retry_at_secs: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ProviderHealthDto {
    youtube: ProviderStatusDto,
    soundcloud: ProviderStatusDto,
}

const MAX_HISTORY_ENTRIES: usize = 500;
const ERROR_DETAIL_MAX_CHARS: usize = 500;
const PROVIDER_RETRY_BASE_SECS: u64 = 300;
const PROVIDER_RETRY_MAX_SECS: u64 = 900;
const YOUTUBE_FAILURE_THRESHOLD: u32 = 2;
const SOUNDCLOUD_FAILURE_THRESHOLD: u32 = 3;
const TRACK_FAILURE_NOTICE_COOLDOWN_SECS: u64 = 120;
const PROVIDER_PROBE_INTERVAL: Duration = Duration::from_secs(10);
const SEEK_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Debug)]
struct ProviderCircuitState {
    available: bool,
    reason: Option<String>,
    consecutive_failures: u32,
    retry_at_secs: Option<u64>,
    backoff_secs: u64,
}

impl Default for ProviderCircuitState {
    fn default() -> Self {
        Self {
            available: true,
            reason: None,
            consecutive_failures: 0,
            retry_at_secs: None,
            backoff_secs: PROVIDER_RETRY_BASE_SECS,
        }
    }
}

impl ProviderCircuitState {
    fn status_dto(&self) -> ProviderStatusDto {
        ProviderStatusDto {
            available: self.available,
            reason: self.reason.clone(),
            retry_at_secs: if self.available {
                None
            } else {
                self.retry_at_secs
            },
        }
    }

    fn trip(&mut self, reason: impl Into<String>, now: u64) {
        self.available = false;
        self.reason = Some(reason.into());
        self.backoff_secs = PROVIDER_RETRY_BASE_SECS;
        self.retry_at_secs = Some(now.saturating_add(self.backoff_secs));
    }

    fn register_failed_probe(&mut self, now: u64) {
        self.available = false;
        if self.reason.is_none() {
            self.reason = Some("Network error".to_owned());
        }
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let next_backoff = self
            .backoff_secs
            .max(PROVIDER_RETRY_BASE_SECS)
            .saturating_mul(2)
            .min(PROVIDER_RETRY_MAX_SECS);
        self.backoff_secs = next_backoff;
        self.retry_at_secs = Some(now.saturating_add(next_backoff));
    }

    fn recover(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Default)]
struct ProviderHealthState {
    youtube: ProviderCircuitState,
    soundcloud: ProviderCircuitState,
    probe_in_flight: bool,
    failure_notices: HashMap<(String, String), u64>,
}

impl ProviderHealthState {
    fn dto(&self) -> ProviderHealthDto {
        ProviderHealthDto {
            youtube: self.youtube.status_dto(),
            soundcloud: self.soundcloud.status_dto(),
        }
    }

    fn provider_available(&self, provider: &str) -> bool {
        match provider {
            "youtube" => self.youtube.available,
            "soundcloud" => self.soundcloud.available,
            _ => true,
        }
    }
}

fn lock_provider_health(state: &AppState) -> std::sync::MutexGuard<'_, ProviderHealthState> {
    state
        .provider_health
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn provider_slot_available(slot: &Arc<Mutex<ProviderHealthState>>, provider: &str) -> bool {
    slot.lock()
        .map(|health| health.provider_available(provider))
        .unwrap_or(true)
}

fn provider_available(state: &AppState, provider: &str) -> bool {
    lock_provider_health(state).provider_available(provider)
}

const MIN_SEARCH_DURATION_FILTER_MINUTES: u32 = 1;
const MAX_SEARCH_DURATION_FILTER_MINUTES: u32 = 240;

fn default_true() -> bool {
    true
}

fn default_search_duration_filter_minutes() -> u32 {
    8
}

fn clamp_search_duration_filter_minutes(minutes: u32) -> u32 {
    minutes.clamp(
        MIN_SEARCH_DURATION_FILTER_MINUTES,
        MAX_SEARCH_DURATION_FILTER_MINUTES,
    )
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct AppSettings {
    auto_dj_profile: AutoDjProfile,
    reccobeats_enabled: bool,
    allow_audio_upload: bool,
    #[serde(default = "default_true")]
    search_duration_filter_enabled: bool,
    #[serde(default = "default_search_duration_filter_minutes")]
    search_duration_filter_minutes: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auto_dj_profile: AutoDjProfile::Smart,
            reccobeats_enabled: true,
            allow_audio_upload: false,
            search_duration_filter_enabled: true,
            search_duration_filter_minutes: default_search_duration_filter_minutes(),
        }
    }
}

#[derive(Clone, Debug)]
struct PlannedMix {
    next_key: (String, String),
    next_path: PathBuf,
    decision: TransitionDecision,
    options: Vec<TransitionOption>,
    forced_style: Option<TransitionStyle>,
    attached: bool,
    failed: bool,
    failure_reason: Option<String>,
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

#[cfg(target_os = "android")]
const ANALYSIS_LANE_COUNT: usize = 1;
#[cfg(not(target_os = "android"))]
const ANALYSIS_LANE_COUNT: usize = 2;

const ANALYSIS_LOOP_INTERVAL: Duration = Duration::from_millis(250);
const ANALYSIS_JOB_TIMEOUT: Duration = Duration::from_secs(240);
const ANALYSIS_TIMEOUT_RETRY_DELAY: Duration = Duration::from_secs(10);
const MAX_ANALYSIS_TIMEOUT_RETRIES: u8 = 1;
const ANALYSIS_TIMED_OUT_ERROR: &str = "Analysis timed out";
const ATTACH_LEAD_SECS: f64 = 8.0;
const MIX_ATTACH_END_MARGIN_SECS: f64 = 0.05;
const MIX_WINDOW_PASSED_REASON: &str =
    "The planned mix window had already passed — using a standard fade.";

/// Blocking-work slot for one analysis lane. A new job must not start on the lane's engine until
/// the previous blocking task has actually returned (blocking work cannot be aborted).
#[derive(Debug, Default)]
struct AnalysisWorkerState {
    busy: bool,
    cancel: Option<Arc<AtomicBool>>,
    key: Option<String>,
    started_at: Option<std::time::Instant>,
    timeout: Option<Duration>,
    timed_out: bool,
}

struct AnalysisLane {
    engine: Arc<Mutex<AnalysisEngine>>,
    worker: AnalysisWorkerState,
}

impl AnalysisLane {
    fn new(engine: Arc<Mutex<AnalysisEngine>>) -> Self {
        Self {
            engine,
            worker: AnalysisWorkerState::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AnalysisRetryState {
    attempts: u8,
    retry_at: Option<std::time::Instant>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AnalysisCandidate {
    provider: String,
    source_id: String,
    title: String,
}

#[derive(Clone, Debug, PartialEq)]
struct AnalysisProgress {
    stage: String,
    progress: f32,
}

#[derive(Debug, Default)]
struct MonitorState {
    last_snapshot: Option<PartySnapshot>,
    last_playback: Option<PlaybackStatusDto>,
    last_runtime: Option<RuntimeStatusDto>,
    last_presence: Option<Vec<GuestPresence>>,
    last_insights: Option<Vec<TrackInsightDto>>,
    last_history: Option<Vec<TrackHistoryEntryDto>>,
    last_playback_emit: Option<std::time::Instant>,
    last_analysis_candidates: Option<(Option<String>, Vec<String>)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct TransitionInsightDto {
    next_key: String,
    next_title: Option<String>,
    style: String,
    attached: bool,
    failed: bool,
    ready: bool,
    r#override: bool,
    overlap_secs: f64,
    outgoing_start_secs: f64,
    outgoing_end_secs: f64,
    incoming_start_secs: f64,
    incoming_play_at_secs: f64,
    reasons: Vec<String>,
    failure_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct TransitionOptionDto {
    style: String,
    label: String,
    available: bool,
    reason: Option<String>,
    score: Option<i32>,
    selected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct TransitionOptionsDto {
    next_title: Option<String>,
    override_style: Option<String>,
    current_style: Option<String>,
    options: Vec<TransitionOptionDto>,
    failure_reason: Option<String>,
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
    analysis_stage: Option<String>,
    analysis_progress: Option<f32>,
    analysis_source: String,
    bpm: Option<f64>,
    bpm_raw: Option<f64>,
    bpm_confidence: Option<f32>,
    musical_key: Option<String>,
    key_camelot: Option<String>,
    intro_energy: Option<f32>,
    outro_energy: Option<f32>,
    vocal_score: Option<f32>,
    rms_dbfs: Option<f32>,
    peak_dbfs: Option<f32>,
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
        let default_models_dir = std::env::temp_dir().join("party-player-models");
        let analysis_lanes = (0..ANALYSIS_LANE_COUNT)
            .map(|_| {
                AnalysisLane::new(Arc::new(Mutex::new(AnalysisEngine::new(
                    AnalysisOptions::new(default_models_dir.clone()),
                ))))
            })
            .collect();
        Self {
            party: Arc::new(Mutex::new(service)),
            innertube: Arc::new(Mutex::new(None)),
            soundcloud: Arc::new(Mutex::new(None)),
            audio: AudioPlayer::new(),
            guest_server: Arc::new(Mutex::new(None)),
            tunnel: Arc::new(TunnelManager::new(OpenTunnelProvider::new())),
            runtime: Arc::new(Mutex::new(RuntimeState::default())),
            controller: Arc::new(tokio::sync::Mutex::new(ControllerState::default())),
            active_seeks: Arc::new(AtomicU64::new(0)),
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
            waveform_generation: Arc::new(AtomicU64::new(0)),
            waveform_cancel: Arc::new(Mutex::new(None)),
            #[cfg(desktop)]
            media_controls: Arc::new(Mutex::new(None)),
            analysis_lanes: Arc::new(Mutex::new(analysis_lanes)),
            analysis_records: Arc::new(Mutex::new(HashMap::new())),
            analysis_meta_attempted: Arc::new(Mutex::new(HashSet::new())),
            analysis_local_done: Arc::new(Mutex::new(HashSet::new())),
            analysis_inflight: Arc::new(Mutex::new(HashMap::new())),
            analysis_errors: Arc::new(Mutex::new(HashMap::new())),
            analysis_retry: Arc::new(Mutex::new(HashMap::new())),
            analysis_store_dir: Arc::new(OnceLock::new()),
            analysis_notify: Arc::new(tokio::sync::Notify::new()),
            heavy_cpu: Arc::new(tokio::sync::Semaphore::new(ANALYSIS_LANE_COUNT)),
            lyrics: Arc::new(Mutex::new(LyricsClient::new())),
            settings: Arc::new(Mutex::new(AppSettings::default())),
            settings_path: Arc::new(OnceLock::new()),
            planned_mixes: Arc::new(Mutex::new(HashMap::new())),
            transition_override: Arc::new(Mutex::new(None)),
            history: Arc::new(Mutex::new(Vec::new())),
            history_path: Arc::new(OnceLock::new()),
            history_seq: Arc::new(AtomicU64::new(0)),
            session_seen_playbacks: Arc::new(Mutex::new(HashMap::new())),
            likes: Arc::new(Mutex::new(BTreeMap::new())),
            likes_path: Arc::new(OnceLock::new()),
            provider_health: Arc::new(Mutex::new(ProviderHealthState::default())),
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
        notify_analysis_candidates_changed(self, snapshot);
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

fn notify_analysis_candidates_changed(state: &AppState, snapshot: &PartySnapshot) {
    let current_key = snapshot
        .current_playback
        .as_ref()
        .map(|playback| track_key(&playback.provider, &playback.source_id));
    let pending_ids: Vec<String> = snapshot
        .pending_proposals
        .iter()
        .map(|proposal| proposal.proposal_id.as_str().to_owned())
        .collect();
    let signature = (current_key, pending_ids);
    let changed = match state.monitor.lock() {
        Ok(mut monitor) => {
            if monitor.last_analysis_candidates.as_ref() == Some(&signature) {
                false
            } else {
                monitor.last_analysis_candidates = Some(signature);
                true
            }
        }
        Err(_) => true,
    };
    if changed {
        state.analysis_notify.notify_one();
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
    provider_health: Arc<Mutex<ProviderHealthState>>,
    settings: Arc<Mutex<AppSettings>>,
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
    fn duration_filter(&self) -> Option<GuestSearchDurationFilter> {
        let settings = self.settings.lock().ok()?;
        Some(GuestSearchDurationFilter {
            enabled: settings.search_duration_filter_enabled,
            minutes: clamp_search_duration_filter_minutes(settings.search_duration_filter_minutes),
        })
    }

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
        let youtube_available = provider_slot_available(&self.provider_health, "youtube");
        let youtube_limit = (limit / 2).max(1);
        let soundcloud_limit = if youtube_available {
            youtube_limit
        } else {
            limit
        };
        let (youtube, soundcloud) = std::thread::scope(|scope| {
            let youtube = if youtube_available {
                Some(scope.spawn(|| self.youtube_page(query, cursor.yt.as_deref(), youtube_limit)))
            } else {
                None
            };
            let soundcloud =
                scope.spawn(|| self.soundcloud_page(query, cursor.sc.as_deref(), soundcloud_limit));
            let youtube = match youtube {
                Some(handle) => handle
                    .join()
                    .unwrap_or_else(|_| Err("YouTube search task failed".to_owned())),
                None => Ok(GuestSearchPage::default()),
            };
            (
                youtube,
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
        if !provider_slot_available(&self.provider_health, "youtube") {
            return Ok(Vec::new());
        }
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
            tracks.push((
                current.provider.clone(),
                current.source_id.clone(),
                current.title.clone(),
            ));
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
        style: plan.decision.style.as_key().to_owned(),
        attached: plan.attached,
        failed: plan.failed,
        ready: plan.attached || !plan.failed,
        r#override: transition_plan_uses_override(state, plan),
        overlap_secs: plan.decision.overlap_secs,
        outgoing_start_secs: plan.decision.outgoing_start_secs,
        outgoing_end_secs: plan.decision.outgoing_end_secs,
        incoming_start_secs: plan.decision.incoming_start_secs,
        incoming_play_at_secs: plan.decision.incoming_play_at_secs,
        reasons: plan.decision.reasons.clone(),
        failure_reason: plan.failure_reason.clone(),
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
            let progress = inflight.get(&key);
            let analysis_state = if progress.is_some() {
                "analyzing"
            } else if record.is_some() {
                "done"
            } else if errors.contains_key(&key) {
                "failed"
            } else {
                "pending"
            }
            .to_owned();
            let error = errors
                .get(&key)
                .cloned()
                .or_else(|| prefetch_failed.then_some("Audio prefetch failed".to_owned()));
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
                analysis_stage: progress.map(|progress| progress.stage.clone()),
                analysis_progress: progress.map(|progress| progress.progress),
                analysis_source: record
                    .map(|record| record.source.clone())
                    .unwrap_or_default(),
                bpm: record.and_then(|record| record.bpm),
                bpm_raw: record.and_then(|record| record.bpm_raw),
                bpm_confidence: record
                    .filter(|record| record.bpm.is_some())
                    .map(|record| record.bpm_confidence),
                musical_key: record.and_then(|record| record.key_name.clone()),
                key_camelot: record.and_then(|record| record.key_camelot.clone()),
                intro_energy: record.and_then(|record| record.intro_energy),
                outro_energy: record.and_then(|record| record.outro_energy),
                vocal_score: record.and_then(|record| record.vocal_score),
                rms_dbfs: record.and_then(|record| record.rms_dbfs),
                peak_dbfs: record.and_then(|record| record.peak_dbfs),
                style_tags: record
                    .map(|record| record.style_tags.clone())
                    .unwrap_or_default(),
                confidence: record.map_or(0.0, |record| record.confidence),
                error,
                transition: is_current_track.then(|| transition.clone()).flatten(),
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
        provider_health: Arc::clone(&state.provider_health),
        settings: Arc::clone(&state.settings),
    });
    let thumbnails: Arc<dyn GuestThumbnailProvider> = Arc::new(HostThumbnails {
        soundcloud: Arc::clone(&state.soundcloud),
        cache_dir: state
            .thumbnail_dir
            .get()
            .cloned()
            .unwrap_or_else(|| std::env::temp_dir().join("party-player-thumbnails")),
    });
    let lyrics: Arc<dyn GuestLyricsProvider> = Arc::new(HostLyrics {
        client: Arc::clone(&state.lyrics),
        cache_dir: lyrics_cache_dir(state),
        party: Arc::clone(&state.party),
        soundcloud: Arc::clone(&state.soundcloud),
    });
    let handle = GuestServer::start_with_services(
        Arc::clone(&state.party),
        GuestServerConfig::default(),
        Some(search),
        Some(thumbnails),
        Some(lyrics),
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

#[cfg(target_os = "android")]
fn cached_thumbnail_path_for(state: &AppState, provider: &str, source_id: &str) -> Option<PathBuf> {
    let provider = provider.trim().to_ascii_lowercase();
    let safe_id = source_id.trim().replace(':', "_");
    if safe_id.is_empty()
        || !safe_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return None;
    }
    let dir = state.thumbnail_dir.get()?;
    let path = dir.join(format!("{provider}-{safe_id}-v2.img"));
    fs::metadata(&path)
        .ok()
        .filter(|metadata| metadata.is_file() && metadata.len() > 0)
        .map(|_| path)
}

#[cfg(target_os = "android")]
fn android_media_state(state: &AppState) -> android_media::AndroidMediaState {
    let playback = playback_status(state);
    let snapshot = current_party_snapshot(state).ok();
    let current = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.current_playback.as_ref());
    let title = current
        .map(|playback| playback.title.as_str())
        .unwrap_or("Party Player");
    let artist = current.and_then(|playback| playback.display_name.as_deref());
    let artwork_path = current.and_then(|playback| {
        cached_thumbnail_path_for(state, &playback.provider, &playback.source_id)
    });
    let has_next = snapshot
        .as_ref()
        .is_some_and(|snapshot| !snapshot.pending_proposals.is_empty());
    let active = (playback.playing && !playback.paused) || playback.preparing;
    if active {
        android_media::AndroidMediaState::playing(title, artist, has_next)
            .with_artwork(artwork_path.as_deref())
    } else if current.is_some() && (playback.playing || playback.paused) {
        android_media::AndroidMediaState::paused(title, artist, has_next)
            .with_artwork(artwork_path.as_deref())
    } else {
        android_media::AndroidMediaState::stopped()
    }
}

fn cleanup_on_exit(state: &AppState) {
    if let Ok(mut runtime) = state.runtime.lock() {
        runtime.generation = runtime.generation.wrapping_add(1);
        runtime.active = false;
    }
    cancel_prefetch(state);
    cancel_active_download(state);
    cancel_active_analysis(state);
    state.audio.stop_immediate();
    #[cfg(target_os = "android")]
    android_media::stop();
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
// Persistent playback history
// ---------------------------------------------------------------------------------------------

fn load_likes_file(path: &Path) -> BTreeMap<String, Vec<String>> {
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, Vec<String>>>(&text).unwrap_or_default()
}

fn save_likes_file(path: &Path, likes: &BTreeMap<String, Vec<String>>) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| format!("create likes dir: {error}"))?;
    }
    let bytes =
        serde_json::to_vec_pretty(likes).map_err(|error| format!("encode likes: {error}"))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("likes.json");
    let temp_path = path.with_file_name(format!(
        ".{file_name}-{}-{}.part",
        std::process::id(),
        unix_nanos_now()
    ));
    fs::write(&temp_path, bytes).map_err(|error| format!("write likes: {error}"))?;
    if let Err(error) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!("rename likes: {error}"));
    }
    Ok(())
}

fn persist_likes(state: &AppState, likes: &BTreeMap<String, Vec<String>>) {
    let Some(path) = state.likes_path.get() else {
        return;
    };
    if let Err(error) = save_likes_file(path, likes) {
        eprintln!(
            "likes save failed: {}",
            truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
        );
    }
}

fn track_like_count(likes: &BTreeMap<String, Vec<String>>, provider: &str, source_id: &str) -> u32 {
    likes
        .get(&track_key(provider, source_id))
        .map_or(0, |likers| u32::try_from(likers.len()).unwrap_or(u32::MAX))
}

fn update_history_likes(
    records: &mut [TrackHistoryEntryDto],
    likes: &BTreeMap<String, Vec<String>>,
) -> bool {
    let mut changed = false;
    for record in records {
        let count = track_like_count(likes, &record.provider, &record.source_id);
        let liked = count > 0;
        if record.like_count != count || record.liked != liked {
            record.like_count = count;
            record.liked = liked;
            changed = true;
        }
    }
    changed
}

fn playback_outcome_str(outcome: &PlaybackOutcome) -> &'static str {
    match outcome {
        PlaybackOutcome::Playing => "playing",
        PlaybackOutcome::Completed => "completed",
        PlaybackOutcome::SkippedByVote => "skipped_by_vote",
        PlaybackOutcome::SkippedByHost => "skipped_by_host",
        PlaybackOutcome::Failed => "failed",
    }
}

/// Mirrors the party service's like table into persisted state and history entries, emitting a
/// history update whenever likes changed.
fn sync_likes_state(state: &AppState) -> bool {
    let party_likes = match state.party.lock() {
        Ok(party) => party.all_track_likes(),
        Err(_) => return false,
    };
    let changed = {
        let Ok(mut likes) = state.likes.lock() else {
            return false;
        };
        if *likes == party_likes {
            false
        } else {
            *likes = party_likes.clone();
            true
        }
    };
    if !changed {
        return false;
    }
    persist_likes(state, &party_likes);
    let changed_records = {
        let Ok(mut history) = state.history.lock() else {
            return true;
        };
        let history_changed = update_history_likes(&mut history, &party_likes);
        if history_changed {
            persist_history(state, &history);
        }
        if history_changed {
            Some(history.clone())
        } else {
            None
        }
    };
    if let Some(records) = changed_records {
        let history = history_snapshot_with_cache(state, &records);
        publish_history_if_changed(state, &history);
    }
    true
}

fn load_history_file(path: &Path) -> Vec<TrackHistoryEntryDto> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(mut entries) = serde_json::from_str::<Vec<TrackHistoryEntryDto>>(&text) else {
        return Vec::new();
    };
    entries.truncate(MAX_HISTORY_ENTRIES);
    entries
}

fn save_history_file(path: &Path, entries: &[TrackHistoryEntryDto]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| format!("create history dir: {error}"))?;
    }
    let capped = &entries[..entries.len().min(MAX_HISTORY_ENTRIES)];
    let bytes =
        serde_json::to_vec_pretty(capped).map_err(|error| format!("encode history: {error}"))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("history.json");
    let temp_path = path.with_file_name(format!(
        ".{file_name}-{}-{}.part",
        std::process::id(),
        unix_nanos_now()
    ));
    fs::write(&temp_path, bytes).map_err(|error| format!("write history: {error}"))?;
    if let Err(error) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!("rename history: {error}"));
    }
    Ok(())
}

fn unique_history_id(
    state: &AppState,
    played_at_secs: u64,
    playback_id: &str,
    existing: &[TrackHistoryEntryDto],
) -> String {
    loop {
        let counter = state.history_seq.fetch_add(1, Ordering::SeqCst);
        let candidate = format!("{played_at_secs}-{counter}-{playback_id}");
        if !existing.iter().any(|entry| entry.id == candidate) {
            return candidate;
        }
    }
}

fn persist_history(state: &AppState, records: &[TrackHistoryEntryDto]) {
    let Some(path) = state.history_path.get() else {
        return;
    };
    if let Err(error) = save_history_file(path, records) {
        eprintln!(
            "history save failed: {}",
            truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
        );
    }
}

fn history_snapshot_with_cache(
    state: &AppState,
    records: &[TrackHistoryEntryDto],
) -> Vec<TrackHistoryEntryDto> {
    records
        .iter()
        .map(|entry| {
            let mut dto = entry.clone();
            dto.cached = cached_audio_path(state, &entry.provider, &entry.source_id).is_some();
            dto
        })
        .collect()
}

/// Mirrors live party history entries (newest first) into persisted history, keeping entries from
/// previous app sessions, updating outcomes/skip details and like counters, and persisting when
/// anything changed.
fn sync_history_state(state: &AppState) -> Vec<TrackHistoryEntryDto> {
    let snapshot_history = current_party_snapshot(state)
        .map(|snapshot| snapshot.history)
        .unwrap_or_default();
    let likes = state
        .likes
        .lock()
        .map(|likes| likes.clone())
        .unwrap_or_default();
    let artists = state
        .party
        .lock()
        .map(|party| party.track_artists_snapshot())
        .unwrap_or_default();
    let mut changed = false;
    let records = {
        let Ok(mut seen) = state.session_seen_playbacks.lock() else {
            return Vec::new();
        };
        let Ok(mut history) = state.history.lock() else {
            return Vec::new();
        };
        let mut added = Vec::new();
        // Snapshot history is newest-first; walk oldest-to-newest so prepending preserves order.
        for entry in snapshot_history.iter().rev() {
            let playback_id = entry.playback_id.as_str().to_owned();
            let outcome = playback_outcome_str(&entry.outcome).to_owned();
            let skip_yes = entry.skip_yes;
            let skip_no = entry.skip_no;
            let skip_eligible = entry.skip_eligible;
            let artist = artists
                .get(&(entry.provider.clone(), entry.source_id.clone()))
                .cloned();
            let existing_index = seen
                .get(&playback_id)
                .and_then(|record_id| history.iter().position(|record| &record.id == record_id));
            if let Some(index) = existing_index {
                let record = &mut history[index];
                if record.artist.is_none() && artist.is_some() {
                    record.artist = artist;
                    changed = true;
                }
                if record.outcome != outcome {
                    record.outcome = outcome;
                    changed = true;
                }
                if record.skip_yes != skip_yes {
                    record.skip_yes = skip_yes;
                    changed = true;
                }
                if record.skip_no != skip_no {
                    record.skip_no = skip_no;
                    changed = true;
                }
                if record.skip_eligible != skip_eligible {
                    record.skip_eligible = skip_eligible;
                    changed = true;
                }
                continue;
            }
            let played_at_secs = unix_secs_now();
            let id = unique_history_id(state, played_at_secs, &playback_id, &history);
            let cached = cached_audio_path(state, &entry.provider, &entry.source_id).is_some();
            let like_count = track_like_count(&likes, &entry.provider, &entry.source_id);
            added.push(TrackHistoryEntryDto {
                id: id.clone(),
                played_at_secs,
                playback_id: playback_id.clone(),
                round: entry.round,
                participant: entry.participant.as_str().to_owned(),
                display_name: entry.display_name.clone(),
                title: entry.title.clone(),
                provider: entry.provider.clone(),
                source_id: entry.source_id.clone(),
                artist,
                cached,
                outcome,
                liked: like_count > 0,
                like_count,
                skip_yes,
                skip_no,
                skip_eligible,
            });
            seen.insert(playback_id, id);
        }
        if !added.is_empty() {
            added.reverse();
            added.extend(history.iter().cloned());
            added.truncate(MAX_HISTORY_ENTRIES);
            *history = added;
            changed = true;
        }
        if update_history_likes(&mut history, &likes) {
            changed = true;
        }
        history.clone()
    };
    if changed {
        persist_history(state, &records);
    }
    let result = history_snapshot_with_cache(state, &records);
    if changed {
        publish_history_if_changed(state, &result);
    }
    result
}

fn publish_history_if_changed(state: &AppState, history: &[TrackHistoryEntryDto]) {
    let should_emit = match state.monitor.lock() {
        Ok(mut monitor) => {
            if monitor.last_history.as_deref() == Some(history) {
                false
            } else {
                monitor.last_history = Some(history.to_vec());
                true
            }
        }
        Err(_) => true,
    };
    if should_emit {
        let payload = history.to_vec();
        state.emit_event("party://history", &payload);
    }
}

// ---------------------------------------------------------------------------------------------
// Provider health / circuit breaker
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProviderFailureKind {
    Forbidden403,
    Network,
    Unavailable,
    Other,
}

fn truncate_error_detail(error: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let cleaned: String = error
        .chars()
        .map(|character| {
            if character == '\n' || character == '\r' {
                ' '
            } else {
                character
            }
        })
        .collect();
    if cleaned.chars().count() <= max_chars {
        cleaned
    } else {
        let mut truncated: String = cleaned.chars().take(max_chars - 1).collect();
        truncated.push('…');
        truncated
    }
}

fn classify_provider_failure(error: &str) -> ProviderFailureKind {
    let lower = error.to_ascii_lowercase();
    if lower.contains("403")
        || lower.contains("http status: 403")
        || lower.contains("forbidden")
        || lower.contains("across all candidates")
    {
        ProviderFailureKind::Forbidden403
    } else if lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("transport")
        || lower.contains("connection")
        || lower.contains("connect")
        || lower.contains("network")
        || lower.contains("dns")
        || lower.contains("io error")
        || lower.contains("i/o error")
        || lower.contains("reset")
        || lower.contains("broken pipe")
        || lower.contains("stream failed")
    {
        ProviderFailureKind::Network
    } else if lower.contains("unavailable")
        || lower.contains("not available")
        || lower.contains("no playable")
        || lower.contains("private")
        || lower.contains("removed")
        || lower.contains("not found")
        || lower.contains("invalid")
        || lower.contains("unsupported")
        || lower.contains("no audio")
    {
        ProviderFailureKind::Unavailable
    } else {
        ProviderFailureKind::Other
    }
}

fn friendly_playback_failure_message(provider: &str, title: &str, error: &str) -> String {
    let provider_key = provider.trim().to_ascii_lowercase();
    if provider_key == "youtube" {
        let lower = error.to_ascii_lowercase();
        if lower.contains("temporarily unavailable") || lower.contains("provider unavailable") {
            return format!(
                "Couldn't play \"{title}\" — YouTube is temporarily unavailable. Skipped to the next track; try SoundCloud or another track."
            );
        }
        match classify_provider_failure(error) {
            ProviderFailureKind::Forbidden403 => format!(
                "Couldn't play \"{title}\" — YouTube refused this track (403). Skipped to the next track; try SoundCloud or another track."
            ),
            ProviderFailureKind::Network => format!(
                "Couldn't play \"{title}\" — YouTube timed out or the connection dropped. Skipped to the next track; try SoundCloud or another track."
            ),
            ProviderFailureKind::Unavailable => format!(
                "Couldn't play \"{title}\" — this YouTube track isn't available. Skipped to the next track; try SoundCloud or another track."
            ),
            ProviderFailureKind::Other => format!(
                "Couldn't play \"{title}\" — YouTube couldn't play this track. Skipped to the next track; try SoundCloud or another track."
            ),
        }
    } else {
        format!("Couldn't play \"{title}\" — skipped to the next track.")
    }
}

fn provider_health_snapshot(state: &AppState) -> ProviderHealthDto {
    let now = unix_secs_now();
    let mut recovered_soundcloud = false;
    let dto = {
        let mut health = lock_provider_health(state);
        if !health.soundcloud.available
            && health
                .soundcloud
                .retry_at_secs
                .is_some_and(|retry| now >= retry)
        {
            health.soundcloud.recover();
            recovered_soundcloud = true;
        }
        health.dto()
    };
    if recovered_soundcloud {
        state.emit_event("party://providers", &dto);
    }
    dto
}

fn provider_unavailable_message(state: &AppState, provider: &str) -> Option<String> {
    let health = lock_provider_health(state);
    let status = match provider {
        "youtube" => &health.youtube,
        "soundcloud" => &health.soundcloud,
        _ => return None,
    };
    if status.available {
        return None;
    }
    let display = match provider {
        "youtube" => "YouTube",
        "soundcloud" => "SoundCloud",
        other => other,
    };
    Some(match status.reason.as_deref() {
        Some("HTTP 403") => format!("{display} is temporarily unavailable (403)"),
        Some(reason) if !reason.is_empty() => {
            format!("{display} is temporarily unavailable ({reason})")
        }
        _ => format!("{display} is temporarily unavailable"),
    })
}

fn record_provider_failure(state: &AppState, provider: &str, _source_id: &str, error: &str) {
    let provider_key = provider.trim().to_ascii_lowercase();
    let kind = classify_provider_failure(error);
    let now = unix_secs_now();
    let mut emit = None;
    let mut notice = None;
    {
        let mut health = lock_provider_health(state);
        match provider_key.as_str() {
            "youtube" => {
                if health.youtube.available {
                    match kind {
                        ProviderFailureKind::Forbidden403 => {
                            health.youtube.consecutive_failures =
                                health.youtube.consecutive_failures.saturating_add(1);
                            health.youtube.trip("HTTP 403", now);
                            emit = Some(health.dto());
                            notice = Some(
                                "YouTube is temporarily unavailable (403). Using SoundCloud for now — retrying automatically."
                                    .to_owned(),
                            );
                        }
                        ProviderFailureKind::Network => {
                            health.youtube.consecutive_failures =
                                health.youtube.consecutive_failures.saturating_add(1);
                            if health.youtube.consecutive_failures >= YOUTUBE_FAILURE_THRESHOLD {
                                health.youtube.trip("Network error", now);
                                emit = Some(health.dto());
                                notice = Some(
                                    "YouTube is temporarily unavailable. Using SoundCloud for now — retrying automatically."
                                        .to_owned(),
                                );
                            }
                        }
                        ProviderFailureKind::Unavailable | ProviderFailureKind::Other => {}
                    }
                }
            }
            "soundcloud"
                if health.soundcloud.available
                    && !matches!(
                        kind,
                        ProviderFailureKind::Other | ProviderFailureKind::Unavailable
                    ) =>
            {
                health.soundcloud.consecutive_failures =
                    health.soundcloud.consecutive_failures.saturating_add(1);
                if health.soundcloud.consecutive_failures >= SOUNDCLOUD_FAILURE_THRESHOLD {
                    health.soundcloud.trip("Network error", now);
                    emit = Some(health.dto());
                }
            }
            _ => {}
        }
    }
    if let Some(dto) = emit {
        state.emit_event("party://providers", &dto);
    }
    if let Some(message) = notice {
        state.emit_notice("info", message);
    }
}

fn record_provider_success(state: &AppState, provider: &str) {
    let provider_key = provider.trim().to_ascii_lowercase();
    let changed_dto = {
        let mut health = lock_provider_health(state);
        let mut changed = false;
        match provider_key.as_str() {
            "youtube" => {
                if health.youtube.available && health.youtube.consecutive_failures != 0 {
                    health.youtube.consecutive_failures = 0;
                    changed = true;
                }
            }
            "soundcloud" => {
                if !health.soundcloud.available {
                    health.soundcloud.recover();
                    changed = true;
                } else if health.soundcloud.consecutive_failures != 0 {
                    health.soundcloud.consecutive_failures = 0;
                    changed = true;
                }
            }
            _ => {}
        }
        changed.then(|| health.dto())
    };
    if let Some(dto) = changed_dto {
        state.emit_event("party://providers", &dto);
    }
}

fn should_emit_track_failure_notice(state: &AppState, provider: &str, source_id: &str) -> bool {
    let now = unix_secs_now();
    let key = (
        provider.trim().to_ascii_lowercase(),
        source_id.trim().to_owned(),
    );
    let mut health = lock_provider_health(state);
    if let Some(last) = health.failure_notices.get(&key)
        && now.saturating_sub(*last) < TRACK_FAILURE_NOTICE_COOLDOWN_SECS
    {
        return false;
    }
    health.failure_notices.insert(key, now);
    if health.failure_notices.len() > 256 {
        health
            .failure_notices
            .retain(|_, last| now.saturating_sub(*last) < TRACK_FAILURE_NOTICE_COOLDOWN_SECS);
    }
    true
}

fn emit_playback_failure_notice(
    state: &AppState,
    provider: &str,
    source_id: &str,
    title: &str,
    error: &str,
) {
    if !should_emit_track_failure_notice(state, provider, source_id) {
        return;
    }
    let message = friendly_playback_failure_message(provider, title, error);
    state.emit_notice("error", message);
}

async fn run_youtube_probe(state: &AppState) -> bool {
    {
        let mut health = lock_provider_health(state);
        if health.youtube.available || health.probe_in_flight {
            return false;
        }
        health.probe_in_flight = true;
    }
    let slot = Arc::clone(&state.innertube);
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let provider = innertube_from_slot(&slot)?;
        provider
            .probe_youtube_access()
            .map_err(|error| error.to_string())
    })
    .await
    .unwrap_or_else(|error| Err(format!("probe task failed: {error}")));
    let now = unix_secs_now();
    let mut emit_dto = None;
    let mut recovered = false;
    let mut bounded_error = None;
    {
        let mut health = lock_provider_health(state);
        health.probe_in_flight = false;
        match result {
            Ok(true) => {
                recovered = !health.youtube.available;
                let changed = !health.youtube.available
                    || health.youtube.reason.is_some()
                    || health.youtube.retry_at_secs.is_some()
                    || health.youtube.consecutive_failures != 0
                    || health.youtube.backoff_secs != PROVIDER_RETRY_BASE_SECS;
                health.youtube.recover();
                if changed {
                    emit_dto = Some(health.dto());
                }
            }
            Ok(false) => {
                health.youtube.register_failed_probe(now);
                emit_dto = Some(health.dto());
            }
            Err(error) => {
                bounded_error = Some(truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS));
                health.youtube.register_failed_probe(now);
                emit_dto = Some(health.dto());
            }
        }
    }
    if let Some(detail) = bounded_error {
        eprintln!("YouTube provider probe failed: {detail}");
    }
    if recovered {
        if let Ok(mut prefetch) = state.prefetch.lock() {
            prefetch
                .failed
                .retain(|(provider, _)| provider != "youtube");
        }
        state.prefetch_notify.notify_waiters();
        state.emit_notice("info", "YouTube is available again.");
    }
    if let Some(dto) = emit_dto {
        state.emit_event("party://providers", &dto);
    }
    true
}

async fn provider_probe_loop(state: AppState) {
    loop {
        tokio::time::sleep(PROVIDER_PROBE_INTERVAL).await;
        let now = unix_secs_now();
        let soundcloud_recovered = {
            let mut health = lock_provider_health(&state);
            if !health.soundcloud.available
                && health
                    .soundcloud
                    .retry_at_secs
                    .is_some_and(|retry| now >= retry)
            {
                health.soundcloud.recover();
                Some(health.dto())
            } else {
                None
            }
        };
        if let Some(dto) = soundcloud_recovered {
            state.emit_event("party://providers", &dto);
        }
        let youtube_due = {
            let health = lock_provider_health(&state);
            !health.youtube.available
                && !health.probe_in_flight
                && health
                    .youtube
                    .retry_at_secs
                    .is_some_and(|retry| now >= retry)
        };
        if youtube_due {
            let _ = run_youtube_probe(&state).await;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Automatic playback controller
// ---------------------------------------------------------------------------------------------

const MAX_AUDIO_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

const WAVEFORM_SIDECAR_VERSION: u32 = 4;
const WAVEFORM_BINS: usize = 128;
#[cfg(target_os = "android")]
const WAVEFORM_TASK_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(not(target_os = "android"))]
const WAVEFORM_TASK_TIMEOUT: Duration = Duration::from_secs(45);
const WAVEFORM_TIMEOUT_ERROR: &str = "waveform analysis timed out";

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

/// Approximate waveform from the persisted analysis energy curve (2 Hz), used when audio
/// decoding fails or is cancelled/too slow, so the UI still gets a usable shape.
fn waveform_from_analysis_energy_curve(
    audio_path: &std::path::Path,
    bins: usize,
    duration_hint_secs: Option<f64>,
) -> Option<party_audio::WaveformAnalysis> {
    let sidecar = party_analysis::sidecar_path(audio_path);
    let text = fs::read_to_string(sidecar).ok()?;
    let analysis: TrackAnalysisData = serde_json::from_str(&text).ok()?;
    let curve: Vec<f32> = analysis
        .energy_curve
        .into_iter()
        .filter(|value| value.is_finite() && *value >= 0.0)
        .collect();
    if curve.is_empty() {
        return None;
    }
    let max = curve.iter().copied().fold(0.0_f32, f32::max);
    if max <= 1.0e-6 {
        return None;
    }
    let mut peaks = vec![0.0_f32; bins];
    if curve.len() == 1 {
        let value = (curve[0] / max).clamp(0.0, 1.0).sqrt().clamp(0.08, 1.0);
        peaks.fill(value);
    } else {
        let last = curve.len() - 1;
        for (index, slot) in peaks.iter_mut().enumerate() {
            let position = index as f64 * last as f64 / (bins.saturating_sub(1).max(1)) as f64;
            let low = position.floor() as usize;
            let high = (low + 1).min(last);
            let fraction = (position - low as f64) as f32;
            let value = curve[low] + (curve[high] - curve[low]) * fraction;
            *slot = (value / max).clamp(0.0, 1.0).sqrt().clamp(0.08, 1.0);
        }
    }
    let duration = duration_hint_secs
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .or_else(|| {
            (analysis.duration_secs.is_finite() && analysis.duration_secs > 0.0)
                .then_some(analysis.duration_secs)
        })
        .unwrap_or(curve.len() as f64 / 2.0);
    Some(party_audio::WaveformAnalysis {
        peaks,
        duration_secs: duration,
    })
}

fn load_or_compute_waveform(
    audio_path: &std::path::Path,
    duration_hint_secs: Option<f64>,
    cancel: Option<&AtomicBool>,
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
    let computed = party_audio::analyze_waveform_with_duration_cancellable(
        audio_path,
        WAVEFORM_BINS,
        duration_hint_secs,
        cancel,
    );
    let analysis = match computed {
        Ok(analysis) if valid_waveform_peaks(&analysis.peaks) => analysis,
        Ok(analysis) => waveform_from_analysis_energy_curve(
            audio_path,
            WAVEFORM_BINS,
            duration_hint_secs.or(Some(analysis.duration_secs)),
        )
        .unwrap_or(analysis),
        Err(error) => {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(error.to_string());
            }
            waveform_from_analysis_energy_curve(audio_path, WAVEFORM_BINS, duration_hint_secs)
                .ok_or_else(|| error.to_string())?
        }
    };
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

fn cancel_active_waveform(state: &AppState) {
    if let Ok(mut guard) = state.waveform_cancel.lock()
        && let Some(cancel) = guard.take()
    {
        cancel.store(true, Ordering::SeqCst);
    }
}

fn next_waveform_generation(state: &AppState) -> u64 {
    cancel_active_waveform(state);
    state
        .waveform_generation
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1)
}

fn waveform_generation_is_current(state: &AppState, generation: u64) -> bool {
    state.waveform_generation.load(Ordering::SeqCst) == generation
}

fn mark_waveform_unavailable(
    state: &AppState,
    playback_id: &str,
    generation: u64,
    error: impl Into<String>,
    duration_secs: Option<f64>,
) -> Option<WaveformDto> {
    let mut waveform = state.waveform.lock().ok()?;
    if waveform.playback_id.as_deref() != Some(playback_id)
        || !waveform_generation_is_current(state, generation)
    {
        return None;
    }
    waveform.peaks.clear();
    waveform.ready = false;
    waveform.duration_secs = duration_secs;
    waveform.status = "unavailable".to_owned();
    waveform.error = Some(error.into());
    Some(waveform_dto(&waveform))
}

fn reset_waveform(state: &AppState, playback_id: &str) {
    if let Ok(mut waveform) = state.waveform.lock() {
        next_waveform_generation(state);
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

const STREAM_PREBUFFER_BYTES: u64 = 64 * 1024;
const STREAM_PREBUFFER_TIMEOUT: Duration = Duration::from_secs(30);
/// Bound on catalogue metadata lookups (ReccoBeats has its own short HTTP timeout).
const ANALYSIS_META_TIMEOUT: Duration = Duration::from_secs(30);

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
    gain: f32,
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
            .play_stream_with_fades_and_duration_gain(stream, 1.5, 2.0, duration_hint, gain)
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
    gain: f32,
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
            audio.play_file_with_fades_duration_from_gain(
                &play_path,
                start_secs,
                0.5,
                2.0,
                duration_hint,
                gain,
            )
        } else {
            audio.play_file_with_fades_and_duration_gain(&play_path, 1.5, 2.0, duration_hint, gain)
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
    let generation = {
        let Ok(mut waveform) = state.waveform.lock() else {
            return;
        };
        // Another track reset the waveform state after our current-playback check.
        if waveform.playback_id.as_deref() != Some(playback_id) {
            return;
        }
        let generation = next_waveform_generation(state);
        waveform.path = Some(path.display().to_string());
        waveform.status = "loading".to_owned();
        waveform.error = None;
        waveform.ready = false;
        waveform.duration_secs = None;
        generation
    };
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
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let Ok(mut active_cancel) = state.waveform_cancel.lock() else {
            return;
        };
        if let Some(previous) = active_cancel.take() {
            previous.store(true, Ordering::SeqCst);
        }
        *active_cancel = Some(Arc::clone(&cancel));
    }
    let waveform_state = state.clone();
    let compute_state = waveform_state.clone();
    let waveform_path = path.to_path_buf();
    let waveform_status_path = waveform_path.clone();
    let waveform_playback_id = playback_id.to_owned();
    let fallback_duration =
        duration_hint_secs.filter(|seconds| seconds.is_finite() && *seconds > 0.0);
    // The timeout budget covers the whole waveform task from spawn; waveform decoding never waits
    // behind analysis permits.
    let started_at = std::time::Instant::now();
    let task_cancel = Arc::clone(&cancel);
    tauri::async_runtime::spawn(async move {
        if !waveform_generation_is_current(&compute_state, generation) {
            task_cancel.store(true, Ordering::SeqCst);
            return;
        }
        let block_cancel = Arc::clone(&task_cancel);
        let mut join = Box::pin(tauri::async_runtime::spawn_blocking(move || {
            // Skip queued work for a track that was already skipped before decoding starts.
            if !waveform_generation_is_current(&compute_state, generation) {
                return None;
            }
            Some(load_or_compute_waveform(
                &waveform_path,
                duration_hint_secs,
                Some(block_cancel.as_ref()),
            ))
        }));
        let remaining = WAVEFORM_TASK_TIMEOUT.saturating_sub(started_at.elapsed());
        let mut emitted_dto: Option<WaveformDto> = None;
        match tokio::time::timeout(remaining, &mut join).await {
            Ok(Ok(Some(Ok(analysis)))) => {
                let duration = (analysis.duration_secs.is_finite() && analysis.duration_secs > 0.0)
                    .then_some(analysis.duration_secs);
                let peaks_ready = valid_waveform_peaks(&analysis.peaks);
                if let Ok(mut waveform) = waveform_state.waveform.lock()
                    && waveform.playback_id.as_deref() == Some(waveform_playback_id.as_str())
                    && waveform_generation_is_current(&waveform_state, generation)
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
                if let Some(duration) = duration
                    && waveform_generation_is_current(&waveform_state, generation)
                {
                    waveform_state
                        .audio
                        .set_duration_hint_if_missing(&waveform_status_path, duration);
                }
            }
            Ok(Ok(Some(Err(error)))) => {
                eprintln!("waveform analysis failed for playback {waveform_playback_id}: {error}");
                emitted_dto = mark_waveform_unavailable(
                    &waveform_state,
                    &waveform_playback_id,
                    generation,
                    error,
                    None,
                );
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => {
                let message = format!("waveform task failed: {error}");
                eprintln!(
                    "waveform analysis failed for playback {waveform_playback_id}: {message}"
                );
                emitted_dto = mark_waveform_unavailable(
                    &waveform_state,
                    &waveform_playback_id,
                    generation,
                    message,
                    None,
                );
            }
            Err(_) => {
                task_cancel.store(true, Ordering::SeqCst);
                eprintln!(
                    "waveform analysis timed out after {}s for playback {waveform_playback_id}",
                    WAVEFORM_TASK_TIMEOUT.as_secs()
                );
                emitted_dto = mark_waveform_unavailable(
                    &waveform_state,
                    &waveform_playback_id,
                    generation,
                    WAVEFORM_TIMEOUT_ERROR,
                    fallback_duration,
                );
                // The timed-out blocking decode is left to finish in the background: its late
                // result is never awaited here, so it cannot overwrite the state above, and any
                // queued stale work exits before decoding because the generation changed.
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

fn clear_waveform_for(state: &AppState, playback_id: &str) {
    let dto = {
        let Ok(mut waveform) = state.waveform.lock() else {
            return;
        };
        if waveform.playback_id.is_some() && waveform.playback_id.as_deref() != Some(playback_id) {
            return;
        }
        next_waveform_generation(state);
        *waveform = WaveformState::default();
        waveform_dto(&waveform)
    };
    state.emit_event("party://waveform", &dto);
}

async fn fail_playback_and_skip(
    state: &AppState,
    playback_id: &str,
    title: &str,
    provider: &str,
    source_id: &str,
    error: &str,
) {
    clear_loading_for(state, playback_id);
    let current = playback_is_current(state, playback_id);
    if current {
        state.audio.stop_immediate();
    }
    {
        let mut controller = state.controller.lock().await;
        let owns_controller = controller.active_playback_id.as_deref() == Some(playback_id)
            || controller.handled_playback_id.as_deref() == Some(playback_id)
            || current;
        if owns_controller {
            controller.busy = false;
            if controller.active_playback_id.as_deref() == Some(playback_id) {
                controller.active_playback_id = None;
            }
            if controller.handled_playback_id.as_deref() == Some(playback_id) {
                controller.handled_playback_id = None;
            }
        }
    }
    record_provider_failure(state, provider, source_id, error);
    if current && runtime_active(state) && playback_is_current(state, playback_id) {
        emit_playback_failure_notice(state, provider, source_id, title, error);
        clear_waveform_for(state, playback_id);
        if let Err(error) = fail_and_advance_party(state, playback_id) {
            eprintln!(
                "auto-advance after failure failed: {}",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
            );
        }
    }
}

async fn handle_stream_download_failure(
    state: &AppState,
    playback_id: &str,
    title: &str,
    provider: &str,
    source_id: &str,
    error: &str,
) {
    eprintln!(
        "audio stream download failed for playback {playback_id} ({title:?}): {}",
        truncate_error_detail(error, ERROR_DETAIL_MAX_CHARS)
    );
    if !playback_is_current(state, playback_id) {
        return;
    }
    fail_playback_and_skip(state, playback_id, title, provider, source_id, error).await;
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
    if playback.provider == "youtube"
        && !cached_audio_usable(state, "youtube", &playback.source_id)
        && !provider_available(state, "youtube")
    {
        return Err(provider_unavailable_message(state, "youtube")
            .unwrap_or_else(|| "YouTube is temporarily unavailable".to_owned()));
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
            let playback_gain =
                track_playback_gain_for(state, &playback.provider, &playback.source_id);
            return play_complete_file(
                state,
                path,
                start_secs,
                duration_hint,
                &playback_id,
                &cancel,
                playback_gain,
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
            let stream_gain =
                track_playback_gain_for(state, &playback.provider, &playback.source_id);
            let stream_result = try_play_stream(
                state,
                growing,
                temp_path.clone(),
                extension,
                duration_hint,
                &cancel,
                stream_gain,
            )
            .await;
            if let Err(error) = stream_result {
                job_cancel.store(true, Ordering::SeqCst);
                eprintln!(
                    "progressive playback unavailable for playback {playback_id} (provider={provider_name}, source_id={source_id}): {}; falling back to complete download",
                    truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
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
                let finish_provider = provider_name.clone();
                let finish_source = source_id.clone();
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
                                &finish_provider,
                                &finish_source,
                                &error,
                            )
                            .await;
                        }
                        Err(error) => {
                            handle_stream_download_failure(
                                &finish_state,
                                &finish_id,
                                &finish_title,
                                &finish_provider,
                                &finish_source,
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
                "progressive preparation failed for playback {playback_id} (provider={provider_name}, source_id={source_id}): {}; falling back to complete download",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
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
    let playback_gain = track_playback_gain_for(state, &playback.provider, &playback.source_id);
    play_complete_file(
        state,
        path,
        start_secs,
        duration_hint,
        &playback_id,
        &cancel,
        playback_gain,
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
    clear_transition_override(state);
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

/// Advances after a playback failure without crediting it as completed.
fn fail_and_advance_party(
    state: &AppState,
    failed_playback_id: &str,
) -> Result<PartySnapshot, String> {
    remove_auto_dj_plan(state, failed_playback_id);
    clear_transition_override(state);
    let snapshot = {
        let mut party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned".to_owned())?;
        let playback_id = PlaybackId::new(failed_playback_id);
        let _ = party.mark_playback_failed(&playback_id);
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
    clear_transition_override(state);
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
            eprintln!(
                "auto-play failed for playback {id} (provider={provider}, source_id={source_id}, title={title:?}): {}",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
            );
            fail_playback_and_skip(&state, &id, &title, &provider, &source_id, &error).await;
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
        // Prioritize the current track's initial audio preparation; once it is playing (or
        // paused) — or when nothing is playing yet — prefetch follows the pending queue round by
        // round across all future rounds.
        if state
            .loading
            .lock()
            .map(|loading| loading.playback_id.is_some())
            .unwrap_or(false)
        {
            continue;
        }
        let current_source = snapshot
            .current_playback
            .as_ref()
            .map(|playback| (playback.provider.as_str(), playback.source_id.as_str()));
        let youtube_available = provider_available(&state, "youtube");
        let mut candidate = None;
        for proposal in &snapshot.pending_proposals {
            if proposal.provider != "youtube" && proposal.provider != "soundcloud" {
                continue;
            }
            if proposal.provider == "youtube" && !youtube_available {
                continue;
            }
            if current_source == Some((proposal.provider.as_str(), proposal.source_id.as_str())) {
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
            Ok(Ok(_)) => {
                record_provider_success(&state, &key.0);
                false
            }
            Ok(Err(ResolveFailure::Failed(error))) => {
                eprintln!(
                    "prefetch failed (provider={}, source_id={}): {}",
                    key.0,
                    key.1,
                    truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
                );
                record_provider_failure(&state, &key.0, &key.1, &error);
                true
            }
            Err(error) => {
                let error = format!("prefetch task failed: {error}");
                eprintln!(
                    "prefetch failed (provider={}, source_id={}): {}",
                    key.0,
                    key.1,
                    truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
                );
                record_provider_failure(&state, &key.0, &key.1, &error);
                true
            }
            _ => false,
        };
        let mark_failed = failed && !(key.0 == "youtube" && !provider_available(&state, "youtube"));
        if let Ok(mut prefetch) = state.prefetch.lock() {
            if prefetch.in_flight.as_ref() == Some(&key) {
                prefetch.in_flight = None;
                prefetch.bytes = 0;
                prefetch.progress = None;
            }
            if mark_failed && !prefetch.failed.contains(&key) {
                if prefetch.failed.len() >= 32 {
                    prefetch.failed.remove(0);
                }
                prefetch.failed.push(key);
            }
        }
        state.prefetch_notify.notify_waiters();
        state.analysis_notify.notify_one();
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

const MAX_ANALYSIS_STORE_COMPONENT_CHARS: usize = 96;

fn sanitize_analysis_store_component(value: &str) -> String {
    let mapped: String = value
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if mapped.is_empty() {
        return "unknown".to_owned();
    }
    if mapped.len() <= MAX_ANALYSIS_STORE_COMPONENT_CHARS {
        return mapped;
    }
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in mapped.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let prefix: String = mapped
        .chars()
        .take(MAX_ANALYSIS_STORE_COMPONENT_CHARS - 17)
        .collect();
    format!("{prefix}-{hash:016x}")
}

fn analysis_store_sidecar_path(store_dir: &Path, provider: &str, source_id: &str) -> PathBuf {
    let provider = sanitize_analysis_store_component(&provider.trim().to_ascii_lowercase());
    let source = sanitize_analysis_store_component(source_id);
    store_dir.join(format!("{provider}-{source}.analysis.v1"))
}

fn analysis_store_dir(state: &AppState) -> PathBuf {
    state
        .analysis_store_dir
        .get()
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().join("party-player-analysis"))
}

fn ensure_analysis_store_mirror(
    state: &AppState,
    provider: &str,
    source_id: &str,
    data: &TrackAnalysisData,
) {
    let dir = analysis_store_dir(state);
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let sidecar = analysis_store_sidecar_path(&dir, provider, source_id);
    if AnalysisEngine::read_valid_sidecar_file(&sidecar, data.file_size).is_some() {
        return;
    }
    let Ok(text) = serde_json::to_string(data) else {
        return;
    };
    let temp = sidecar.with_extension(format!("part-{}-{}", std::process::id(), unix_nanos_now()));
    if fs::write(&temp, text).is_err() {
        let _ = fs::remove_file(&temp);
        return;
    }
    if fs::rename(&temp, &sidecar).is_err() {
        let _ = fs::remove_file(&temp);
    }
}

/// Computes a conservative loudness-matching linear gain for a track from its analysis record.
///
/// Targets `-16 dBFS` RMS with at most ±6 dB of correction, never exceeds the peak headroom
/// below `-1.5 dBFS`, and clamps the final gain to `0.5..=1.5`.
fn track_playback_gain(record: Option<&TrackAnalysisData>) -> f32 {
    let Some(record) = record else {
        return 1.0;
    };
    let Some(rms_dbfs) = record.rms_dbfs.filter(|value| value.is_finite()) else {
        return 1.0;
    };
    let gain_db = (-16.0 - rms_dbfs).clamp(-6.0, 6.0);
    let mut gain = 10_f32.powf(gain_db / 20.0);
    if let Some(peak_dbfs) = record.peak_dbfs.filter(|value| value.is_finite()) {
        let peak_headroom_gain = 10_f32.powf((-1.5 - peak_dbfs) / 20.0);
        gain = gain.min(peak_headroom_gain);
    }
    gain.clamp(0.5, 1.5)
}

fn track_playback_gain_for(state: &AppState, provider: &str, source_id: &str) -> f32 {
    let key = track_key(provider, source_id);
    match state.analysis_records.lock() {
        Ok(records) => track_playback_gain(records.get(&key)),
        Err(_) => 1.0,
    }
}

fn lock_analysis_lanes(state: &AppState) -> std::sync::MutexGuard<'_, Vec<AnalysisLane>> {
    state
        .analysis_lanes
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn analysis_lane_engines(state: &AppState) -> Vec<Arc<Mutex<AnalysisEngine>>> {
    lock_analysis_lanes(state)
        .iter()
        .map(|lane| Arc::clone(&lane.engine))
        .collect()
}

fn lock_analysis_engine(
    engine: &Arc<Mutex<AnalysisEngine>>,
) -> std::sync::MutexGuard<'_, AnalysisEngine> {
    engine
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn configure_analysis_engines(state: &AppState, models_dir: &Path) {
    for lane_engine in analysis_lane_engines(state) {
        let mut engine = lock_analysis_engine(&lane_engine);
        engine.set_models_dir(models_dir);
    }
}

fn configure_analysis_reccobeats(state: &AppState, enabled: bool) {
    for lane_engine in analysis_lane_engines(state) {
        let mut engine = lock_analysis_engine(&lane_engine);
        engine.set_reccobeats_enabled(enabled);
    }
}

fn try_update_analysis_reccobeats(state: &AppState, enabled: bool) {
    for lane_engine in analysis_lane_engines(state) {
        match lane_engine.try_lock() {
            Ok(mut engine) => engine.set_reccobeats_enabled(enabled),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                let mut engine = poisoned.into_inner();
                engine.set_reccobeats_enabled(enabled);
            }
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
    }
}

fn try_begin_analysis_lane(
    state: &AppState,
    lane_index: usize,
    key: Option<String>,
    timeout: Duration,
    cancel: Arc<AtomicBool>,
) -> bool {
    let mut lanes = lock_analysis_lanes(state);
    let Some(lane) = lanes.get_mut(lane_index) else {
        return false;
    };
    if lane.worker.busy {
        return false;
    }
    lane.worker.busy = true;
    lane.worker.cancel = Some(cancel);
    lane.worker.key = key;
    lane.worker.started_at = Some(std::time::Instant::now());
    lane.worker.timeout = Some(timeout);
    lane.worker.timed_out = false;
    true
}

/// Releases a lane slot once its blocking work has really returned. Returns whether the job was
/// timed out by the watchdog so the caller can force a clean timeout error.
fn finish_analysis_lane(state: &AppState, lane_index: usize, cancel: &Arc<AtomicBool>) -> bool {
    let mut lanes = lock_analysis_lanes(state);
    let Some(lane) = lanes.get_mut(lane_index) else {
        return false;
    };
    let current = lane
        .worker
        .cancel
        .as_ref()
        .is_some_and(|active| Arc::ptr_eq(active, cancel));
    if !current {
        return false;
    }
    let timed_out = lane.worker.timed_out;
    lane.worker = AnalysisWorkerState::default();
    timed_out
}

fn analysis_running_keys(state: &AppState) -> HashSet<String> {
    lock_analysis_lanes(state)
        .iter()
        .filter(|lane| lane.worker.busy)
        .filter_map(|lane| lane.worker.key.clone())
        .collect()
}

fn cancel_active_analysis(state: &AppState) {
    let lanes = lock_analysis_lanes(state);
    for lane in lanes.iter() {
        if let Some(cancel) = lane.worker.cancel.as_ref() {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}

fn push_analysis_candidate(
    candidates: &mut Vec<AnalysisCandidate>,
    seen: &mut HashSet<String>,
    provider: &str,
    source_id: &str,
    title: &str,
) {
    if provider.is_empty() || source_id.is_empty() {
        return;
    }
    let key = track_key(provider, source_id);
    if seen.insert(key) {
        candidates.push(AnalysisCandidate {
            provider: provider.to_owned(),
            source_id: source_id.to_owned(),
            title: title.to_owned(),
        });
    }
}

/// Builds the analysis scheduling order from a snapshot:
/// 1. current playback;
/// 2. pending proposals in the active round, in ranked order;
/// 3. new additions in other rounds (newest submission first);
/// 4. remaining pending proposals in round/ranked order.
fn analysis_candidate_order(snapshot: &PartySnapshot) -> Vec<AnalysisCandidate> {
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    if let Some(current) = snapshot.current_playback.as_ref() {
        push_analysis_candidate(
            &mut candidates,
            &mut seen,
            &current.provider,
            &current.source_id,
            &current.title,
        );
    }
    let active_round = snapshot
        .current_round
        .as_ref()
        .map(|round| round.number)
        .or_else(|| {
            snapshot
                .pending_proposals
                .first()
                .map(|proposal| proposal.round)
        });
    if let Some(active_round) = active_round {
        for proposal in snapshot
            .pending_proposals
            .iter()
            .filter(|proposal| proposal.round == active_round)
        {
            push_analysis_candidate(
                &mut candidates,
                &mut seen,
                &proposal.provider,
                &proposal.source_id,
                &proposal.title,
            );
        }
        let mut newer: Vec<_> = snapshot
            .pending_proposals
            .iter()
            .filter(|proposal| proposal.round > active_round)
            .collect();
        newer.sort_by_key(|entry| std::cmp::Reverse(entry.submitted_seq));
        for proposal in newer {
            push_analysis_candidate(
                &mut candidates,
                &mut seen,
                &proposal.provider,
                &proposal.source_id,
                &proposal.title,
            );
        }
        for proposal in snapshot
            .pending_proposals
            .iter()
            .filter(|proposal| proposal.round < active_round)
        {
            push_analysis_candidate(
                &mut candidates,
                &mut seen,
                &proposal.provider,
                &proposal.source_id,
                &proposal.title,
            );
        }
    }
    for proposal in &snapshot.pending_proposals {
        push_analysis_candidate(
            &mut candidates,
            &mut seen,
            &proposal.provider,
            &proposal.source_id,
            &proposal.title,
        );
    }
    candidates
}

fn read_valid_analysis_sidecar(
    state: &AppState,
    audio_path: &Path,
    file_size: u64,
    provider: &str,
    source_id: &str,
) -> Option<TrackAnalysisData> {
    let primary = party_analysis::sidecar_path(audio_path);
    if let Some(data) = AnalysisEngine::read_valid_sidecar_file(&primary, file_size) {
        return Some(data);
    }
    let store = analysis_store_sidecar_path(&analysis_store_dir(state), provider, source_id);
    AnalysisEngine::read_valid_sidecar_file(&store, file_size)
}

/// Applies a persisted analysis sidecar for a cached candidate without taking a worker lane.
fn try_preload_cached_analysis(state: &AppState, provider: &str, source_id: &str) -> bool {
    let key = track_key(provider, source_id);
    let done = state
        .analysis_local_done
        .lock()
        .map(|done| done.contains(&key))
        .unwrap_or(true);
    if done {
        return false;
    }
    let recorded = state
        .analysis_records
        .lock()
        .map(|records| records.contains_key(&key))
        .unwrap_or(true);
    if recorded {
        return false;
    }
    let inflight = state
        .analysis_inflight
        .lock()
        .map(|inflight| inflight.contains_key(&key))
        .unwrap_or(true);
    if inflight {
        return false;
    }
    let Some(path) = cached_audio_path(state, provider, source_id) else {
        return false;
    };
    let Ok(metadata) = fs::metadata(&path) else {
        return false;
    };
    let Some(data) = read_valid_analysis_sidecar(state, &path, metadata.len(), provider, source_id)
    else {
        return false;
    };
    if let Ok(mut done) = state.analysis_local_done.lock() {
        done.insert(key.clone());
    }
    if let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
        attempted.insert(key.clone());
    }
    if let Ok(mut errors) = state.analysis_errors.lock() {
        errors.remove(&key);
    }
    if let Ok(mut retry) = state.analysis_retry.lock() {
        retry.remove(&key);
    }
    store_analysis_record(state, &key, &data);
    ensure_analysis_store_mirror(state, provider, source_id, &data);
    apply_analysis_features(state, provider, source_id, &data);
    true
}

fn preload_cached_analyses(state: &AppState) -> bool {
    let Ok(snapshot) = current_party_snapshot(state) else {
        return false;
    };
    let mut changed = false;
    for candidate in analysis_candidate_order(&snapshot) {
        if try_preload_cached_analysis(state, &candidate.provider, &candidate.source_id) {
            changed = true;
        }
    }
    if changed {
        emit_track_insights(state);
    }
    changed
}

/// Cancels obsolete running jobs and applies the per-lane watchdog (timeout/cancel/error/retry).
fn check_analysis_lanes(
    state: &AppState,
    candidate_keys: &HashSet<String>,
    now: std::time::Instant,
) -> bool {
    let mut timed_out_keys = Vec::new();
    let mut changed = false;
    {
        let mut lanes = lock_analysis_lanes(state);
        for lane in lanes.iter_mut() {
            if !lane.worker.busy {
                continue;
            }
            let Some(cancel) = lane.worker.cancel.as_ref().cloned() else {
                continue;
            };
            if let Some(key) = lane.worker.key.as_ref()
                && !candidate_keys.contains(key)
            {
                cancel.store(true, Ordering::SeqCst);
            }
            let expired = lane.worker.timeout.is_some_and(|timeout| {
                lane.worker
                    .started_at
                    .is_some_and(|started| now.saturating_duration_since(started) >= timeout)
            });
            if expired && !lane.worker.timed_out {
                lane.worker.timed_out = true;
                cancel.store(true, Ordering::SeqCst);
                if let Some(key) = lane.worker.key.clone() {
                    timed_out_keys.push(key);
                }
                changed = true;
            }
        }
    }
    for key in timed_out_keys {
        if let Ok(mut inflight) = state.analysis_inflight.lock() {
            inflight.remove(&key);
        }
        if let Ok(mut errors) = state.analysis_errors.lock() {
            errors.insert(key.clone(), ANALYSIS_TIMED_OUT_ERROR.to_owned());
        }
        if let Ok(mut retry) = state.analysis_retry.lock() {
            let attempts = retry
                .get(&key)
                .map(|entry| entry.attempts)
                .unwrap_or(0)
                .saturating_add(1);
            let retry_at = if attempts <= MAX_ANALYSIS_TIMEOUT_RETRIES {
                now.checked_add(ANALYSIS_TIMEOUT_RETRY_DELAY)
            } else {
                None
            };
            retry.insert(key, AnalysisRetryState { attempts, retry_at });
        }
    }
    changed
}

fn apply_due_analysis_retries(
    state: &AppState,
    candidate_keys: &HashSet<String>,
    now: std::time::Instant,
) -> bool {
    let running = analysis_running_keys(state);
    let due_keys: Vec<String> = {
        let Ok(mut retry) = state.analysis_retry.lock() else {
            return false;
        };
        let mut due = Vec::new();
        for (key, entry) in retry.iter_mut() {
            if !candidate_keys.contains(key) {
                continue;
            }
            let Some(retry_at) = entry.retry_at else {
                continue;
            };
            if now < retry_at {
                continue;
            }
            if running.contains(key) {
                entry.retry_at = now.checked_add(ANALYSIS_LOOP_INTERVAL);
                continue;
            }
            entry.retry_at = None;
            due.push(key.clone());
        }
        due
    };
    if due_keys.is_empty() {
        return false;
    }
    for key in &due_keys {
        if let Ok(mut errors) = state.analysis_errors.lock() {
            errors.remove(key);
        }
        if let Ok(mut done) = state.analysis_local_done.lock() {
            done.remove(key);
        }
        if let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
            attempted.remove(key);
        }
    }
    true
}

fn start_local_analysis_lane(
    state: &AppState,
    lane_index: usize,
    candidate: &AnalysisCandidate,
    path: PathBuf,
) -> bool {
    let provider = candidate.provider.clone();
    let source_id = candidate.source_id.clone();
    let title = candidate.title.clone();
    let key = track_key(&provider, &source_id);
    let Ok(heavy_permit) = state.heavy_cpu.clone().try_acquire_owned() else {
        return false;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    if !try_begin_analysis_lane(
        state,
        lane_index,
        Some(key.clone()),
        ANALYSIS_JOB_TIMEOUT,
        Arc::clone(&cancel),
    ) {
        return false;
    }
    let initial_progress = AnalysisProgress {
        stage: AnalysisStage::Decoding.as_str().to_owned(),
        progress: AnalysisStage::Decoding.progress().clamp(0.0, 1.0),
    };
    let inserted = state
        .analysis_inflight
        .lock()
        .map(|mut inflight| inflight.insert(key.clone(), initial_progress).is_none())
        .unwrap_or(false);
    if !inserted {
        let _ = finish_analysis_lane(state, lane_index, &cancel);
        return false;
    }
    emit_track_insights(state);
    let store_dir = analysis_store_dir(state);
    let _ = fs::create_dir_all(&store_dir);
    let store_sidecar = analysis_store_sidecar_path(&store_dir, &provider, &source_id);
    let lane_engine = {
        let lanes = lock_analysis_lanes(state);
        lanes.get(lane_index).map(|lane| Arc::clone(&lane.engine))
    };
    let Some(lane_engine) = lane_engine else {
        if let Ok(mut inflight) = state.analysis_inflight.lock() {
            inflight.remove(&key);
        }
        let _ = finish_analysis_lane(state, lane_index, &cancel);
        return false;
    };
    let task_state = state.clone();
    let worker_cancel = Arc::clone(&cancel);
    let task_title = title;
    let task_key = key.clone();
    let task_provider = provider.clone();
    let task_source = source_id.clone();
    let finish_key = key;
    let finish_provider = provider;
    let finish_source = source_id;
    tauri::async_runtime::spawn(async move {
        let block_state = task_state.clone();
        let block_cancel = Arc::clone(&worker_cancel);
        let join = tauri::async_runtime::spawn_blocking(move || {
            let _heavy_permit = heavy_permit;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let reccobeats_enabled = block_state
                    .settings
                    .lock()
                    .map(|settings| settings.reccobeats_enabled)
                    .unwrap_or(true);
                let progress_state = block_state.clone();
                let progress_key = task_key.clone();
                let mut on_progress = move |stage: AnalysisStage| {
                    let stage_name = stage.as_str().to_owned();
                    let progress = stage.progress().clamp(0.0, 1.0);
                    let stage_changed = progress_state
                        .analysis_inflight
                        .lock()
                        .ok()
                        .and_then(|mut inflight| {
                            let entry = inflight.get_mut(&progress_key)?;
                            let changed = entry.stage != stage_name;
                            entry.stage = stage_name.clone();
                            entry.progress = progress;
                            Some(changed)
                        })
                        .unwrap_or(false);
                    if stage_changed {
                        emit_track_insights(&progress_state);
                    }
                };
                let partial_state = block_state.clone();
                let partial_key = task_key;
                let partial_provider = task_provider;
                let partial_source = task_source;
                let mut on_partial = move |data: &TrackAnalysisData| {
                    store_analysis_record(&partial_state, &partial_key, data);
                    apply_analysis_features(
                        &partial_state,
                        &partial_provider,
                        &partial_source,
                        data,
                    );
                    emit_track_insights(&partial_state);
                };
                let progress_callback: &mut dyn FnMut(AnalysisStage) = &mut on_progress;
                let partial_callback: &mut dyn FnMut(&TrackAnalysisData) = &mut on_partial;
                let mut engine = lock_analysis_engine(&lane_engine);
                engine.set_reccobeats_enabled(reccobeats_enabled);
                engine.analyze_file_with_cache_and_progress(
                    &path,
                    Some(store_sidecar.as_path()),
                    &task_title,
                    None,
                    Some(block_cancel.as_ref()),
                    Some(progress_callback),
                    Some(partial_callback),
                )
            }));
            match outcome {
                Ok(result) => result,
                Err(_) => Err("local analysis panicked".to_owned()),
            }
        });
        let joined = join.await;
        let timed_out = finish_analysis_lane(&task_state, lane_index, &worker_cancel);
        if timed_out {
            finish_local_analysis(
                &task_state,
                &finish_provider,
                &finish_source,
                &finish_key,
                Ok::<Result<TrackAnalysisData, String>, String>(Err(
                    ANALYSIS_TIMED_OUT_ERROR.to_owned()
                )),
            );
        } else {
            finish_local_analysis(
                &task_state,
                &finish_provider,
                &finish_source,
                &finish_key,
                joined,
            );
        }
        task_state.analysis_notify.notify_one();
    });
    true
}

fn start_metadata_analysis_lane(
    state: &AppState,
    lane_index: usize,
    candidate: &AnalysisCandidate,
) -> bool {
    let provider = candidate.provider.clone();
    let source_id = candidate.source_id.clone();
    let title = candidate.title.clone();
    let key = track_key(&provider, &source_id);
    {
        let Ok(mut attempted) = state.analysis_meta_attempted.lock() else {
            return false;
        };
        if !attempted.insert(key.clone()) {
            return false;
        }
    }
    let Ok(heavy_permit) = state.heavy_cpu.clone().try_acquire_owned() else {
        if let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
            attempted.remove(&key);
        }
        return false;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    if !try_begin_analysis_lane(
        state,
        lane_index,
        Some(key.clone()),
        ANALYSIS_META_TIMEOUT,
        Arc::clone(&cancel),
    ) {
        if let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
            attempted.remove(&key);
        }
        return false;
    }
    let lane_engine = {
        let lanes = lock_analysis_lanes(state);
        lanes.get(lane_index).map(|lane| Arc::clone(&lane.engine))
    };
    let Some(lane_engine) = lane_engine else {
        let _ = finish_analysis_lane(state, lane_index, &cancel);
        return false;
    };
    let task_state = state.clone();
    let worker_cancel = Arc::clone(&cancel);
    let task_title = title;
    let task_key = key.clone();
    let task_provider = provider;
    let task_source = source_id;
    tauri::async_runtime::spawn(async move {
        let block_state = task_state.clone();
        let block_cancel = Arc::clone(&worker_cancel);
        let join = tauri::async_runtime::spawn_blocking(move || {
            let _heavy_permit = heavy_permit;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let reccobeats_enabled = block_state
                    .settings
                    .lock()
                    .map(|settings| settings.reccobeats_enabled)
                    .unwrap_or(true);
                let mut engine = lock_analysis_engine(&lane_engine);
                engine.set_reccobeats_enabled(reccobeats_enabled);
                engine.metadata_only_cancellable(&task_title, None, Some(block_cancel.as_ref()))
            }));
            outcome.unwrap_or_default()
        });
        let joined = join.await;
        let timed_out = finish_analysis_lane(&task_state, lane_index, &worker_cancel);
        if timed_out {
            eprintln!("metadata analysis timed out for {task_key}");
            if let Ok(mut errors) = task_state.analysis_errors.lock() {
                errors.insert(task_key.clone(), ANALYSIS_TIMED_OUT_ERROR.to_owned());
            }
            emit_track_insights(&task_state);
        } else if let Ok(data) = joined
            && data.source != "none"
        {
            if let Ok(mut errors) = task_state.analysis_errors.lock() {
                errors.remove(&task_key);
            }
            store_analysis_record(&task_state, &task_key, &data);
            apply_analysis_features(&task_state, &task_provider, &task_source, &data);
            emit_track_insights(&task_state);
        }
        task_state.analysis_notify.notify_one();
    });
    true
}

/// Maps raw internal analysis failures to short, user-friendly strings for track insights.
fn clean_analysis_error(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if message == party_analysis::ANALYSIS_CANCELLED_ERROR
        || lower.contains("cancelled")
        || lower.contains("canceled")
    {
        return "Analysis cancelled".to_owned();
    }
    if lower.contains("panic") {
        return "Analysis failed".to_owned();
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return "Analysis timed out".to_owned();
    }
    if lower.contains("decode") {
        return "Couldn't decode audio for analysis".to_owned();
    }
    "Analysis failed".to_owned()
}

fn emit_track_insights(state: &AppState) {
    let Ok(snapshot) = current_party_snapshot(state) else {
        return;
    };
    let insights = build_track_insights(state, &snapshot);
    let changed = {
        let mut monitor = state
            .monitor
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if monitor.last_insights.as_ref() == Some(&insights) {
            false
        } else {
            monitor.last_insights = Some(insights.clone());
            true
        }
    };
    if changed {
        state.emit_event("party://insights", &insights);
    }
}

fn finish_local_analysis(
    state: &AppState,
    provider: &str,
    source_id: &str,
    key: &str,
    joined: Result<Result<TrackAnalysisData, String>, impl std::fmt::Display>,
) {
    if let Ok(mut inflight) = state.analysis_inflight.lock() {
        inflight.remove(key);
    }
    let result = match joined {
        Ok(result) => result,
        Err(error) => Err(format!("analysis task failed: {error}")),
    };
    match result {
        Ok(data) => {
            if let Ok(mut done) = state.analysis_local_done.lock() {
                done.insert(key.to_owned());
            }
            if let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
                attempted.insert(key.to_owned());
            }
            if let Ok(mut errors) = state.analysis_errors.lock() {
                errors.remove(key);
            }
            if let Ok(mut retry) = state.analysis_retry.lock() {
                retry.remove(key);
            }
            store_analysis_record(state, key, &data);
            ensure_analysis_store_mirror(state, provider, source_id, &data);
            apply_analysis_features(state, provider, source_id, &data);
        }
        Err(error) => {
            eprintln!("local analysis failed for {key}: {error}");
            if let Ok(mut done) = state.analysis_local_done.lock() {
                done.insert(key.to_owned());
            }
            let clean = clean_analysis_error(&error);
            if let Ok(mut errors) = state.analysis_errors.lock() {
                errors.insert(key.to_owned(), clean.clone());
            }
            if clean != ANALYSIS_TIMED_OUT_ERROR
                && let Ok(mut retry) = state.analysis_retry.lock()
            {
                retry.remove(key);
            }
        }
    }
    emit_track_insights(state);
}

fn spawn_model_warmup(state: AppState) {
    let cancel = Arc::new(AtomicBool::new(false));
    let Ok(heavy_permit) = state.heavy_cpu.clone().try_acquire_owned() else {
        return;
    };
    if !try_begin_analysis_lane(&state, 0, None, ANALYSIS_JOB_TIMEOUT, Arc::clone(&cancel)) {
        return;
    }
    let Some(warm_engine) = analysis_lane_engines(&state).into_iter().next() else {
        let _ = finish_analysis_lane(&state, 0, &cancel);
        return;
    };
    let worker_state = state.clone();
    let worker_cancel = Arc::clone(&cancel);
    tauri::async_runtime::spawn(async move {
        let warmup_cancel = Arc::clone(&worker_cancel);
        let join = tauri::async_runtime::spawn_blocking(move || {
            let _heavy_permit = heavy_permit;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut engine = lock_analysis_engine(&warm_engine);
                engine.warm_models_cancellable(Some(warmup_cancel.as_ref()));
            }));
            if outcome.is_err() {
                eprintln!("model warmup panicked");
            }
        });
        let _ = join.await;
        let _ = finish_analysis_lane(&worker_state, 0, &worker_cancel);
        worker_state.analysis_notify.notify_one();
    });
}

async fn analysis_loop(state: AppState) {
    loop {
        let _ =
            tokio::time::timeout(ANALYSIS_LOOP_INTERVAL, state.analysis_notify.notified()).await;
        // Persisted sidecars are applied immediately into features without occupying a lane.
        let _ = preload_cached_analyses(&state);
        let Ok(snapshot) = current_party_snapshot(&state) else {
            continue;
        };
        let candidates = analysis_candidate_order(&snapshot);
        let candidate_keys: HashSet<String> = candidates
            .iter()
            .map(|candidate| track_key(&candidate.provider, &candidate.source_id))
            .collect();
        let now = std::time::Instant::now();
        let mut changed = check_analysis_lanes(&state, &candidate_keys, now);
        if apply_due_analysis_retries(&state, &candidate_keys, now) {
            changed = true;
        }
        if changed {
            emit_track_insights(&state);
        }
        if !runtime_active(&state) {
            continue;
        }
        let lane_count = lock_analysis_lanes(&state).len();
        // Keep one CPU lane free for audio/waveform during active playback; use both only when
        // playback is stopped/paused so the desktop app does not saturate every core.
        let audio_status = state.audio.status();
        let playback_active = audio_status.playing && !audio_status.paused;
        let max_active_lanes = if playback_active { 1 } else { lane_count };
        for lane_index in 0..lane_count {
            let active_lanes = lock_analysis_lanes(&state)
                .iter()
                .filter(|lane| lane.worker.busy)
                .count();
            if active_lanes >= max_active_lanes {
                break;
            }
            let lane_free = lock_analysis_lanes(&state)
                .get(lane_index)
                .is_some_and(|lane| !lane.worker.busy);
            if !lane_free {
                continue;
            }
            let running = analysis_running_keys(&state);
            let local_done = state
                .analysis_local_done
                .lock()
                .map(|done| done.clone())
                .unwrap_or_default();
            let inflight_keys: HashSet<String> = state
                .analysis_inflight
                .lock()
                .map(|inflight| inflight.keys().cloned().collect())
                .unwrap_or_default();
            let errors = state
                .analysis_errors
                .lock()
                .map(|errors| errors.clone())
                .unwrap_or_default();
            let meta_attempted = state
                .analysis_meta_attempted
                .lock()
                .map(|attempted| attempted.clone())
                .unwrap_or_default();
            let mut picked_local = None;
            for candidate in &candidates {
                let key = track_key(&candidate.provider, &candidate.source_id);
                if running.contains(&key)
                    || inflight_keys.contains(&key)
                    || local_done.contains(&key)
                    || errors.contains_key(&key)
                {
                    continue;
                }
                if let Some(path) =
                    cached_audio_path(&state, &candidate.provider, &candidate.source_id)
                {
                    picked_local = Some((candidate.clone(), path));
                    break;
                }
            }
            if let Some((candidate, path)) = picked_local {
                if !start_local_analysis_lane(&state, lane_index, &candidate, path) {
                    break;
                }
                continue;
            }
            let mut picked_metadata = None;
            for candidate in &candidates {
                let key = track_key(&candidate.provider, &candidate.source_id);
                if running.contains(&key)
                    || inflight_keys.contains(&key)
                    || meta_attempted.contains(&key)
                    || errors.contains_key(&key)
                {
                    continue;
                }
                if cached_audio_path(&state, &candidate.provider, &candidate.source_id).is_some() {
                    continue;
                }
                picked_metadata = Some(candidate.clone());
                break;
            }
            if let Some(candidate) = picked_metadata {
                if !start_metadata_analysis_lane(&state, lane_index, &candidate) {
                    break;
                }
            } else {
                break;
            }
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
            confidence: if record.downbeats.len() >= 2 {
                0.9
            } else {
                0.4
            },
        });
    TrackAnalysis {
        duration_secs: record.duration_secs,
        grid,
        intro_cue,
        intro_energy: record
            .intro_energy
            .or(record.energy)
            .filter(|value| value.is_finite())
            .unwrap_or(0.5),
        outro_energy: record
            .outro_energy
            .or(record.energy)
            .filter(|value| value.is_finite())
            .unwrap_or(0.5),
        low_band_energy: record.low_band_energy,
        vocal_score: record
            .vocal_score
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
            .clamp(0.0, 1.0),
        key_camelot: record.key_camelot.clone(),
        key_confidence: record
            .key_confidence
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
            .clamp(0.0, 1.0),
        bpm_alternates: record.bpm_alternates.clone(),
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
    let Some(record) = state.analysis_records.lock().ok().and_then(|records| {
        records
            .get(&track_key(&playback.provider, &playback.source_id))
            .cloned()
    }) else {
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

/// Clears the current playback's planned mix (and any failed plans) after a successful seek so
/// the controller plans again from the new position. Manual override stays intact for its key.
fn clear_auto_dj_plans_for_seek(state: &AppState, playback_id: Option<&str>) {
    if let Ok(mut plans) = state.planned_mixes.lock() {
        if let Some(playback_id) = playback_id {
            plans.remove(playback_id);
        }
        plans.retain(|_, plan| !plan.failed);
    }
}

fn next_track_key(snapshot: &PartySnapshot) -> Option<String> {
    snapshot
        .pending_proposals
        .first()
        .map(|proposal| track_key(&proposal.provider, &proposal.source_id))
}

fn resolve_transition_override(
    state: &AppState,
    next_key: Option<&str>,
) -> Option<TransitionStyle> {
    let mut guard = state
        .transition_override
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stored = guard.clone();
    match stored {
        Some((key, style)) if next_key == Some(key.as_str()) => Some(style),
        Some(_) => {
            *guard = None;
            None
        }
        None => None,
    }
}

fn clear_transition_override(state: &AppState) {
    if let Ok(mut guard) = state.transition_override.lock() {
        *guard = None;
    }
}

fn sync_transition_override(state: &AppState, snapshot: &PartySnapshot) {
    let next_key = next_track_key(snapshot);
    let _ = resolve_transition_override(state, next_key.as_deref());
}

fn transition_plan_uses_override(state: &AppState, plan: &PlannedMix) -> bool {
    if plan.forced_style.is_some() {
        return true;
    }
    let effective_style = plan
        .options
        .iter()
        .find(|option| option.style == plan.decision.style && option.available)
        .map_or(plan.decision.style, |option| option.style);
    let next_key = track_key(&plan.next_key.0, &plan.next_key.1);
    state
        .transition_override
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .is_some_and(|(key, style)| key == next_key && style == effective_style)
}

fn auto_dj_settings_for(state: &AppState) -> (AutoDjProfile, AutoDjSettings) {
    let profile = state
        .settings
        .lock()
        .map(|settings| settings.auto_dj_profile)
        .unwrap_or_default();
    let settings = AutoDjSettings {
        profile,
        intro_cut_enabled: profile == AutoDjProfile::Smart,
        ..AutoDjSettings::default()
    };
    (profile, settings)
}

fn analysis_records_for_pair(
    state: &AppState,
    current_provider: &str,
    current_source_id: &str,
    next_provider: &str,
    next_source_id: &str,
) -> Option<(TrackAnalysisData, TrackAnalysisData)> {
    let current_key = track_key(current_provider, current_source_id);
    let next_key = track_key(next_provider, next_source_id);
    let records = state.analysis_records.lock().ok()?;
    Some((
        records.get(&current_key)?.clone(),
        records.get(&next_key)?.clone(),
    ))
}

const WAITING_FOR_ANALYSIS_REASON: &str = "Waiting for analysis of current and next track";

fn unavailable_transition_options(
    current_style: Option<String>,
    override_style: Option<String>,
    next_title: Option<String>,
    failure_reason: Option<String>,
) -> TransitionOptionsDto {
    TransitionOptionsDto {
        next_title,
        override_style,
        current_style,
        options: TransitionStyle::ALL
            .iter()
            .copied()
            .map(|style| TransitionOptionDto {
                style: style.as_key().to_owned(),
                label: style.label().to_owned(),
                available: false,
                reason: Some(WAITING_FOR_ANALYSIS_REASON.to_owned()),
                score: None,
                selected: false,
            })
            .collect(),
        failure_reason,
    }
}

fn transition_options_for_snapshot(
    state: &AppState,
    snapshot: &PartySnapshot,
) -> TransitionOptionsDto {
    let next_proposal = snapshot.pending_proposals.first();
    let next_title = next_proposal.map(|proposal| proposal.title.clone());
    let next_key = next_proposal.map(|proposal| track_key(&proposal.provider, &proposal.source_id));
    let override_for_next = resolve_transition_override(state, next_key.as_deref());
    let override_style = override_for_next.map(|style| style.as_key().to_owned());
    let current_playback = snapshot.current_playback.as_ref();
    let existing_plan = current_playback
        .and_then(|playback| current_auto_dj_plan(state, playback.playback_id.as_str()));
    let existing_current_style = existing_plan
        .as_ref()
        .map(|plan| plan.decision.style.as_key().to_owned());
    let existing_failure_reason = existing_plan
        .as_ref()
        .and_then(|plan| plan.failure_reason.clone());
    let (Some(current_playback), Some(next_proposal)) = (current_playback, next_proposal) else {
        return unavailable_transition_options(
            existing_current_style,
            override_style,
            next_title,
            existing_failure_reason,
        );
    };
    let Some((current_record, next_record)) = analysis_records_for_pair(
        state,
        &current_playback.provider,
        &current_playback.source_id,
        &next_proposal.provider,
        &next_proposal.source_id,
    ) else {
        return unavailable_transition_options(
            existing_current_style,
            override_style,
            next_title,
            existing_failure_reason,
        );
    };
    let outgoing = analysis_record_to_track(&current_record);
    let incoming = analysis_record_to_track(&next_record);
    if !outgoing.duration_secs.is_finite()
        || outgoing.duration_secs <= 1.0
        || !incoming.duration_secs.is_finite()
        || incoming.duration_secs <= 1.0
    {
        return unavailable_transition_options(
            existing_current_style,
            override_style,
            next_title,
            existing_failure_reason,
        );
    }
    let (_profile, auto_settings) = auto_dj_settings_for(state);
    let plan =
        AutoDjDirector::plan_with_options(&outgoing, &incoming, &auto_settings, override_for_next);
    let selected_style = plan.forced_style.unwrap_or(plan.decision.style);
    let options = plan
        .options
        .into_iter()
        .map(|option| TransitionOptionDto {
            style: option.style.as_key().to_owned(),
            label: option.label.to_string(),
            available: option.available,
            reason: option.reason,
            score: option.score,
            selected: option.style == selected_style,
        })
        .collect();
    TransitionOptionsDto {
        next_title,
        override_style,
        current_style: Some(plan.decision.style.as_key().to_owned()),
        options,
        failure_reason: existing_failure_reason,
    }
}

fn friendly_transition_failure(error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    if lower.contains("transition window already passed") {
        "The planned mix window had already passed — using a standard fade.".to_owned()
    } else if lower.contains("already finished") || lower.contains("no active track") {
        "The current track ended before the mix could start — using a standard fade.".to_owned()
    } else if lower.contains("cannot seek incoming")
        || lower.contains("decode")
        || lower.contains("corrupt")
    {
        "Couldn't prepare the next track audio — using a standard fade.".to_owned()
    } else {
        "Couldn't prepare the transition in time — using a standard fade.".to_owned()
    }
}

fn compute_auto_dj_plan(
    state: &AppState,
    playback: &PlaybackView,
    snapshot: &PartySnapshot,
) -> Option<PlannedMix> {
    let Some(next) = snapshot.pending_proposals.first() else {
        clear_transition_override(state);
        return None;
    };
    let next_key = (next.provider.clone(), next.source_id.clone());
    let next_key_string = track_key(&next_key.0, &next_key.1);
    let forced_style = resolve_transition_override(state, Some(&next_key_string));
    let (profile, auto_settings) = auto_dj_settings_for(state);
    if profile == AutoDjProfile::Off {
        return None;
    }
    let next_path = cached_audio_path(state, &next.provider, &next.source_id)?;
    let (current_record, next_record) = analysis_records_for_pair(
        state,
        &playback.provider,
        &playback.source_id,
        &next.provider,
        &next.source_id,
    )?;
    let outgoing = analysis_record_to_track(&current_record);
    let incoming = analysis_record_to_track(&next_record);
    if !outgoing.duration_secs.is_finite()
        || outgoing.duration_secs <= 1.0
        || !incoming.duration_secs.is_finite()
        || incoming.duration_secs <= 1.0
    {
        return None;
    }
    let plan =
        AutoDjDirector::plan_with_options(&outgoing, &incoming, &auto_settings, forced_style);
    Some(PlannedMix {
        next_key,
        next_path,
        decision: plan.decision,
        options: plan.options,
        forced_style: plan.forced_style,
        attached: false,
        failed: false,
        failure_reason: None,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MixAttachDecision {
    Wait,
    Attach,
    WindowPassed,
}

/// Decides whether a planned Auto-DJ tail may attach now. Attachment waits until
/// `ATTACH_LEAD_SECS` before the outgoing mix window so single-track playback stays seekable.
fn mix_attach_decision(
    position_secs: f64,
    outgoing_start_secs: f64,
    outgoing_end_secs: f64,
) -> MixAttachDecision {
    let position = if position_secs.is_finite() {
        position_secs.max(0.0)
    } else {
        0.0
    };
    if !outgoing_start_secs.is_finite() || !outgoing_end_secs.is_finite() {
        return MixAttachDecision::Wait;
    }
    if position >= outgoing_end_secs - MIX_ATTACH_END_MARGIN_SECS {
        return MixAttachDecision::WindowPassed;
    }
    let attach_from = (outgoing_start_secs - ATTACH_LEAD_SECS).max(0.0);
    if position >= attach_from {
        MixAttachDecision::Attach
    } else {
        MixAttachDecision::Wait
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
        // Keep the controller from promoting/finishing a transition while a seek command is
        // inspecting or replacing decks; seek commands serialize this check through the same
        // mutex before incrementing the counter.
        if state.active_seeks.load(Ordering::SeqCst) > 0 {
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
                            sync_transition_override(&state, &snapshot);
                        }
                        return;
                    }
                    TransitionPhase::Overlapping => return,
                    TransitionPhase::IncomingOnly => {
                        let planned_next =
                            current_auto_dj_plan(&state, playback.playback_id.as_str())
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
                                    let next_key = (next.provider.clone(), next.source_id.clone());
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
                                        clear_transition_override(&state);
                                        controller.active_playback_id = None;
                                        controller.handled_playback_id = None;
                                    }
                                } else {
                                    state.audio.stop_with_fade(0.3);
                                    clear_transition_override(&state);
                                    controller.active_playback_id = None;
                                    controller.handled_playback_id = None;
                                }
                            }
                            Err(error) => {
                                eprintln!("auto-advance after transition failed: {error}");
                                state.audio.stop_with_fade(0.2);
                                clear_transition_override(&state);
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
                // 2. Single-track playback: plan the tail early, but attach it only near the mix
                // window so outgoing playback stays Active::Single and seekable until then.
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
                        && let Some(computed) = compute_auto_dj_plan(&state, &playback, &snapshot)
                    {
                        store_auto_dj_plan(&state, playback.playback_id.as_str(), computed.clone());
                        plan = Some(computed);
                    }
                    if let Some(mut plan) = plan {
                        if !plan.attached && !plan.failed {
                            let position = state.audio.status().position_secs.unwrap_or(0.0);
                            match mix_attach_decision(
                                position,
                                plan.decision.outgoing_start_secs,
                                plan.decision.outgoing_end_secs,
                            ) {
                                MixAttachDecision::Wait => {
                                    // Keep the planned mix stored for the UI until lead time.
                                }
                                MixAttachDecision::WindowPassed => {
                                    plan.failed = true;
                                    plan.failure_reason = Some(MIX_WINDOW_PASSED_REASON.to_owned());
                                    store_auto_dj_plan(&state, playback.playback_id.as_str(), plan);
                                }
                                MixAttachDecision::Attach => {
                                    let incoming_gain = track_playback_gain_for(
                                        &state,
                                        &plan.next_key.0,
                                        &plan.next_key.1,
                                    );
                                    match state.audio.start_tail_transition_with_gain(
                                        &plan.next_path,
                                        &plan.decision,
                                        incoming_gain,
                                    ) {
                                        Ok(()) => {
                                            plan.attached = true;
                                            plan.failure_reason = None;
                                            store_auto_dj_plan(
                                                &state,
                                                playback.playback_id.as_str(),
                                                plan,
                                            );
                                        }
                                        Err(error) => {
                                            plan.failed = true;
                                            plan.failure_reason = Some(
                                                friendly_transition_failure(&error.to_string()),
                                            );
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
            notify_analysis_candidates_changed(&state, &snapshot);
        }

        let _ = sync_likes_state(&state);
        let history = sync_history_state(&state);
        publish_history_if_changed(&state, &history);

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
        #[cfg(desktop)]
        media_controls::sync_media_controls(&state);
        #[cfg(target_os = "android")]
        android_media::sync_playback(&android_media_state(&state));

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
fn get_history(state: State<'_, AppState>) -> Result<Vec<TrackHistoryEntryDto>, String> {
    let _ = sync_likes_state(&state);
    let history = sync_history_state(&state);
    publish_history_if_changed(&state, &history);
    Ok(history)
}

#[tauri::command]
fn toggle_current_like(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    let state = state.inner();
    let (provider, source_id) = {
        let snapshot = current_party_snapshot(state)?;
        let Some(playback) = snapshot.current_playback.as_ref() else {
            return Err("no track is currently playing".to_owned());
        };
        (playback.provider.clone(), playback.source_id.clone())
    };
    let host = state.host_participant.clone();
    let snapshot = with_party(state, |party| {
        party.toggle_track_like(&host, &provider, &source_id)?;
        Ok(())
    })?;
    let _ = sync_likes_state(state);
    let history = sync_history_state(state);
    publish_history_if_changed(state, &history);
    Ok(snapshot)
}

#[tauri::command]
fn get_provider_health(state: State<'_, AppState>) -> Result<ProviderHealthDto, String> {
    Ok(provider_health_snapshot(&state))
}

#[tauri::command]
async fn check_provider_health(state: State<'_, AppState>) -> Result<ProviderHealthDto, String> {
    let state = state.inner().clone();
    let was_unavailable = !lock_provider_health(&state).youtube.available;
    if was_unavailable {
        let probed = run_youtube_probe(&state).await;
        if !probed {
            // Another probe (background loop or concurrent command) is already in flight; wait
            // briefly for it so the caller receives the refreshed status.
            let started = std::time::Instant::now();
            loop {
                let in_flight = lock_provider_health(&state).probe_in_flight;
                if !in_flight || started.elapsed() >= Duration::from_secs(20) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    Ok(provider_health_snapshot(&state))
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
fn analyze_track_now(
    state: State<'_, AppState>,
    provider: String,
    source_id: String,
) -> Result<(), String> {
    let provider = provider.trim().to_ascii_lowercase();
    let source_id = source_id.trim().to_owned();
    if provider.is_empty() || source_id.is_empty() {
        return Err("invalid track identifier".to_owned());
    }
    let key = track_key(&provider, &source_id);
    if let Ok(mut done) = state.analysis_local_done.lock() {
        done.remove(&key);
    }
    if let Ok(mut errors) = state.analysis_errors.lock() {
        errors.remove(&key);
    }
    if let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
        attempted.remove(&key);
    }
    if let Ok(mut retry) = state.analysis_retry.lock() {
        retry.remove(&key);
    }
    emit_track_insights(&state);
    state.analysis_notify.notify_one();
    Ok(())
}

#[tauri::command]
fn get_transition_options(state: State<'_, AppState>) -> Result<TransitionOptionsDto, String> {
    let snapshot = current_party_snapshot(&state)?;
    Ok(transition_options_for_snapshot(&state, &snapshot))
}

#[tauri::command]
fn set_transition_override(
    state: State<'_, AppState>,
    style: Option<String>,
) -> Result<TransitionOptionsDto, String> {
    match style {
        Some(raw) => {
            let parsed = TransitionStyle::from_key(raw.trim())
                .ok_or_else(|| "invalid transition style".to_owned())?;
            let snapshot = current_party_snapshot(&state)?;
            let next_key = next_track_key(&snapshot).ok_or_else(|| "no next track".to_owned())?;
            if state
                .audio
                .transition_status()
                .is_some_and(|status| status.phase == TransitionPhase::Overlapping)
            {
                return Err("transition already in progress".to_owned());
            }
            let options = transition_options_for_snapshot(&state, &snapshot);
            let option = options
                .options
                .iter()
                .find(|option| option.style == parsed.as_key());
            let available = option.is_some_and(|option| option.available);
            if !available {
                let reason = option
                    .and_then(|option| option.reason.clone())
                    .filter(|reason| !reason.trim().is_empty())
                    .unwrap_or_else(|| "Transition style unavailable".to_owned());
                return Err(reason);
            }
            {
                let mut guard = state
                    .transition_override
                    .lock()
                    .map_err(|_| "transition override lock is poisoned".to_owned())?;
                *guard = Some((next_key, parsed));
            }
            clear_auto_dj_plans(&state);
            if state
                .audio
                .transition_status()
                .is_some_and(|status| status.phase == TransitionPhase::OutgoingOnly)
                && let Err(error) = state.audio.cancel_pending_transition()
            {
                eprintln!("cancel pending transition after override failed: {error}");
            }
            emit_track_insights(&state);
            let snapshot = current_party_snapshot(&state)?;
            Ok(transition_options_for_snapshot(&state, &snapshot))
        }
        None => {
            clear_transition_override(&state);
            clear_auto_dj_plans(&state);
            if state
                .audio
                .transition_status()
                .is_some_and(|status| status.phase == TransitionPhase::OutgoingOnly)
                && let Err(error) = state.audio.cancel_pending_transition()
            {
                eprintln!("cancel pending transition after clearing override failed: {error}");
            }
            emit_track_insights(&state);
            let snapshot = current_party_snapshot(&state)?;
            Ok(transition_options_for_snapshot(&state, &snapshot))
        }
    }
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

/// Host moderation override: force-skips the current track without a vote and audits it.
#[tauri::command]
async fn moderate_skip_current(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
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

struct SeekActivityGuard {
    counter: Arc<AtomicU64>,
}

impl Drop for SeekActivityGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn begin_seek_activity(state: &AppState) -> SeekActivityGuard {
    // Serialize the counter increment with the controller tick's check so the controller cannot
    // promote an incoming-only transition while a seek is deciding which party track to seek.
    let _controller = state.controller.lock().await;
    state.active_seeks.fetch_add(1, Ordering::SeqCst);
    SeekActivityGuard {
        counter: Arc::clone(&state.active_seeks),
    }
}

#[tauri::command]
async fn seek_playback(
    state: State<'_, AppState>,
    position_secs: f64,
) -> Result<PlaybackStatusDto, String> {
    let state = state.inner().clone();
    let _activity = begin_seek_activity(&state).await;
    let playback_id = current_playback_id(&state);
    let planned_next = playback_id
        .as_deref()
        .and_then(|id| current_auto_dj_plan(&state, id))
        .map(|plan| plan.next_key);
    let audio = state.audio.clone();
    let seek = tauri::async_runtime::spawn_blocking(move || audio.seek_detailed(position_secs));
    let outcome = match tokio::time::timeout(SEEK_TIMEOUT, seek).await {
        Ok(Ok(Ok(outcome))) => outcome,
        Ok(Ok(Err(error))) => return Err(format!("seek failed: {error}")),
        Ok(Err(error)) => return Err(format!("seek task failed: {error}")),
        Err(_) => {
            state.audio.cancel_seek();
            return Err("seek timed out".to_owned());
        }
    };
    match outcome {
        SeekOutcome::Cancelled => {
            let status = playback_status(&state);
            state.publish_guest_playback(&status);
            Ok(status)
        }
        SeekOutcome::Applied { origin, path } => {
            if origin == SeekOrigin::TransitionIncoming
                && let Some(old_id) = playback_id.as_deref()
            {
                sync_party_after_incoming_seek(&state, old_id, planned_next, &path).await?;
            } else {
                clear_auto_dj_plans_for_seek(&state, playback_id.as_deref());
            }
            emit_track_insights(&state);
            let status = playback_status(&state);
            state.publish_guest_playback(&status);
            Ok(status)
        }
    }
}

/// Keeps party state coherent when a seek during an incoming-only Auto-DJ transition promoted the
/// incoming deck to single-track playback (the audio layer already committed the seek).
async fn sync_party_after_incoming_seek(
    state: &AppState,
    old_playback_id: &str,
    planned_next: Option<(String, String)>,
    incoming_path: &Path,
) -> Result<(), String> {
    clear_auto_dj_plans_for_seek(state, Some(old_playback_id));
    let next_snapshot = complete_and_advance_party(state, old_playback_id)
        .map_err(|error| format!("advance after transition seek failed: {error}"))?;
    let next = next_snapshot.current_playback;
    let matches_planned = next.as_ref().is_some_and(|next| {
        planned_next.as_ref() == Some(&(next.provider.clone(), next.source_id.clone()))
    });
    if matches_planned {
        let next = next.expect("matched current playback");
        let next_id = next.playback_id.to_string();
        {
            let mut controller = state.controller.lock().await;
            controller.active_playback_id = Some(next_id.clone());
            controller.handled_playback_id = Some(next_id.clone());
        }
        let duration_hint = state
            .analysis_records
            .lock()
            .ok()
            .and_then(|records| {
                records
                    .get(&track_key(&next.provider, &next.source_id))
                    .map(|record| record.duration_secs)
            })
            .filter(|duration| duration.is_finite() && *duration > 0.0);
        reset_waveform(state, &next_id);
        spawn_waveform_task(state, incoming_path, &next_id, duration_hint);
    } else {
        // The queue changed while seeking the promoted incoming deck: stop it and let the
        // controller start the actual next queued turn cleanly.
        state.audio.stop_with_fade(0.2);
        clear_transition_override(state);
        let mut controller = state.controller.lock().await;
        controller.active_playback_id = None;
        controller.handled_playback_id = None;
    }
    Ok(())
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

/// Host Skip: opens the normal skip motion if needed and casts the host's Yes vote.
#[tauri::command]
fn request_skip_vote(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    let elapsed = state.audio.status().position_secs.unwrap_or(0.0);
    let host = state.host_participant.clone();
    with_party(&state, |party| {
        party.request_skip_vote(&host, elapsed)?;
        Ok(())
    })
}

#[tauri::command]
fn host_add_track(
    state: State<'_, AppState>,
    provider: String,
    source_id: String,
    title: String,
    artist: Option<String>,
) -> Result<PartySnapshot, String> {
    let host = state.host_participant.clone();
    let artist = sanitize_artist_metadata(artist);
    let snapshot = with_party(&state, |party| {
        party.submit_external_proposal_with_artist(
            &host,
            title,
            provider,
            source_id,
            artist.as_deref(),
        )?;
        Ok(())
    })?;
    sync_transition_override(&state, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn remove_pending_proposal(
    state: State<'_, AppState>,
    proposal_id: String,
) -> Result<PartySnapshot, String> {
    let snapshot = with_party(&state, |party| {
        party.remove_pending_proposal(&ProposalId::new(proposal_id))?;
        Ok(())
    })?;
    sync_transition_override(&state, &snapshot);
    Ok(snapshot)
}

const LYRICS_CACHE_VERSION: &str = "v3";
const LYRICS_CACHE_FOUND_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const LYRICS_CACHE_MISS_TTL_SECS: u64 = 60 * 60;

fn lyrics_cache_key(provider: &str, source_id: &str, artist: Option<&str>) -> String {
    match artist.map(str::trim).filter(|value| !value.is_empty()) {
        Some(artist) => format!("{LYRICS_CACHE_VERSION}:{provider}:{source_id}:{artist}"),
        None => format!("{LYRICS_CACHE_VERSION}:{provider}:{source_id}"),
    }
}

/// Trims and bounds provider artist/channel metadata before storing or using it for lyrics.
fn sanitize_artist_metadata(raw: Option<String>) -> Option<String> {
    let trimmed = raw?.trim().to_owned();
    if trimmed.is_empty() || trimmed.chars().count() > 200 || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed)
}

/// Resolves artist/channel metadata for lyrics matching from stored proposal/search metadata or
/// from the provider's public metadata endpoint when the title has no embedded "Artist - Title".
fn resolve_lyrics_artist(
    party: &Arc<Mutex<PartyService>>,
    soundcloud: &SoundCloudSlot,
    provider: &str,
    source_id: &str,
    title: &str,
) -> Option<String> {
    let provider = provider.trim().to_ascii_lowercase();
    let source_id = source_id.trim();
    if let Ok(party) = party.lock()
        && let Some(artist) = party.track_artist(&provider, source_id)
    {
        return Some(artist.to_owned());
    }
    if title.contains(" - ") || title.contains(" – ") || title.contains(" — ") {
        return None;
    }
    let resolved = match provider.as_str() {
        "youtube" => fetch_youtube_track_metadata(source_id).and_then(|metadata| metadata.artist),
        "soundcloud" => {
            let provider = soundcloud.lock().ok().and_then(|guard| guard.clone());
            provider
                .and_then(|provider| provider.track_metadata(source_id).ok().flatten())
                .and_then(|metadata| metadata.artist)
        }
        _ => None,
    };
    sanitize_artist_metadata(resolved)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedLyrics {
    key: String,
    cached_at_secs: u64,
    payload: LyricsResult,
}

fn unix_secs_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn unix_nanos_now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos())
}

fn lyrics_cache_dir(state: &AppState) -> PathBuf {
    state
        .cache_dir
        .get()
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().join("party-player-cache"))
        .join("lyrics")
}

fn lyrics_cache_path(cache_dir: &Path, key: &str) -> PathBuf {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    cache_dir.join(format!("lyrics-{hash:016x}.json"))
}

struct HostLyrics {
    client: Arc<Mutex<LyricsClient>>,
    cache_dir: PathBuf,
    party: Arc<Mutex<PartyService>>,
    soundcloud: SoundCloudSlot,
}

impl GuestLyricsProvider for HostLyrics {
    fn lyrics(
        &self,
        provider: &str,
        source_id: &str,
        title: &str,
        duration_secs: Option<f64>,
    ) -> Result<Option<GuestLyrics>, String> {
        let artist =
            resolve_lyrics_artist(&self.party, &self.soundcloud, provider, source_id, title);
        if let Some(artist) = artist.as_deref()
            && let Ok(mut party) = self.party.lock()
        {
            party.set_track_artist(provider, source_id, artist);
        }
        let result = fetch_lyrics_cached(
            &self.client,
            &self.cache_dir,
            provider,
            source_id,
            title,
            artist.as_deref(),
            duration_secs,
        )?;
        let status = match result.status {
            LyricsStatus::Synced => "synced",
            LyricsStatus::Plain => "plain",
            LyricsStatus::Instrumental => "instrumental",
            LyricsStatus::NotFound => "not_found",
        };
        Ok(Some(GuestLyrics {
            status: status.to_owned(),
            source: result.source,
            track_name: result.track_name,
            artist_name: result.artist_name,
            lines: result
                .lines
                .into_iter()
                .map(|line| GuestLyricsLine {
                    time_secs: line.time_secs,
                    text: line.text,
                })
                .collect(),
        }))
    }
}

fn fetch_lyrics_cached(
    client: &Arc<Mutex<LyricsClient>>,
    cache_dir: &Path,
    provider: &str,
    source_id: &str,
    title: &str,
    artist: Option<&str>,
    duration_secs: Option<f64>,
) -> Result<LyricsResult, String> {
    let provider = provider.trim().to_ascii_lowercase();
    if provider.is_empty()
        || provider.chars().count() > 32
        || !provider
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err("invalid lyrics provider".to_owned());
    }
    let source_id = source_id.trim().to_owned();
    if source_id.is_empty()
        || source_id.chars().count() > 512
        || source_id.chars().any(char::is_control)
    {
        return Err("invalid lyrics source id".to_owned());
    }
    let title = title.trim().to_owned();
    if title.is_empty() || title.chars().count() > 300 || title.chars().any(char::is_control) {
        return Err("invalid lyrics title".to_owned());
    }
    let artist = artist
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if let Some(artist) = artist.as_deref()
        && (artist.chars().count() > 200 || artist.chars().any(char::is_control))
    {
        return Err("invalid lyrics artist".to_owned());
    }
    let duration_secs =
        duration_secs.filter(|value| value.is_finite() && *value > 0.0 && *value <= 3600.0);
    let artist = sanitize_artist_metadata(artist);
    let key = lyrics_cache_key(&provider, &source_id, artist.as_deref());
    let cache_path = lyrics_cache_path(cache_dir, &key);
    if let Some(cached) = read_cached_lyrics(&cache_path, &key) {
        return Ok(cached);
    }
    let mut client = client
        .lock()
        .map_err(|_| "lyrics client lock is poisoned".to_owned())?;
    let result = client
        .lookup(&title, artist.as_deref(), duration_secs)
        .map_err(|error| error.to_string())?;
    if let Err(error) = write_cached_lyrics(cache_dir, &key, &result) {
        eprintln!("lyrics cache write failed: {error}");
    }
    Ok(result)
}

fn read_cached_lyrics(cache_path: &Path, key: &str) -> Option<LyricsResult> {
    let text = fs::read_to_string(cache_path).ok()?;
    let cached: CachedLyrics = serde_json::from_str(&text).ok()?;
    if cached.key != key {
        return None;
    }
    let ttl = if cached.payload.status == LyricsStatus::NotFound {
        LYRICS_CACHE_MISS_TTL_SECS
    } else {
        LYRICS_CACHE_FOUND_TTL_SECS
    };
    if unix_secs_now().saturating_sub(cached.cached_at_secs) <= ttl {
        Some(cached.payload)
    } else {
        let _ = fs::remove_file(cache_path);
        None
    }
}

fn write_cached_lyrics(cache_dir: &Path, key: &str, payload: &LyricsResult) -> Result<(), String> {
    fs::create_dir_all(cache_dir).map_err(|error| format!("create lyrics cache dir: {error}"))?;
    let entry = CachedLyrics {
        key: key.to_owned(),
        cached_at_secs: unix_secs_now(),
        payload: payload.clone(),
    };
    let bytes =
        serde_json::to_vec(&entry).map_err(|error| format!("encode lyrics cache: {error}"))?;
    let cache_path = lyrics_cache_path(cache_dir, key);
    let temp_path = cache_dir.join(format!(
        ".lyrics-{}-{}.part",
        std::process::id(),
        unix_nanos_now()
    ));
    fs::write(&temp_path, bytes).map_err(|error| format!("write lyrics cache: {error}"))?;
    if let Err(error) = fs::rename(&temp_path, &cache_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!("rename lyrics cache: {error}"));
    }
    Ok(())
}

#[tauri::command]
async fn get_lyrics(
    state: State<'_, AppState>,
    provider: String,
    source_id: String,
    title: String,
    artist: Option<String>,
    duration_secs: Option<f64>,
) -> Result<LyricsResult, String> {
    let cache_dir = lyrics_cache_dir(&state);
    let client = Arc::clone(&state.lyrics);
    let party = Arc::clone(&state.party);
    let soundcloud = Arc::clone(&state.soundcloud);
    tauri::async_runtime::spawn_blocking(move || {
        let artist = sanitize_artist_metadata(artist).or_else(|| {
            let resolved =
                resolve_lyrics_artist(&party, &soundcloud, &provider, &source_id, &title);
            if let Some(resolved) = resolved.as_deref()
                && let Ok(mut party) = party.lock()
            {
                party.set_track_artist(&provider, &source_id, resolved);
            }
            resolved
        });
        fetch_lyrics_cached(
            &client,
            &cache_dir,
            &provider,
            &source_id,
            &title,
            artist.as_deref(),
            duration_secs,
        )
    })
    .await
    .map_err(|error| format!("lyrics task failed: {error}"))?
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
            provider_health: Arc::clone(&state.provider_health),
            settings: Arc::clone(&state.settings),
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
            provider_health: Arc::clone(&state.provider_health),
            settings: Arc::clone(&state.settings),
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
        clear_transition_override(&state);
        let mut controller = state.controller.lock().await;
        controller.active_playback_id = None;
        controller.handled_playback_id = None;
    } else {
        sync_transition_override(&state, &snapshot);
    }
    state.publish_snapshot(&snapshot);
    Ok(snapshot)
}

/// Builds the loopback party-screen URL (with the invite token fragment) served by the embedded
/// guest server, so the Master window displays the exact same `/screen` page as TVs and clients.
#[cfg(desktop)]
fn local_party_screen_url(info: &GuestServerInfo) -> Result<tauri::Url, String> {
    let fragment = info
        .invite_url
        .split_once('#')
        .map(|(_, fragment)| fragment)
        .unwrap_or("");
    let raw = format!(
        "{}/screen#{}",
        info.local_url.trim_end_matches('/'),
        fragment
    );
    raw.parse::<tauri::Url>()
        .map_err(|error| format!("invalid party screen URL: {error}"))
}

/// Opens (or focuses) the unique read-only party screen served by the embedded guest server.
#[cfg(desktop)]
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

#[cfg(not(desktop))]
#[tauri::command]
fn open_kiosk_window(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<(), String> {
    let _ = (state, app);
    Err("Party screen window is only available on desktop; open the party screen URL on another display.".to_owned())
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
        .map(|settings| {
            let mut settings = settings.clone();
            settings.search_duration_filter_minutes =
                clamp_search_duration_filter_minutes(settings.search_duration_filter_minutes);
            settings
        })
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
fn set_auto_dj_profile(state: State<'_, AppState>, profile: String) -> Result<AppSettings, String> {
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
fn set_search_duration_filter(
    state: State<'_, AppState>,
    enabled: bool,
    minutes: u32,
) -> Result<AppSettings, String> {
    let minutes = clamp_search_duration_filter_minutes(minutes);
    let updated = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        settings.search_duration_filter_enabled = enabled;
        settings.search_duration_filter_minutes = minutes;
        settings.clone()
    };
    persist_settings(&state);
    Ok(updated)
}

#[tauri::command]
fn set_reccobeats_enabled(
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
    // Apply immediately to idle lane engines; busy lanes re-sync this flag under the engine lock
    // before their next job so the command never waits on long work.
    try_update_analysis_reccobeats(&state, enabled);
    Ok(updated)
}

pub(crate) fn compile_target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("android", "aarch64") => "aarch64-linux-android",
        ("android", "arm") => "armv7-linux-androideabi",
        ("android", "x86_64") => "x86_64-linux-android",
        ("android", "x86") => "i686-linux-android",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        _ => "unsupported",
    }
}

#[cfg(target_os = "linux")]
const LINUX_DESKTOP_APP_ID: &str = "app.partyplayer.master";
#[cfg(target_os = "linux")]
const LINUX_ICON_NAME: &str = "party-player-master";

#[cfg(target_os = "linux")]
fn linux_desktop_exec(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('%', "%%");
    if raw
        .chars()
        .any(|ch| ch.is_whitespace() || matches!(ch, '"' | '\'' | '\\' | '$' | '`' | ';'))
    {
        let escaped = raw
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`");
        format!("\"{escaped}\"")
    } else {
        raw
    }
}

#[cfg(target_os = "linux")]
fn linux_desktop_entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Party Player\n\
         Comment=Democratic party music player — Master console\n\
         Exec={exec}\n\
         Icon={LINUX_ICON_NAME}\n\
         Terminal=false\n\
         Categories=AudioVideo;Audio;Music;\n\
         StartupWMClass={LINUX_DESKTOP_APP_ID}\n"
    )
}

#[cfg(target_os = "linux")]
fn write_linux_user_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    if fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes)?;
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_mode(0o644);
    fs::set_permissions(path, permissions)
}

/// Register the portable binary/AppImage in the user's XDG application and icon directories.
///
/// Raw AppImages and standalone binaries do not install desktop files or theme icons. Without
/// an entry whose filename matches the Wayland app id, compositors/taskbars show the generic
/// icon. The file is refreshed on each release launch so moving or updating the AppImage keeps
/// the launcher entry and icon valid.
#[cfg(target_os = "linux")]
fn register_linux_desktop_integration() {
    if cfg!(debug_assertions) || std::env::var_os("PARTY_PLAYER_NO_DESKTOP_INTEGRATION").is_some() {
        return;
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"));
    let executable = std::env::var_os("APPIMAGE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok());
    let Some(executable) = executable else {
        return;
    };

    let desktop_entry = linux_desktop_entry(&linux_desktop_exec(&executable));
    let icons: [(&str, &[u8]); 5] = [
        ("32x32", include_bytes!("../icons/32x32.png")),
        ("64x64", include_bytes!("../icons/64x64.png")),
        ("128x128", include_bytes!("../icons/128x128.png")),
        ("256x256", include_bytes!("../icons/256x256.png")),
        ("512x512", include_bytes!("../icons/512x512.png")),
    ];

    let result = (|| -> std::io::Result<()> {
        write_linux_user_file(
            &data_home
                .join("applications")
                .join(format!("{LINUX_DESKTOP_APP_ID}.desktop")),
            desktop_entry.as_bytes(),
        )?;
        for (size, bytes) in icons {
            write_linux_user_file(
                &data_home
                    .join("icons/hicolor")
                    .join(size)
                    .join("apps")
                    .join(format!("{LINUX_ICON_NAME}.png")),
                bytes,
            )?;
        }
        write_linux_user_file(
            &data_home
                .join("icons/hicolor/scalable/apps")
                .join(format!("{LINUX_ICON_NAME}.svg")),
            include_bytes!("../app-icon.svg"),
        )
    })();
    if let Err(error) = result {
        eprintln!("Linux desktop integration registration failed: {error}");
    }
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod linux_desktop_tests {
    use super::*;

    #[test]
    fn desktop_exec_quotes_spaces_and_escapes_field_codes() {
        assert_eq!(
            linux_desktop_exec(Path::new("/opt/Party Player.AppImage")),
            "\"/opt/Party Player.AppImage\""
        );
        assert_eq!(
            linux_desktop_exec(Path::new("/tmp/100%.AppImage")),
            "/tmp/100%%.AppImage"
        );
    }

    #[test]
    fn desktop_entry_matches_app_id_and_icon_name() {
        let entry = linux_desktop_entry("\"party-player-master\"");
        assert!(entry.contains("Exec=\"party-player-master\""));
        assert!(entry.contains("Icon=party-player-master"));
        assert!(entry.contains("StartupWMClass=app.partyplayer.master"));
    }

    #[test]
    fn bundled_icon_payloads_are_png() {
        for bytes in [
            include_bytes!("../icons/32x32.png").as_slice(),
            include_bytes!("../icons/64x64.png").as_slice(),
            include_bytes!("../icons/128x128.png").as_slice(),
            include_bytes!("../icons/256x256.png").as_slice(),
            include_bytes!("../icons/512x512.png").as_slice(),
        ] {
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    {
        // GTK 3 derives the Wayland app_id from the program name; keep it identical to the
        // desktop entry filename/StartupWMClass written by register_linux_desktop_integration.
        glib::set_prgname(Some(LINUX_DESKTOP_APP_ID));
        register_linux_desktop_integration();
    }
    let builder = tauri::Builder::default()
        .plugin(android_media::plugin())
        .plugin(android_update::plugin())
        .plugin(tauri_plugin_opener::init())
        .manage(update::PendingUpdate::default())
        .manage(AppState::new())
        .setup(|app| {
            #[cfg(desktop)]
            if let Err(error) = app
                .handle()
                .plugin(tauri_plugin_updater::Builder::new().build())
            {
                eprintln!("updater plugin initialization failed: {error}");
            }
            let state = app.state::<AppState>().inner().clone();
            let _ = state.app.set(app.handle().clone());
            #[cfg(target_os = "android")]
            {
                let action_state = state.clone();
                android_media::set_action_handler(move |action| {
                    let state = action_state.clone();
                    tauri::async_runtime::spawn(async move {
                        match action {
                            android_media::MediaAction::Play => state.audio.resume(),
                            android_media::MediaAction::Pause => state.audio.pause(),
                            android_media::MediaAction::Toggle => {
                                let status = state.audio.status();
                                if status.paused {
                                    state.audio.resume();
                                } else if status.playing {
                                    state.audio.pause();
                                }
                            }
                            android_media::MediaAction::Next => {
                                if let Err(error) = host_skip_action(&state).await {
                                    eprintln!("android media next failed: {error}");
                                }
                            }
                            android_media::MediaAction::Stop => {
                                cancel_active_download(&state);
                                clear_loading(&state);
                                state.audio.stop_with_fade(0.8);
                                let mut controller = state.controller.lock().await;
                                controller.active_playback_id = None;
                                controller.handled_playback_id = None;
                                drop(controller);
                                android_media::stop();
                                return;
                            }
                        }
                        android_media::sync_playback(&android_media_state(&state));
                    });
                });
            }
            #[cfg(desktop)]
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
            configure_analysis_engines(&state, &models_dir);
            let settings_path = cache_root.join("settings.json");
            if let Ok(text) = fs::read_to_string(&settings_path)
                && let Ok(loaded) = serde_json::from_str::<AppSettings>(&text)
            {
                if let Ok(mut settings) = state.settings.lock() {
                    *settings = loaded.clone();
                }
                configure_analysis_reccobeats(&state, loaded.reccobeats_enabled);
            }
            let _ = state.settings_path.set(settings_path);
            let _ = state.cache_dir.set(cache_dir);
            let _ = state.thumbnail_dir.set(thumbnail_dir);

            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| cache_root.clone());
            if let Err(error) = fs::create_dir_all(&app_data_dir) {
                eprintln!(
                    "history data dir unavailable: {}",
                    truncate_error_detail(&error.to_string(), ERROR_DETAIL_MAX_CHARS)
                );
            }
            let history_path = app_data_dir.join("history.json");
            let loaded_history = load_history_file(&history_path);
            if let Ok(mut history) = state.history.lock() {
                *history = loaded_history;
            }
            let _ = state.history_path.set(history_path);

            let likes_path = app_data_dir.join("likes.json");
            let loaded_likes = load_likes_file(&likes_path);
            if let Ok(mut likes) = state.likes.lock() {
                *likes = loaded_likes.clone();
            }
            let _ = state.likes_path.set(likes_path);
            if let Err(error) = with_party(&state, |party| {
                party.seed_track_likes(loaded_likes.clone());
                Ok(())
            }) {
                eprintln!(
                    "likes seed failed: {}",
                    truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
                );
            }

            let analysis_store_dir = app_data_dir.join("analysis");
            if let Err(error) = fs::create_dir_all(&analysis_store_dir) {
                eprintln!(
                    "analysis store dir unavailable: {}",
                    truncate_error_detail(&error.to_string(), ERROR_DETAIL_MAX_CHARS)
                );
            }
            let _ = state.analysis_store_dir.set(analysis_store_dir);

            // Apply any persisted analysis sidecars for cached queue candidates immediately.
            let _ = preload_cached_analyses(&state);

            // Warm Beat This!/PANNs models in the background as soon as the app starts so the
            // first queued track does not pay model download/load latency. Warmup uses the
            // primary lane; secondary lanes load cached models on demand.
            spawn_model_warmup(state.clone());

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
            tauri::async_runtime::spawn(provider_probe_loop(state.clone()));
            tauri::async_runtime::spawn(prefetch_loop(state));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            get_history,
            toggle_current_like,
            get_provider_health,
            check_provider_health,
            get_playback_status,
            get_track_insights,
            analyze_track_now,
            get_transition_options,
            set_transition_override,
            get_lyrics,
            get_runtime_status,
            start_party,
            stop_party,
            pause_playback,
            resume_playback,
            skip_current,
            moderate_skip_current,
            set_playback_volume,
            seek_playback,
            get_current_waveform,
            open_skip_vote,
            request_skip_vote,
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
            set_search_duration_filter,
            update::check_for_update,
            update::install_self_update,
            update::download_and_install_android_update,
            update::open_update_url,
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
        let dir =
            std::env::temp_dir().join(format!("party-player-master-{tag}-{}", std::process::id()));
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

        let first = load_or_compute_waveform(&audio, None, None).expect("compute waveform");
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
        fs::write(
            &sidecar,
            serde_json::to_string(&stale).expect("serialize stale"),
        )
        .expect("write");
        let second =
            load_or_compute_waveform(&audio, None, None).expect("recompute stale waveform");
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
        fs::write(
            &sidecar,
            serde_json::to_string(&zeroed).expect("serialize zeroed"),
        )
        .expect("write");
        let third =
            load_or_compute_waveform(&audio, None, None).expect("recompute zeroed waveform");
        assert_eq!(third.peaks, first.peaks);
        assert!(valid_waveform_peaks(&third.peaks));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_dj_plan_handles_off_smooth_smart_and_smart_intro_cut() {
        let state = AppState::new();
        let dir = temp_dir("auto-dj-plan");
        state.cache_dir.set(dir.clone()).expect("cache dir once");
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
            records.insert("youtube:aaaaaaaaaaa".to_owned(), make_record(120.0, 2.0));
            records.insert("youtube:bbbbbbbbbbb".to_owned(), make_record(122.0, 0.0));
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
    fn host_skip_vote_uses_ordinary_ballot_and_moderation_override_is_audited() {
        let state = AppState::new();
        let host = state.host_participant.clone();
        let (skip, snapshot_after_override) = {
            let mut party = state.party.lock().expect("party");
            let alice = party.request_join("Alice").expect("join").participant;
            party
                .submit_external_proposal(&host, "Demo Track", "youtube", "demo")
                .expect("proposal");
            party.auto_advance().expect("advance").expect("turn");

            // Host is an ordinary voter: 1 yes out of 2 eligible stays open.
            let outcome = party
                .request_skip_vote(&host, 60.0)
                .expect("host skip vote");
            assert_eq!(outcome, VoteOutcome::Open);
            let skip = party.snapshot().skip.expect("skip view");
            assert!(skip.open);
            assert_eq!(skip.yes_votes, 1);
            assert_eq!(skip.no_votes, 0);
            assert_eq!(skip.eligible_voters, 2);
            assert_eq!(skip.host_vote, Some(SkipVoteChoice::Yes));

            let duplicate = party.request_skip_vote(&host, 60.0).unwrap_err();
            assert!(matches!(
                duplicate,
                party_node::ServiceError::Vote(party_core::VoteError::AlreadyVoted(_))
            ));

            // Alice's Yes passes the motion; the host is not a privileged voter.
            assert_eq!(
                party
                    .cast_vote(&alice, SkipVoteChoice::Yes)
                    .expect("alice yes"),
                VoteOutcome::Passed
            );

            // Moderation override is a separate path that force-skips and audits HostOverride.
            party.host_skip_current().expect("force skip");
            (skip, party.snapshot())
        };
        assert_eq!(skip.host_vote, Some(SkipVoteChoice::Yes));
        assert!(snapshot_after_override.current_playback.is_none());
        assert!(snapshot_after_override.skip.is_none());
        assert!(snapshot_after_override.audit.iter().any(|entry| matches!(
            &entry.event,
            party_core::AuditEvent::HostOverride {
                action: party_core::HostOverride::SkipCurrent
            }
        )));
    }

    #[cfg(desktop)]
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

    #[test]
    fn analysis_errors_are_cleaned_to_short_friendly_messages() {
        assert_eq!(
            clean_analysis_error(party_analysis::ANALYSIS_CANCELLED_ERROR),
            "Analysis cancelled"
        );
        assert_eq!(
            clean_analysis_error("analysis decode failed: opus decode failed: huge raw detail"),
            "Couldn't decode audio for analysis"
        );
        assert_eq!(
            clean_analysis_error("local analysis panicked"),
            "Analysis failed"
        );
        let long = clean_analysis_error(&format!("decode failed: {}", "x".repeat(10_000)));
        assert!(long.len() < 64, "friendly error must stay short: {long}");
    }

    #[test]
    fn analysis_lanes_track_slots_and_cancel_each_other() {
        let state = AppState::new();
        {
            let lanes = lock_analysis_lanes(&state);
            assert_eq!(lanes.len(), ANALYSIS_LANE_COUNT);
        }
        assert_eq!(state.heavy_cpu.available_permits(), ANALYSIS_LANE_COUNT);
        let first = Arc::new(AtomicBool::new(false));
        let second = Arc::new(AtomicBool::new(false));
        assert!(try_begin_analysis_lane(
            &state,
            0,
            Some(track_key("youtube", "a")),
            ANALYSIS_JOB_TIMEOUT,
            Arc::clone(&first),
        ));
        assert!(!try_begin_analysis_lane(
            &state,
            0,
            Some(track_key("youtube", "b")),
            ANALYSIS_JOB_TIMEOUT,
            Arc::clone(&first),
        ));
        assert_eq!(
            analysis_running_keys(&state),
            HashSet::from([track_key("youtube", "a")])
        );
        if ANALYSIS_LANE_COUNT > 1 {
            assert!(try_begin_analysis_lane(
                &state,
                1,
                Some(track_key("youtube", "c")),
                ANALYSIS_JOB_TIMEOUT,
                Arc::clone(&second),
            ));
        }
        // Finishing a stale token must not release an active lane slot.
        assert!(!finish_analysis_lane(&state, 0, &second));
        // A job whose key is no longer current/pending gets cooperatively cancelled.
        let _ = check_analysis_lanes(&state, &HashSet::new(), std::time::Instant::now());
        assert!(first.load(Ordering::SeqCst));
        cancel_active_analysis(&state);
        assert!(first.load(Ordering::SeqCst));
        if ANALYSIS_LANE_COUNT > 1 {
            assert!(second.load(Ordering::SeqCst));
            assert!(!finish_analysis_lane(&state, 1, &second));
        }
        assert!(!finish_analysis_lane(&state, 0, &first));
        assert!(analysis_running_keys(&state).is_empty());
    }

    #[test]
    fn analysis_watchdog_marks_timeout_error_removes_inflight_and_retries_once() {
        let state = AppState::new();
        let key = track_key("youtube", "stall");
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(try_begin_analysis_lane(
            &state,
            0,
            Some(key.clone()),
            ANALYSIS_JOB_TIMEOUT,
            Arc::clone(&cancel),
        ));
        state.analysis_inflight.lock().expect("inflight").insert(
            key.clone(),
            AnalysisProgress {
                stage: "rhythm".to_owned(),
                progress: 0.6,
            },
        );
        // Pretend the lane has been running past the watchdog limit.
        {
            let mut lanes = lock_analysis_lanes(&state);
            lanes[0].worker.started_at = Some(
                std::time::Instant::now()
                    .checked_sub(ANALYSIS_JOB_TIMEOUT + Duration::from_secs(1))
                    .expect("past instant"),
            );
        }
        let candidates = HashSet::from([key.clone()]);
        let now = std::time::Instant::now();
        assert!(check_analysis_lanes(&state, &candidates, now));
        assert!(cancel.load(Ordering::SeqCst));
        assert!(
            !state
                .analysis_inflight
                .lock()
                .expect("inflight")
                .contains_key(&key)
        );
        assert_eq!(
            state
                .analysis_errors
                .lock()
                .expect("errors")
                .get(&key)
                .map(String::as_str),
            Some(ANALYSIS_TIMED_OUT_ERROR)
        );
        let retry_due = {
            let retry = state.analysis_retry.lock().expect("retry");
            retry
                .get(&key)
                .and_then(|entry| entry.retry_at)
                .expect("retry scheduled")
        };
        assert!(retry_due >= now + ANALYSIS_TIMEOUT_RETRY_DELAY - Duration::from_secs(1));
        // Timing out a second time never schedules another automatic retry.
        let later = now + ANALYSIS_TIMEOUT_RETRY_DELAY + Duration::from_secs(1);
        {
            let mut lanes = lock_analysis_lanes(&state);
            lanes[0].worker.timed_out = false;
            lanes[0].worker.started_at =
                Some(later - ANALYSIS_JOB_TIMEOUT - Duration::from_secs(1));
        }
        assert!(check_analysis_lanes(&state, &candidates, later));
        assert!(
            state
                .analysis_retry
                .lock()
                .expect("retry")
                .get(&key)
                .is_some_and(|entry| entry.retry_at.is_none())
        );
        let _ = finish_analysis_lane(&state, 0, &cancel);
    }

    #[test]
    fn analysis_priority_prefers_current_active_new_other_rounds() {
        let state = AppState::new();
        let host = state.host_participant.clone();
        let snapshot = {
            let mut party = state.party.lock().expect("party");
            party
                .submit_external_proposal(&host, "Current", "youtube", "currentid")
                .expect("current proposal");
            party.auto_advance().expect("advance").expect("turn");
            let mut snapshot = party.snapshot();
            let make_proposal =
                |title: &str, source: &str, round: u32, seq: u64| party_node::PendingProposalView {
                    participant: host.clone(),
                    display_name: "Host".to_owned(),
                    proposal_id: ProposalId::new(title),
                    title: title.to_owned(),
                    submitted_seq: seq,
                    provider: "youtube".to_owned(),
                    source_id: source.to_owned(),
                    played_count: 0,
                    round,
                    bpm: None,
                    style_tags: Vec::new(),
                    analysis_confidence: 0.0,
                };
            snapshot.current_round = Some(party_core::Round {
                number: 2,
                eligible_order: vec![host.clone()],
            });
            snapshot.pending_proposals = vec![
                make_proposal("Active A", "activea", 2, 10),
                make_proposal("Active B", "activeb", 2, 11),
                make_proposal("Future Old", "futureold", 4, 5),
                make_proposal("Future New", "futurenew", 4, 9),
                make_proposal("Earlier", "earlier", 1, 20),
            ];
            snapshot
        };
        let order: Vec<String> = analysis_candidate_order(&snapshot)
            .into_iter()
            .map(|candidate| track_key(&candidate.provider, &candidate.source_id))
            .collect();
        assert_eq!(
            order,
            vec![
                "youtube:currentid",
                "youtube:activea",
                "youtube:activeb",
                "youtube:futurenew",
                "youtube:futureold",
                "youtube:earlier",
            ]
        );
    }

    #[test]
    fn preload_applies_valid_sidecar_and_rejects_stale_size() {
        let state = AppState::new();
        let dir = temp_dir("analysis-preload");
        let cache_dir = dir.join("audio");
        let store_dir = dir.join("store");
        fs::create_dir_all(&cache_dir).expect("audio dir");
        fs::create_dir_all(&store_dir).expect("store dir");
        state.cache_dir.set(cache_dir.clone()).expect("cache dir");
        state
            .analysis_store_dir
            .set(store_dir)
            .expect("analysis store dir");
        let audio_path = cache_dir.join("dQw4w9WgXcQ.webm");
        fs::write(&audio_path, b"audio-bytes").expect("cached audio");
        let data = TrackAnalysisData {
            file_size: b"audio-bytes".len() as u64,
            duration_secs: 120.0,
            bpm: Some(124.0),
            source: "local".to_owned(),
            confidence: 0.8,
            ..TrackAnalysisData::default()
        };
        // Valid sidecar next to the cached audio file.
        fs::write(
            party_analysis::sidecar_path(&audio_path),
            serde_json::to_string(&data).expect("serialize sidecar"),
        )
        .expect("write sidecar");
        assert!(try_preload_cached_analysis(
            &state,
            "youtube",
            "dQw4w9WgXcQ"
        ));
        let key = track_key("youtube", "dQw4w9WgXcQ");
        assert!(
            state
                .analysis_local_done
                .lock()
                .expect("done")
                .contains(&key)
        );
        assert!(
            state
                .analysis_meta_attempted
                .lock()
                .expect("attempted")
                .contains(&key)
        );
        assert_eq!(
            state
                .analysis_records
                .lock()
                .expect("records")
                .get(&key)
                .and_then(|record| record.bpm),
            Some(124.0)
        );
        let mirror = analysis_store_sidecar_path(
            state.analysis_store_dir.get().expect("store"),
            "youtube",
            "dQw4w9WgXcQ",
        );
        assert!(mirror.exists());
        // A second preload is a no-op once recorded/done.
        assert!(!try_preload_cached_analysis(
            &state,
            "youtube",
            "dQw4w9WgXcQ"
        ));

        // Store-sidecar path also works, but only when the file size matches.
        let other_audio = cache_dir.join("bbbbbbbbbbb.webm");
        fs::write(&other_audio, b"x").expect("other audio");
        let store_sidecar = analysis_store_sidecar_path(
            state.analysis_store_dir.get().expect("store"),
            "youtube",
            "bbbbbbbbbbb",
        );
        let stale = TrackAnalysisData {
            file_size: 999,
            duration_secs: 60.0,
            bpm: Some(100.0),
            source: "local".to_owned(),
            ..TrackAnalysisData::default()
        };
        fs::write(
            &store_sidecar,
            serde_json::to_string(&stale).expect("serialize stale"),
        )
        .expect("write stale");
        assert!(!try_preload_cached_analysis(
            &state,
            "youtube",
            "bbbbbbbbbbb"
        ));
        let valid = TrackAnalysisData {
            file_size: 1,
            duration_secs: 60.0,
            bpm: Some(101.0),
            source: "local".to_owned(),
            ..TrackAnalysisData::default()
        };
        fs::write(
            &store_sidecar,
            serde_json::to_string(&valid).expect("serialize valid"),
        )
        .expect("write valid");
        assert!(try_preload_cached_analysis(
            &state,
            "youtube",
            "bbbbbbbbbbb"
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delayed_attach_criteria_respects_lead_and_passed_window() {
        assert_eq!(
            mix_attach_decision(0.0, 60.0, 62.0),
            MixAttachDecision::Wait
        );
        assert_eq!(
            mix_attach_decision(51.9, 60.0, 62.0),
            MixAttachDecision::Wait
        );
        assert_eq!(
            mix_attach_decision(52.0, 60.0, 62.0),
            MixAttachDecision::Attach
        );
        assert_eq!(
            mix_attach_decision(61.0, 60.0, 62.0),
            MixAttachDecision::Attach
        );
        assert_eq!(
            mix_attach_decision(61.95, 60.0, 62.0),
            MixAttachDecision::WindowPassed
        );
        // Lead time clamps at zero for early mixes.
        assert_eq!(
            mix_attach_decision(0.0, 3.0, 4.0),
            MixAttachDecision::Attach
        );
    }

    fn sample_planned_mix(next_source: &str, failed: bool) -> PlannedMix {
        PlannedMix {
            next_key: ("youtube".to_owned(), next_source.to_owned()),
            next_path: PathBuf::from(format!("{next_source}.webm")),
            decision: TransitionDecision {
                style: TransitionStyle::FadeOutIn,
                outgoing_start_secs: 10.0,
                outgoing_end_secs: 12.0,
                incoming_play_at_secs: 10.0,
                incoming_start_secs: 0.0,
                overlap_secs: 0.0,
                fade_in_secs: 1.5,
                fade_out_secs: 2.0,
                crossfade_bars: None,
                effects: Vec::new(),
                score: 0,
                reasons: Vec::new(),
            },
            options: Vec::new(),
            forced_style: None,
            attached: false,
            failed,
            failure_reason: if failed {
                Some("old failure".to_owned())
            } else {
                None
            },
        }
    }

    #[test]
    fn seek_clears_current_and_failed_plans_but_keeps_override() {
        let state = AppState::new();
        let (_snapshot, playback) = test_snapshot_with_next(&state, "aaaaaaaaaaa", "bbbbbbbbbbb");
        store_auto_dj_plan(
            &state,
            playback.playback_id.as_str(),
            sample_planned_mix("bbbbbbbbbbb", false),
        );
        store_auto_dj_plan(
            &state,
            "other-playback",
            sample_planned_mix("ccccccccccc", true),
        );
        {
            let mut guard = state.transition_override.lock().expect("override");
            *guard = Some((
                track_key("youtube", "bbbbbbbbbbb"),
                TransitionStyle::FadeOutIn,
            ));
        }
        clear_auto_dj_plans_for_seek(&state, Some(playback.playback_id.as_str()));
        assert!(current_auto_dj_plan(&state, playback.playback_id.as_str()).is_none());
        assert!(current_auto_dj_plan(&state, "other-playback").is_none());
        assert!(
            state
                .transition_override
                .lock()
                .expect("override")
                .is_some()
        );
    }

    #[test]
    fn incoming_seek_sync_promotes_planned_next_track_and_clears_state() {
        let state = AppState::new();
        let (_snapshot, playback) = test_snapshot_with_next(&state, "aaaaaaaaaaa", "bbbbbbbbbbb");
        let old_id = playback.playback_id.as_str().to_owned();
        store_auto_dj_plan(&state, &old_id, sample_planned_mix("bbbbbbbbbbb", false));
        store_auto_dj_plan(
            &state,
            "other-playback",
            sample_planned_mix("ccccccccccc", true),
        );
        {
            let mut guard = state.transition_override.lock().expect("override");
            *guard = Some((
                track_key("youtube", "bbbbbbbbbbb"),
                TransitionStyle::FadeOutIn,
            ));
        }
        let planned_next = current_auto_dj_plan(&state, &old_id).map(|plan| plan.next_key);
        let dir = temp_dir("incoming-seek-sync");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/party-audio/tests/fixtures/opus_stereo_tone.webm");
        let incoming_path = dir.join("bbbbbbbbbbb.webm");
        fs::copy(&fixture, &incoming_path).expect("copy fixture");
        tauri::async_runtime::block_on(sync_party_after_incoming_seek(
            &state,
            &old_id,
            planned_next,
            &incoming_path,
        ))
        .expect("sync incoming seek");
        let snapshot = current_party_snapshot(&state).expect("snapshot");
        let next = snapshot.current_playback.expect("promoted playback");
        assert_eq!(next.source_id, "bbbbbbbbbbb");
        assert_ne!(next.playback_id.as_str(), old_id);
        assert!(current_auto_dj_plan(&state, &old_id).is_none());
        assert!(current_auto_dj_plan(&state, "other-playback").is_none());
        assert!(
            state
                .transition_override
                .lock()
                .expect("override")
                .is_none()
        );
        {
            let controller = tauri::async_runtime::block_on(state.controller.lock());
            assert_eq!(
                controller.active_playback_id.as_deref(),
                Some(next.playback_id.as_str())
            );
            assert_eq!(
                controller.handled_playback_id.as_deref(),
                Some(next.playback_id.as_str())
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn waveform_task_does_not_wait_for_analysis_cpu_permits() {
        let state = AppState::new();
        let dir = temp_dir("waveform-no-cpu-wait");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio = dir.join("tone.webm");
        fs::copy(&fixture, &audio).expect("copy fixture");
        let playback_id = {
            let mut party = state.party.lock().expect("party");
            let host = state.host_participant.clone();
            party
                .submit_external_proposal(&host, "Tone", "youtube", "dQw4w9WgXcQ")
                .expect("proposal");
            party.auto_advance().expect("advance").expect("turn");
            party
                .snapshot()
                .current_playback
                .expect("current")
                .playback_id
                .to_string()
        };
        reset_waveform(&state, &playback_id);
        let mut held_permits = Vec::new();
        for _ in 0..ANALYSIS_LANE_COUNT {
            held_permits.push(
                state
                    .heavy_cpu
                    .clone()
                    .try_acquire_owned()
                    .expect("analysis permit"),
            );
        }
        spawn_waveform_task(&state, &audio, &playback_id, Some(1.0));
        let status = tauri::async_runtime::block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
            loop {
                let status = state.waveform.lock().expect("waveform").status.clone();
                if status != "loading" {
                    break status;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "waveform waited behind analysis permits"
                );
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        });
        assert_eq!(status, "ready");
        drop(held_permits);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn waveform_timeout_marks_current_playback_and_rejects_stale_updates() {
        let state = AppState::new();
        reset_waveform(&state, "pb-current");
        let generation = next_waveform_generation(&state);
        {
            let mut waveform = state.waveform.lock().expect("waveform");
            waveform.peaks = vec![0.5; WAVEFORM_BINS];
            waveform.ready = true;
            waveform.duration_secs = Some(10.0);
            waveform.status = "loading".to_owned();
        }
        let dto = mark_waveform_unavailable(
            &state,
            "pb-current",
            generation,
            WAVEFORM_TIMEOUT_ERROR,
            Some(42.0),
        )
        .expect("current playback timeout update");
        assert_eq!(dto.playback_id.as_deref(), Some("pb-current"));
        assert_eq!(dto.status, "unavailable");
        assert!(!dto.ready);
        assert!(dto.peaks.is_empty());
        assert_eq!(dto.duration_secs, Some(42.0));
        assert_eq!(dto.error.as_deref(), Some(WAVEFORM_TIMEOUT_ERROR));

        // Stale generations and playback ids must not overwrite newer state.
        let newer_generation = next_waveform_generation(&state);
        assert!(
            mark_waveform_unavailable(&state, "pb-current", generation, "stale generation", None,)
                .is_none()
        );
        assert!(
            mark_waveform_unavailable(
                &state,
                "pb-other",
                newer_generation,
                "stale playback",
                None,
            )
            .is_none()
        );
        let waveform = state.waveform.lock().expect("waveform");
        assert_eq!(waveform.playback_id.as_deref(), Some("pb-current"));
        assert_eq!(waveform.status, "unavailable");
        assert_eq!(waveform.error.as_deref(), Some(WAVEFORM_TIMEOUT_ERROR));
        assert_eq!(waveform.duration_secs, Some(42.0));
    }

    #[test]
    fn waveform_reset_invalidates_inflight_generation() {
        let state = AppState::new();
        let generation = next_waveform_generation(&state);
        assert!(waveform_generation_is_current(&state, generation));
        reset_waveform(&state, "pb-next");
        assert!(!waveform_generation_is_current(&state, generation));
        assert!(
            mark_waveform_unavailable(&state, "pb-next", generation, "stale result", None)
                .is_none()
        );
        let waveform = state.waveform.lock().expect("waveform");
        assert_eq!(waveform.playback_id.as_deref(), Some("pb-next"));
        assert_eq!(waveform.status, "loading");
    }

    #[test]
    fn lyrics_cache_key_version_ignores_legacy_entries_and_keeps_ttl_metadata() {
        let dir = temp_dir("lyrics-cache-version");
        let payload = LyricsResult {
            status: LyricsStatus::Plain,
            source: "LRCLIB".to_owned(),
            track_name: Some("La Confession".to_owned()),
            artist_name: Some("Artist".to_owned()),
            lines: Vec::new(),
        };
        let legacy_key = "youtube:legacy-video".to_owned();
        let legacy_path = lyrics_cache_path(&dir, &legacy_key);
        write_cached_lyrics(&dir, &legacy_key, &payload).expect("write legacy lyrics cache");
        assert_eq!(
            read_cached_lyrics(&legacy_path, &legacy_key),
            Some(payload.clone())
        );

        let key = lyrics_cache_key("youtube", "legacy-video", None);
        assert!(key.starts_with(LYRICS_CACHE_VERSION));
        assert_ne!(key, legacy_key);
        let path = lyrics_cache_path(&dir, &key);
        assert_ne!(path, legacy_path);
        assert!(read_cached_lyrics(&path, &key).is_none());
        assert!(read_cached_lyrics(&legacy_path, &key).is_none());

        write_cached_lyrics(&dir, &key, &payload).expect("write versioned lyrics cache");
        let entry: CachedLyrics =
            serde_json::from_str(&fs::read_to_string(&path).expect("read versioned lyrics cache"))
                .expect("parse versioned lyrics cache");
        assert_eq!(entry.key, key);
        assert!(entry.cached_at_secs > 0);
        assert_eq!(read_cached_lyrics(&path, &key), Some(payload));
        let _ = fs::remove_dir_all(&dir);
    }

    fn sample_history_entry(index: u64) -> TrackHistoryEntryDto {
        TrackHistoryEntryDto {
            id: format!("{index}-0-playback-{index}"),
            played_at_secs: 1_700_000_000 + index,
            playback_id: format!("playback-{index}"),
            round: 1,
            participant: "host".to_owned(),
            display_name: Some("Host".to_owned()),
            title: format!("Track {index}"),
            provider: "soundcloud".to_owned(),
            source_id: format!("{}", 10_000 + index),
            artist: Some(format!("Artist {index}")),
            cached: index % 2 == 0,
            outcome: "completed".to_owned(),
            liked: false,
            like_count: 0,
            skip_yes: None,
            skip_no: None,
            skip_eligible: None,
        }
    }

    #[test]
    fn history_dto_contract_and_file_round_trip_caps_entries() {
        let dir = temp_dir("history-persist");
        let path = dir.join("nested").join("history.json");
        let sample = sample_history_entry(0);
        let value = serde_json::to_value(&sample).expect("serialize history dto");
        let object = value.as_object().expect("history dto object");
        let mut keys: Vec<&str> = object.keys().map(|key| key.as_str()).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "artist",
                "cached",
                "display_name",
                "id",
                "like_count",
                "liked",
                "outcome",
                "participant",
                "playback_id",
                "played_at_secs",
                "provider",
                "round",
                "skip_eligible",
                "skip_no",
                "skip_yes",
                "source_id",
                "title",
            ]
        );

        let entries: Vec<_> = (0..MAX_HISTORY_ENTRIES as u64 + 5)
            .map(sample_history_entry)
            .collect();
        save_history_file(&path, &entries).expect("save history");
        let loaded = load_history_file(&path);
        assert_eq!(loaded.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(loaded[0], entries[0]);
        assert_eq!(
            loaded.last().expect("last entry"),
            &entries[MAX_HISTORY_ENTRIES - 1]
        );
        let leftovers: Vec<_> = fs::read_dir(path.parent().expect("parent"))
            .expect("read history dir")
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".part"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );

        fs::write(&path, b"not json").expect("write corrupt history");
        assert!(load_history_file(&path).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_old_entries_load_with_migration_defaults() {
        let dir = temp_dir("history-migration");
        let path = dir.join("history.json");
        let legacy = serde_json::json!([{
            "id": "1-0-playback-1",
            "played_at_secs": 1_700_000_000u64,
            "playback_id": "playback-1",
            "round": 1,
            "participant": "host",
            "display_name": "Host",
            "title": "Legacy",
            "provider": "youtube",
            "source_id": "dQw4w9WgXcQ",
            "cached": true,
        }]);
        fs::write(&path, serde_json::to_vec(&legacy).expect("encode legacy"))
            .expect("write legacy history");
        let loaded = load_history_file(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].outcome, "completed");
        assert_eq!(loaded[0].artist, None);
        assert!(!loaded[0].liked);
        assert_eq!(loaded[0].like_count, 0);
        assert_eq!(loaded[0].skip_yes, None);
        assert_eq!(loaded[0].skip_no, None);
        assert_eq!(loaded[0].skip_eligible, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn likes_file_round_trips_and_tolerates_missing_or_corrupt() {
        let dir = temp_dir("likes-file");
        let path = dir.join("nested").join("likes.json");
        assert!(load_likes_file(&path).is_empty());
        let mut likes = BTreeMap::new();
        likes.insert(
            track_key("youtube", "dQw4w9WgXcQ"),
            vec!["alice".to_owned(), "host".to_owned()],
        );
        save_likes_file(&path, &likes).expect("save likes");
        assert_eq!(load_likes_file(&path), likes);
        let leftovers: Vec<_> = fs::read_dir(path.parent().expect("parent"))
            .expect("read likes dir")
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".part"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
        fs::write(&path, b"{broken").expect("write corrupt likes");
        assert!(load_likes_file(&path).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_sync_updates_outcomes_skip_details_and_like_counts() {
        let state = AppState::new();
        let dir = temp_dir("history-outcomes");
        let cache_dir = dir.join("audio");
        fs::create_dir_all(&cache_dir).expect("create audio cache");
        state.cache_dir.set(cache_dir).expect("cache dir");
        state
            .history_path
            .set(dir.join("history.json"))
            .expect("history path");
        state
            .likes_path
            .set(dir.join("likes.json"))
            .expect("likes path");
        let host = state.host_participant.clone();
        let (playback_id, alice) = {
            let mut party = state.party.lock().expect("party");
            let alice = party.request_join("Alice").expect("join").participant;
            party
                .submit_external_proposal_with_artist(
                    &host,
                    "Liked",
                    "youtube",
                    "dQw4w9WgXcQ",
                    Some("Liked Artist"),
                )
                .expect("proposal");
            party.auto_advance().expect("advance").expect("turn");
            let playback_id = party
                .snapshot()
                .current_playback
                .expect("current")
                .playback_id
                .to_string();
            party
                .toggle_track_like(&alice, "youtube", "dQw4w9WgXcQ")
                .expect("like");
            (playback_id, alice)
        };
        assert!(sync_likes_state(&state));
        let synced = sync_history_state(&state);
        assert_eq!(synced.len(), 1);
        assert_eq!(synced[0].playback_id, playback_id);
        assert_eq!(synced[0].outcome, "playing");
        assert_eq!(synced[0].artist.as_deref(), Some("Liked Artist"));
        assert!(synced[0].liked);
        assert_eq!(synced[0].like_count, 1);
        assert_eq!(
            load_likes_file(&dir.join("likes.json"))
                .get("youtube:dQw4w9WgXcQ")
                .cloned(),
            Some(vec![alice.as_str().to_owned()])
        );

        // Passing a skip vote updates outcome and vote details on the already-recorded entry.
        {
            let mut party = state.party.lock().expect("party");
            assert_eq!(
                party.request_skip_vote(&alice, 0.0).expect("request skip"),
                VoteOutcome::Open
            );
            assert_eq!(
                party
                    .cast_vote(&host, SkipVoteChoice::Yes)
                    .expect("host yes"),
                VoteOutcome::Passed
            );
            party.consume_passed_skip().expect("consume skip");
        }
        let skipped = sync_history_state(&state);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].outcome, "skipped_by_vote");
        assert_eq!(skipped[0].skip_yes, Some(2));
        assert_eq!(skipped[0].skip_no, Some(0));
        assert_eq!(skipped[0].skip_eligible, Some(2));

        // A failed playback records outcome "failed" and never as completed.
        {
            let mut party = state.party.lock().expect("party");
            party
                .submit_external_proposal(&host, "Failed", "youtube", "aaaaaaaaaaa")
                .expect("second proposal");
            party.auto_advance().expect("advance").expect("turn");
            let failed_id = party
                .snapshot()
                .current_playback
                .expect("current")
                .playback_id
                .clone();
            assert!(party.mark_playback_failed(&failed_id));
        }
        let failed = sync_history_state(&state);
        assert_eq!(failed.len(), 2);
        assert_eq!(failed[0].outcome, "failed");
        assert!(!failed[0].liked);
        assert_eq!(failed[0].like_count, 0);
        let persisted = load_history_file(&dir.join("history.json"));
        assert_eq!(persisted[0].outcome, "failed");
        assert_eq!(persisted[1].outcome, "skipped_by_vote");
        assert_eq!(persisted[1].artist.as_deref(), Some("Liked Artist"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn likes_seed_and_toggle_helpers_stay_consistent() {
        let state = AppState::new();
        let dir = temp_dir("likes-seed");
        state
            .likes_path
            .set(dir.join("likes.json"))
            .expect("likes path");
        {
            let mut party = state.party.lock().expect("party");
            party.seed_track_likes([(
                track_key("youtube", "seed"),
                vec!["alice".to_owned(), "host".to_owned()],
            )]);
            assert_eq!(party.like_count("youtube", "seed"), 2);
            assert_eq!(
                party
                    .track_likers("youtube", "seed")
                    .into_iter()
                    .map(|participant| participant.as_str().to_owned())
                    .collect::<Vec<_>>(),
                vec!["alice".to_owned(), "host".to_owned()]
            );
        }
        let host = state.host_participant.clone();
        let snapshot = with_party(&state, |party| {
            party.toggle_track_like(&host, "youtube", "seed")?;
            Ok(())
        })
        .expect("toggle");
        assert_eq!(snapshot.current_playback, None);
        assert!(sync_likes_state(&state));
        assert_eq!(
            state
                .likes
                .lock()
                .expect("likes")
                .get("youtube:seed")
                .cloned(),
            Some(vec!["alice".to_owned()])
        );
        assert_eq!(
            load_likes_file(&dir.join("likes.json"))
                .get("youtube:seed")
                .cloned(),
            Some(vec!["alice".to_owned()])
        );
        assert!(!sync_likes_state(&state));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_sync_updates_likes_on_existing_records() {
        let state = AppState::new();
        let dir = temp_dir("history-like-update");
        let cache_dir = dir.join("audio");
        fs::create_dir_all(&cache_dir).expect("create audio cache");
        state.cache_dir.set(cache_dir).expect("cache dir");
        state
            .history_path
            .set(dir.join("history.json"))
            .expect("history path");
        let mut record = sample_history_entry(0);
        record.provider = "youtube".to_owned();
        record.source_id = "dQw4w9WgXcQ".to_owned();
        if let Ok(mut history) = state.history.lock() {
            *history = vec![record];
        }
        {
            let mut party = state.party.lock().expect("party");
            party
                .seed_track_likes([(track_key("youtube", "dQw4w9WgXcQ"), vec!["host".to_owned()])]);
        }
        assert!(sync_likes_state(&state));
        let synced = sync_history_state(&state);
        assert!(synced[0].liked);
        assert_eq!(synced[0].like_count, 1);
        let persisted = load_history_file(&dir.join("history.json"));
        assert!(persisted[0].liked);
        assert_eq!(persisted[0].like_count, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_sync_tracks_snapshot_once_and_keeps_old_sessions() {
        let state = AppState::new();
        let dir = temp_dir("history-sync");
        let cache_dir = dir.join("audio");
        fs::create_dir_all(&cache_dir).expect("create audio cache");
        state.cache_dir.set(cache_dir.clone()).expect("cache dir");
        let path = dir.join("history.json");
        state.history_path.set(path.clone()).expect("history path");
        fs::write(cache_dir.join("dQw4w9WgXcQ.webm"), b"x").expect("cached audio");
        {
            let mut party = state.party.lock().expect("party");
            let host = state.host_participant.clone();
            party
                .submit_external_proposal(&host, "First", "youtube", "dQw4w9WgXcQ")
                .expect("first proposal");
            party
                .auto_advance()
                .expect("advance")
                .expect("first playback");
            party
                .submit_external_proposal(&host, "Second", "soundcloud", "123456")
                .expect("second proposal");
            party
                .auto_advance()
                .expect("advance")
                .expect("second playback");
        }
        let first = sync_history_state(&state);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].title, "Second");
        assert_eq!(first[1].title, "First");
        assert!(first[1].cached);
        assert!(!first[0].cached);
        assert_ne!(first[0].id, first[1].id);
        assert!(path.exists());
        let second = sync_history_state(&state);
        assert_eq!(second, first);

        // A fresh process keeps persisted history even when the current session is empty.
        let restarted = AppState::new();
        restarted
            .cache_dir
            .set(cache_dir.clone())
            .expect("restarted cache dir");
        restarted
            .history_path
            .set(path.clone())
            .expect("restarted history path");
        if let Ok(mut history) = restarted.history.lock() {
            *history = load_history_file(&path);
        }
        let loaded = sync_history_state(&restarted);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].title, "Second");
        assert!(loaded[1].cached);

        // Playback ids restart per party instance; the new session still appends new records.
        {
            let mut party = restarted.party.lock().expect("restarted party");
            let host = restarted.host_participant.clone();
            party
                .submit_external_proposal(&host, "Third", "soundcloud", "123456")
                .expect("third proposal");
            party
                .auto_advance()
                .expect("advance")
                .expect("third playback");
        }
        let after = sync_history_state(&restarted);
        assert_eq!(after.len(), 3);
        assert_eq!(after[0].title, "Third");
        assert_eq!(after[2].title, "First");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn provider_health_trips_on_403_and_repeated_network_errors() {
        let state = AppState::new();
        let initial = provider_health_snapshot(&state);
        assert!(initial.youtube.available);
        assert!(initial.soundcloud.available);
        assert_eq!(initial.youtube.reason, None);
        assert_eq!(initial.youtube.retry_at_secs, None);

        let before = unix_secs_now();
        record_provider_failure(
            &state,
            "youtube",
            "dQw4w9WgXcQ",
            "download failed: http status: 403 across all candidates (web/itag140=403)",
        );
        let health = provider_health_snapshot(&state);
        assert!(!health.youtube.available);
        assert_eq!(health.youtube.reason.as_deref(), Some("HTTP 403"));
        let retry = health.youtube.retry_at_secs.expect("retry time");
        assert!(retry >= before + PROVIDER_RETRY_BASE_SECS);
        assert!(retry <= unix_secs_now() + PROVIDER_RETRY_BASE_SECS);
        assert!(health.soundcloud.available);

        let network_state = AppState::new();
        record_provider_failure(
            &network_state,
            "youtube",
            "aaaaaaaaaaa",
            "transport error: connection reset",
        );
        assert!(provider_health_snapshot(&network_state).youtube.available);
        record_provider_failure(
            &network_state,
            "youtube",
            "bbbbbbbbbbb",
            "transport error: timed out",
        );
        let network_health = provider_health_snapshot(&network_state);
        assert!(!network_health.youtube.available);
        assert_eq!(
            network_health.youtube.reason.as_deref(),
            Some("Network error")
        );
        assert!(network_health.youtube.retry_at_secs.is_some());

        // Failed probes back off from 5 minutes up to 15 minutes, and recovery resets state.
        let mut circuit = ProviderCircuitState::default();
        let now = 1_000;
        circuit.trip("HTTP 403", now);
        assert_eq!(circuit.retry_at_secs, Some(now + 300));
        circuit.register_failed_probe(now + 300);
        assert_eq!(circuit.retry_at_secs, Some(now + 300 + 600));
        circuit.register_failed_probe(now + 900);
        assert_eq!(circuit.retry_at_secs, Some(now + 900 + 900));
        circuit.register_failed_probe(now + 1_800);
        assert_eq!(circuit.retry_at_secs, Some(now + 1_800 + 900));
        circuit.recover();
        assert!(circuit.available);
        assert_eq!(circuit.reason, None);
        assert_eq!(circuit.retry_at_secs, None);
        assert_eq!(circuit.consecutive_failures, 0);
        assert_eq!(circuit.backoff_secs, PROVIDER_RETRY_BASE_SECS);
    }

    #[test]
    fn playback_failure_notices_are_friendly_deduplicated_and_bounded() {
        let state = AppState::new();
        assert_eq!(
            friendly_playback_failure_message(
                "youtube",
                "Demo",
                "download failed: http status: 403 across all candidates (web/itag140=403)",
            ),
            "Couldn't play \"Demo\" — YouTube refused this track (403). Skipped to the next track; try SoundCloud or another track."
        );
        let network = friendly_playback_failure_message(
            "youtube",
            "Demo",
            "transport error: timed out waiting for audio",
        );
        assert!(network.contains("timed out"), "{network}");
        let unavailable = friendly_playback_failure_message(
            "youtube",
            "Demo",
            "video unavailable: private video",
        );
        assert!(unavailable.contains("isn't available"), "{unavailable}");
        let blocked = friendly_playback_failure_message(
            "youtube",
            "Demo",
            "YouTube is temporarily unavailable (403)",
        );
        assert!(blocked.contains("temporarily unavailable"), "{blocked}");
        assert_eq!(
            friendly_playback_failure_message("soundcloud", "Demo", "transport error: boom"),
            "Couldn't play \"Demo\" — skipped to the next track."
        );

        assert!(should_emit_track_failure_notice(&state, "youtube", "abc"));
        assert!(!should_emit_track_failure_notice(&state, "youtube", "abc"));
        assert!(should_emit_track_failure_notice(&state, "youtube", "other"));

        let long = format!("{}\n{}", "a".repeat(400), "b".repeat(400));
        let truncated = truncate_error_detail(&long, ERROR_DETAIL_MAX_CHARS);
        assert!(truncated.chars().count() <= ERROR_DETAIL_MAX_CHARS);
        assert!(!truncated.contains('\n'));
    }

    fn test_snapshot_with_next(
        state: &AppState,
        outgoing_source: &str,
        incoming_source: &str,
    ) -> (PartySnapshot, PlaybackView) {
        let mut party = state.party.lock().expect("party");
        let host = state.host_participant.clone();
        party
            .submit_external_proposal(&host, "Outgoing", "youtube", outgoing_source)
            .expect("outgoing proposal");
        party.auto_advance().expect("advance").expect("turn");
        party
            .submit_external_proposal(&host, "Incoming", "youtube", incoming_source)
            .expect("incoming proposal");
        let snapshot = party.snapshot();
        let playback = snapshot.current_playback.clone().expect("current");
        (snapshot, playback)
    }

    #[test]
    fn analysis_store_sidecar_path_is_safe_and_bounded() {
        let dir = temp_dir("analysis-store-path");
        let path = analysis_store_sidecar_path(&dir, "YouTube", "../weird id/../../x");
        assert_eq!(path.parent(), Some(dir.as_path()));
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("name");
        assert!(name.starts_with("youtube-"));
        assert!(name.ends_with(".analysis.v1"));
        assert!(!name.contains('/'));
        assert!(!name.contains(".."));

        let long = "a".repeat(400);
        let long_path = analysis_store_sidecar_path(&dir, "soundcloud", &long);
        let long_name = long_path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("long name");
        assert!(long_name.len() <= 140, "bounded name: {}", long_name.len());
        assert!(long_name.ends_with(".analysis.v1"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn analysis_store_mirror_writes_sidecar() {
        let state = AppState::new();
        let dir = temp_dir("analysis-mirror");
        state
            .analysis_store_dir
            .set(dir.clone())
            .expect("analysis store dir");
        let data = TrackAnalysisData {
            file_size: 123,
            duration_secs: 42.0,
            rms_dbfs: Some(-18.0),
            ..TrackAnalysisData::default()
        };
        ensure_analysis_store_mirror(&state, "youtube", "abc", &data);
        let path = analysis_store_sidecar_path(&dir, "youtube", "abc");
        let parsed =
            AnalysisEngine::read_valid_sidecar_file(&path, 123).expect("mirror sidecar is valid");
        assert_eq!(parsed.duration_secs, 42.0);
        assert_eq!(parsed.rms_dbfs, Some(-18.0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn track_insights_map_analysis_progress_and_partial_record() {
        let state = AppState::new();
        let (snapshot, _playback) = test_snapshot_with_next(&state, "ccccccccccc", "nnnnnnnnnnn");
        let key = track_key("youtube", "ccccccccccc");
        let record = TrackAnalysisData {
            duration_secs: 180.0,
            bpm: Some(126.0),
            bpm_confidence: 0.8,
            key_name: Some("A minor".to_owned()),
            key_camelot: Some("8A".to_owned()),
            intro_energy: Some(0.3),
            outro_energy: Some(0.7),
            vocal_score: Some(0.2),
            rms_dbfs: Some(-18.0),
            peak_dbfs: Some(-1.0),
            source: "dsp".to_owned(),
            confidence: 0.5,
            ..TrackAnalysisData::default()
        };
        store_analysis_record(&state, &key, &record);
        state.analysis_inflight.lock().expect("inflight").insert(
            key.clone(),
            AnalysisProgress {
                stage: "rhythm".to_owned(),
                progress: 0.55,
            },
        );
        let insights = build_track_insights(&state, &snapshot);
        let current = insights
            .iter()
            .find(|insight| insight.key == key)
            .expect("current insight");
        assert_eq!(current.analysis_state, "analyzing");
        assert_eq!(current.analysis_stage.as_deref(), Some("rhythm"));
        assert_eq!(current.analysis_progress, Some(0.55));
        assert_eq!(current.bpm, Some(126.0));
        assert_eq!(current.musical_key.as_deref(), Some("A minor"));
        assert_eq!(current.key_camelot.as_deref(), Some("8A"));
        assert_eq!(current.intro_energy, Some(0.3));
        assert_eq!(current.outro_energy, Some(0.7));
        assert_eq!(current.vocal_score, Some(0.2));
        assert_eq!(current.rms_dbfs, Some(-18.0));
        assert_eq!(current.peak_dbfs, Some(-1.0));

        state
            .analysis_inflight
            .lock()
            .expect("inflight")
            .remove(&key);
        let done = build_track_insights(&state, &snapshot)
            .into_iter()
            .find(|insight| insight.key == key)
            .expect("done insight");
        assert_eq!(done.analysis_state, "done");
        assert_eq!(done.analysis_stage, None);
        assert_eq!(done.analysis_progress, None);

        let next_key = track_key("youtube", "nnnnnnnnnnn");
        state
            .analysis_errors
            .lock()
            .expect("errors")
            .insert(next_key.clone(), "Analysis failed".to_owned());
        let failed = build_track_insights(&state, &snapshot)
            .into_iter()
            .find(|insight| insight.key == next_key)
            .expect("failed insight");
        assert_eq!(failed.analysis_state, "failed");
        assert_eq!(failed.error.as_deref(), Some("Analysis failed"));
    }

    #[test]
    fn track_playback_gain_targets_rms_and_caps_by_peak() {
        assert_eq!(track_playback_gain(None), 1.0);
        let mut data = TrackAnalysisData::default();
        assert_eq!(track_playback_gain(Some(&data)), 1.0);

        data.rms_dbfs = Some(-16.0);
        assert!((track_playback_gain(Some(&data)) - 1.0).abs() < 1e-5);
        data.rms_dbfs = Some(-30.0);
        assert!((track_playback_gain(Some(&data)) - 1.5).abs() < 1e-5);
        data.rms_dbfs = Some(-4.0);
        let quiet = track_playback_gain(Some(&data));
        assert!((quiet - 10_f32.powf(-6.0 / 20.0)).abs() < 1e-4);

        data.rms_dbfs = Some(-30.0);
        data.peak_dbfs = Some(-1.0);
        let peak_capped = track_playback_gain(Some(&data));
        let expected = 10_f32.powf((-1.5 - (-1.0)) / 20.0);
        assert!(
            (peak_capped - expected).abs() < 1e-4,
            "{peak_capped} vs {expected}"
        );
        data.peak_dbfs = Some(6.0);
        assert!((track_playback_gain(Some(&data)) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn transition_options_expose_all_styles_and_apply_forced_override() {
        let state = AppState::new();
        let dir = temp_dir("transition-options");
        state.cache_dir.set(dir.clone()).expect("cache dir once");
        fs::write(dir.join("aaaaaaaaaaa.webm"), b"a").expect("outgoing cache");
        fs::write(dir.join("bbbbbbbbbbb.webm"), b"b").expect("incoming cache");
        let (snapshot, playback) = test_snapshot_with_next(&state, "aaaaaaaaaaa", "bbbbbbbbbbb");
        let make_record = |bpm: f64| TrackAnalysisData {
            duration_secs: 120.0,
            bpm: Some(bpm),
            bpm_confidence: 0.85,
            beats: (0..240).map(|index| index as f32 * 0.5).collect(),
            downbeats: (0..60).map(|index| (index * 2) as f32).collect(),
            intro_cue_secs: Some(2.0),
            energy: Some(0.6),
            low_band_energy: 0.5,
            confidence: 0.8,
            source: "local".to_owned(),
            ..TrackAnalysisData::default()
        };
        let current_key = track_key("youtube", "aaaaaaaaaaa");
        let next_key = track_key("youtube", "bbbbbbbbbbb");
        {
            let mut records = state.analysis_records.lock().expect("records");
            records.insert(current_key.clone(), make_record(120.0));
            records.insert(next_key.clone(), make_record(122.0));
        }
        let options = transition_options_for_snapshot(&state, &snapshot);
        assert_eq!(options.next_title.as_deref(), Some("Incoming"));
        assert_eq!(options.override_style, None);
        assert_eq!(options.options.len(), TransitionStyle::ALL.len());
        let current_style = options.current_style.clone().expect("current style");
        let selected: Vec<_> = options
            .options
            .iter()
            .filter(|option| option.selected)
            .collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].style, current_style);

        let forced_style = TransitionStyle::FadeOutIn;
        {
            let mut guard = state.transition_override.lock().expect("override");
            *guard = Some((next_key.clone(), forced_style));
        }
        let forced_options = transition_options_for_snapshot(&state, &snapshot);
        assert_eq!(
            forced_options.override_style.as_deref(),
            Some(forced_style.as_key())
        );
        let selected = forced_options
            .options
            .iter()
            .find(|option| option.selected)
            .expect("selected forced option");
        assert_eq!(selected.style, forced_style.as_key());
        assert!(selected.available);
        let forced_plan = compute_auto_dj_plan(&state, &playback, &snapshot).expect("forced plan");
        assert_eq!(forced_plan.decision.style, forced_style);
        assert_eq!(forced_plan.forced_style, Some(forced_style));
        store_auto_dj_plan(&state, playback.playback_id.as_str(), forced_plan.clone());
        let insights = build_track_insights(&state, &snapshot);
        let current = insights
            .iter()
            .find(|insight| insight.key == current_key)
            .expect("current insight");
        let transition = current.transition.as_ref().expect("transition insight");
        assert!(transition.r#override);
        assert!(transition.ready);
        assert_eq!(
            transition.incoming_play_at_secs,
            forced_plan.decision.incoming_play_at_secs
        );

        {
            let mut guard = state.transition_override.lock().expect("override");
            *guard = Some(("youtube:someone-else".to_owned(), forced_style));
        }
        let cleared = transition_options_for_snapshot(&state, &snapshot);
        assert_eq!(cleared.override_style, None);
        assert!(
            state
                .transition_override
                .lock()
                .expect("override")
                .is_none()
        );

        state.analysis_records.lock().expect("records").clear();
        let waiting = transition_options_for_snapshot(&state, &snapshot);
        assert_eq!(waiting.options.len(), TransitionStyle::ALL.len());
        assert!(waiting.options.iter().all(|option| {
            !option.available
                && !option.selected
                && option.reason.as_deref() == Some(WAITING_FOR_ANALYSIS_REASON)
        }));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_analysis_completion_accepts_result_and_maps_errors() {
        let state = AppState::new();
        let dir = temp_dir("local-analysis-finish");
        state
            .analysis_store_dir
            .set(dir.clone())
            .expect("analysis store dir");
        let key = track_key("youtube", "slowtrack");
        state.analysis_inflight.lock().expect("inflight").insert(
            key.clone(),
            AnalysisProgress {
                stage: "style".to_owned(),
                progress: 0.8,
            },
        );
        let data = TrackAnalysisData {
            file_size: 4096,
            duration_secs: 90.0,
            bpm: Some(120.0),
            source: "local".to_owned(),
            confidence: 0.7,
            ..TrackAnalysisData::default()
        };
        finish_local_analysis(
            &state,
            "youtube",
            "slowtrack",
            &key,
            Ok::<Result<TrackAnalysisData, String>, String>(Ok(data)),
        );
        assert!(state.analysis_inflight.lock().expect("inflight").is_empty());
        assert!(
            state
                .analysis_local_done
                .lock()
                .expect("done")
                .contains(&key)
        );
        assert_eq!(
            state.analysis_errors.lock().expect("errors").get(&key),
            None
        );
        let stored = state
            .analysis_records
            .lock()
            .expect("records")
            .get(&key)
            .cloned()
            .expect("stored record");
        assert_eq!(stored.bpm, Some(120.0));

        let failed_key = track_key("youtube", "broken");
        state.analysis_inflight.lock().expect("inflight").insert(
            failed_key.clone(),
            AnalysisProgress {
                stage: "dsp".to_owned(),
                progress: 0.2,
            },
        );
        finish_local_analysis(
            &state,
            "youtube",
            "broken",
            &failed_key,
            Ok::<Result<TrackAnalysisData, String>, String>(Err(
                "analysis decode failed: huge raw detail".to_owned(),
            )),
        );
        assert!(state.analysis_inflight.lock().expect("inflight").is_empty());
        assert_eq!(
            state
                .analysis_errors
                .lock()
                .expect("errors")
                .get(&failed_key)
                .map(String::as_str),
            Some("Couldn't decode audio for analysis")
        );
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn search_duration_filter_settings_default_persist_and_expose_to_guests() {
        let state = AppState::new();
        let settings = state.settings.lock().expect("settings").clone();
        assert!(settings.search_duration_filter_enabled);
        assert_eq!(settings.search_duration_filter_minutes, 8);
        let legacy: AppSettings = serde_json::from_str(
            r#"{"auto_dj_profile":"smart","reccobeats_enabled":true,"allow_audio_upload":false}"#,
        )
        .expect("legacy settings deserialize");
        assert!(legacy.search_duration_filter_enabled);
        assert_eq!(legacy.search_duration_filter_minutes, 8);
        assert_eq!(clamp_search_duration_filter_minutes(0), 1);
        assert_eq!(clamp_search_duration_filter_minutes(8), 8);
        assert_eq!(clamp_search_duration_filter_minutes(999), 240);

        let search = CompositeGuestSearch {
            innertube: Arc::new(Mutex::new(None)),
            soundcloud: Arc::new(Mutex::new(None)),
            provider_health: Arc::new(Mutex::new(ProviderHealthState::default())),
            settings: Arc::clone(&state.settings),
        };
        assert_eq!(
            search.duration_filter(),
            Some(GuestSearchDurationFilter {
                enabled: true,
                minutes: 8,
            })
        );
        {
            let mut guard = state.settings.lock().expect("settings");
            guard.search_duration_filter_enabled = false;
            guard.search_duration_filter_minutes = 12;
        }
        assert_eq!(
            search.duration_filter(),
            Some(GuestSearchDurationFilter {
                enabled: false,
                minutes: 12,
            })
        );
    }
}
