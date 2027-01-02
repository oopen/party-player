//! Tauri shell for the Party Player Master app (Linux arm64 first).
//!
//! The app auto-starts the party runtime (embedded guest web server, mDNS, OpenTunnel, QR code)
//! and an automatic playback controller: when the queue is non-empty the next turn is resolved,
//! downloaded through the in-process `innertube-rs` session and played with fades; when a track
//! ends or is skipped the next turn starts automatically without blocking on a failed track.

mod android_media;
mod android_network;
mod android_power;
mod android_saf;
mod android_share;
mod android_update;
mod collection;
mod db;
#[cfg(desktop)]
mod media_controls;
mod power;
mod relay;
mod support;
mod update;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "android")]
use collection::TreeDocumentEntry;
use collection::{
    CollectionAnalysisSummary, CollectionJob, CollectionManager, CollectionMetadataDeltaDto,
    CollectionPageDto, CollectionQueryDto, CollectionSnapshotDto, CollectionSummaryDto,
    CollectionTrackDto, LocalSource,
};
use db::{HistoryDto, NotificationDto, PartyDb};
use party_analysis::{AnalysisEngine, AnalysisOptions, AnalysisStage, TrackAnalysisData};
use party_audio::{
    AudioPlayer, PlaybackStatus, SeekOrigin, SeekOutcome, StreamingInput, TransitionPhase,
};
use party_core::autodj::{CUE_QUANTIZATION_TOLERANCE_SECS, TransitionOption};
use party_core::autofill::{
    AutoFillAnalysisState, AutoFillCandidate, AutoFillHistoryEntry, AutoFillInput,
    AutoFillRemovalPolicy, TrackKey, TrackLikeStats, is_strictly_better_auto_fill_score,
    select_auto_fill, should_remove_auto_fill,
};
use party_core::events::{DomainEvent, DomainEventKind, EventBus};
use party_core::notifications::{
    NotificationCategory, NotificationDraft, NotificationPreferences, draft_from_domain_event,
    draft_queue_notification,
};
use party_core::{
    AutoDjDirector, AutoDjProfile, AutoDjSettings, BeatGrid, CuePoint, JoinPolicy, ParticipantId,
    PlaybackId, ProposalId, SkipVoteChoice, TrackAnalysis, TransitionDecision, TransitionStyle,
    VoteOutcome,
};
use party_media::{
    DownloadProgress, GrowingFile, InnertubeDownloadJob, InnertubeProvider, LyricsClient,
    LyricsResult, LyricsStatus, MAX_AUDIO_BYTES, MAX_QUERY_CHARS, MAX_THUMBNAIL_BYTES, MediaError,
    MergeCandidate, MergedResult, ParsedMusicUrl, ProviderSuggestionItem, QualityInfo, SearchPage,
    SearchRequest, SearchResult, SoundCloudAnonDownload, SoundCloudAnonProvider,
    SoundCloudDownloadJob, SoundCloudDownloadStart, WaitOutcome, artist_matches, best_quality,
    build_merged_result, cleanup_partial_downloads, download_thumbnail_to_file,
    fetch_youtube_track_metadata, is_supported_music_url, normalize_artist_key, normalize_video_id,
    normalize_words, parse_music_url, quality_from_extension, quality_from_local_properties,
    thumbnail_content_type, youtube_thumbnail_urls,
};
use party_node::{
    MAX_PROPOSAL_TITLE_CHARS, PartyService, PartySnapshot, PlaybackOutcome, PlaybackView,
};
use party_server::{
    GuestLyrics, GuestLyricsLine, GuestLyricsProvider, GuestPlaybackView, GuestPresence,
    GuestQualityInfo, GuestQualityItem, GuestQualityResult, GuestQualityTier, GuestRelayLaneReport,
    GuestRelayProvider, GuestSearchDurationFilter, GuestSearchItem, GuestSearchPage,
    GuestSearchProvider, GuestSearchSource, GuestServer, GuestServerConfig, GuestServerHandle,
    GuestServerInfo, GuestServerTimings, GuestSuggestion, GuestThumbnail, GuestThumbnailProvider,
    GuestTrackBadges, GuestWaveformView, RelayUploadAck, RelayUploadChunkMeta, RelayUploadError,
};
use party_tunnel::{OpenTunnelProvider, TunnelError, TunnelManager, TunnelStatus};
use serde::{Deserialize, Serialize};
use std::fs;
use tauri::{Emitter, Manager, RunEvent, State};
#[cfg(desktop)]
use tauri::{WebviewUrl, WebviewWindowBuilder};

type InnertubeSlot = Arc<Mutex<Option<Arc<InnertubeProvider>>>>;
type SoundCloudSlot = Arc<Mutex<Option<Arc<SoundCloudAnonProvider>>>>;
type TrackHistoryEntryDto = HistoryDto;
type NotificationEntry = NotificationDto;

const MAX_ANALYSIS_RECORDS_IN_MEMORY: usize = 128;

/// Bounded in-memory analysis records with insertion-order recency.
///
/// Readers keep using the familiar map API through `Deref`; writes go through the
/// inherent `insert`/`insert_preserving` helpers so the eviction order stays in sync.
#[derive(Debug, Default)]
struct AnalysisRecordCache {
    entries: HashMap<String, TrackAnalysisData>,
    order: VecDeque<String>,
}

impl AnalysisRecordCache {
    #[cfg(test)]
    fn insert(&mut self, key: String, data: TrackAnalysisData) -> Option<TrackAnalysisData> {
        self.insert_preserving(key, data, &[])
    }

    fn insert_preserving(
        &mut self,
        key: String,
        data: TrackAnalysisData,
        preserve: &[String],
    ) -> Option<TrackAnalysisData> {
        let replaced = self.entries.insert(key.clone(), data);
        if let Some(position) = self.order.iter().position(|existing| existing == &key) {
            self.order.remove(position);
        }
        self.order.push_back(key);
        self.enforce_limit(preserve);
        replaced
    }

    fn enforce_limit(&mut self, preserve: &[String]) {
        let mut inspected = 0;
        while self.entries.len() > MAX_ANALYSIS_RECORDS_IN_MEMORY && inspected < self.order.len() {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            inspected += 1;
            if preserve.iter().any(|key| key == &oldest) {
                self.order.push_back(oldest);
            } else if self.entries.remove(&oldest).is_some() {
                inspected = 0;
            }
        }
    }

    fn remove(&mut self, key: &str) -> Option<TrackAnalysisData> {
        if let Some(position) = self.order.iter().position(|existing| existing == key) {
            self.order.remove(position);
        }
        self.entries.remove(key)
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

impl Deref for AnalysisRecordCache {
    type Target = HashMap<String, TrackAnalysisData>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl DerefMut for AnalysisRecordCache {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.entries
    }
}

#[derive(Clone)]
struct AppState {
    party: Arc<Mutex<PartyService>>,
    innertube: InnertubeSlot,
    soundcloud: SoundCloudSlot,
    audio: AudioPlayer,
    guest_server: Arc<Mutex<Option<GuestServerHandle>>>,
    guest_state_path: Arc<OnceLock<PathBuf>>,
    relay: Arc<relay::RelayManager>,
    notifications: Arc<Mutex<NotificationStore>>,
    notifications_path: Arc<OnceLock<PathBuf>>,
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
    analysis_records: Arc<Mutex<AnalysisRecordCache>>,
    analysis_meta_attempted: Arc<Mutex<HashSet<String>>>,
    analysis_local_done: Arc<Mutex<HashSet<String>>>,
    analysis_inflight: Arc<Mutex<HashMap<String, AnalysisProgress>>>,
    analysis_errors: Arc<Mutex<HashMap<String, String>>>,
    analysis_retry: Arc<Mutex<HashMap<String, AnalysisRetryState>>>,
    analysis_store_dir: Arc<OnceLock<PathBuf>>,
    analysis_notify: Arc<tokio::sync::Notify>,
    metadata_notify: Arc<tokio::sync::Notify>,
    metadata_paused: Arc<AtomicBool>,
    metadata_stopped: Arc<AtomicBool>,
    heavy_cpu: Arc<tokio::sync::Semaphore>,
    collection: Arc<CollectionManager>,
    collection_scan_queue: Arc<CollectionScanQueue>,
    collection_scan_notify: Arc<tokio::sync::Notify>,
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
    discovery: Arc<DiscoveryService>,
    discovery_cache_dir: Arc<OnceLock<PathBuf>>,
    /// User volume saved while Android audio focus ducks the Rust playback path.
    audio_duck_saved_volume: Arc<Mutex<Option<f32>>>,
    /// Generation counter used to coalesce Android network-change reconciliations.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    network_reconcile_generation: Arc<AtomicU64>,
    db: Arc<OnceLock<Arc<PartyDb>>>,
    power: Arc<power::PowerMonitor>,
    app: Arc<OnceLock<tauri::AppHandle>>,
}

#[derive(Default)]
struct CollectionScanQueue {
    state: Mutex<CollectionScanQueueState>,
}

#[derive(Default)]
struct CollectionScanQueueState {
    pending: VecDeque<CollectionScanRequest>,
    queued_keys: HashSet<String>,
    running: Option<(String, Arc<AtomicBool>)>,
    worker_started: bool,
}

#[derive(Clone, Debug)]
enum CollectionScanRequest {
    Path {
        folder_id: String,
        path: String,
    },
    Tree {
        folder_id: String,
        tree_uri: String,
        display_name: String,
    },
}

impl CollectionScanRequest {
    fn folder_id(&self) -> &str {
        match self {
            Self::Path { folder_id, .. } | Self::Tree { folder_id, .. } => folder_id,
        }
    }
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

fn provider_available(state: &AppState, provider: &str) -> bool {
    lock_provider_health(state).provider_available(provider)
}

const MIN_SEARCH_DURATION_FILTER_MINUTES: u32 = 1;
const MAX_SEARCH_DURATION_FILTER_MINUTES: u32 = 240;

fn default_true() -> bool {
    true
}

fn default_host_name() -> String {
    "Host".to_owned()
}

fn default_host_label() -> String {
    "Host".to_owned()
}

fn deserialize_fixed_host_label<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let _ = serde::de::IgnoredAny::deserialize(deserializer)?;
    Ok(default_host_label())
}

fn serialize_fixed_host_label<S>(_value: &String, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str("Host")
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
    #[serde(default)]
    mix_mode: party_core::AutoDjMixMode,
    reccobeats_enabled: bool,
    allow_audio_upload: bool,
    #[serde(default = "default_true")]
    search_duration_filter_enabled: bool,
    #[serde(default = "default_search_duration_filter_minutes")]
    search_duration_filter_minutes: u32,
    #[serde(default = "default_host_name")]
    host_name: String,
    #[serde(
        default = "default_host_label",
        deserialize_with = "deserialize_fixed_host_label",
        serialize_with = "serialize_fixed_host_label"
    )]
    host_label: String,
    #[serde(default = "default_true")]
    auto_fill_enabled: bool,
    #[serde(default = "default_true")]
    pause_analysis_on_battery: bool,
    #[serde(default)]
    notifications: NotificationPreferences,
    #[serde(default)]
    support_prompts: support::SupportPromptSettings,
    #[serde(default)]
    followed_artists: Vec<FollowedArtist>,
    /// Experimental consent-based guest relay; host-enabled and off by default.
    #[serde(default)]
    relay_enabled: bool,
}

const FOLLOWED_ARTIST_REFRESH_INTERVAL_SECS: u64 = 24 * 60 * 60;
const FOLLOWED_ARTIST_TRACK_LIMIT: usize = 12;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct FollowedArtist {
    name: String,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    followed_at_secs: u64,
    #[serde(default)]
    last_refreshed_secs: Option<u64>,
    #[serde(default)]
    last_attempt_secs: Option<u64>,
    #[serde(default)]
    last_error: Option<String>,
    #[serde(default)]
    tracks: Vec<MusicSearchItemDto>,
    #[serde(skip)]
    refresh_generation: u64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auto_dj_profile: AutoDjProfile::Smart,
            mix_mode: party_core::AutoDjMixMode::Balanced,
            reccobeats_enabled: true,
            allow_audio_upload: false,
            search_duration_filter_enabled: true,
            search_duration_filter_minutes: default_search_duration_filter_minutes(),
            host_name: default_host_name(),
            host_label: default_host_label(),
            auto_fill_enabled: true,
            pause_analysis_on_battery: true,
            notifications: NotificationPreferences::default(),
            support_prompts: support::SupportPromptSettings::default(),
            followed_artists: Vec::new(),
            relay_enabled: false,
        }
    }
}

const MAX_NOTIFICATION_ENTRIES: usize = 100;
const NOTIFICATION_COALESCE_WINDOW_SECS: u64 = 30;
const NOTIFICATION_LIKE_COALESCE_WINDOW_SECS: u64 = 60;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct NotificationState {
    items: Vec<NotificationEntry>,
    unread_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct NotificationToast {
    id: String,
    category: String,
    title: String,
    detail: String,
    tone: String,
}

struct NotificationUpdate {
    state: NotificationState,
    toast: Option<NotificationToast>,
}

#[derive(Default)]
struct NotificationStore {
    items: Vec<NotificationEntry>,
}

fn notification_category_key(category: NotificationCategory) -> &'static str {
    match category {
        NotificationCategory::GuestPresence => "guest_presence",
        NotificationCategory::SkipVotes => "skip_votes",
        NotificationCategory::Likes => "likes",
        NotificationCategory::Queue => "queue",
    }
}

fn notification_category_from_key(key: &str) -> Option<NotificationCategory> {
    match key {
        "guest_presence" => Some(NotificationCategory::GuestPresence),
        "skip_votes" => Some(NotificationCategory::SkipVotes),
        "likes" => Some(NotificationCategory::Likes),
        "queue" => Some(NotificationCategory::Queue),
        _ => None,
    }
}

fn domain_event_kind_key(kind: &DomainEventKind) -> &'static str {
    match kind {
        DomainEventKind::GuestJoinRequested => "guest_join_requested",
        DomainEventKind::GuestJoinApproved => "guest_join_approved",
        DomainEventKind::GuestOffline => "guest_offline",
        DomainEventKind::GuestQuit => "guest_quit",
        DomainEventKind::GuestRemoved { .. } => "guest_removed",
        DomainEventKind::SkipVoteOpened { .. } => "skip_vote_opened",
        DomainEventKind::SkipVotePassed { .. } => "skip_vote_passed",
        DomainEventKind::SkipVoteRejected { .. } => "skip_vote_rejected",
        DomainEventKind::TrackLiked { .. } => "track_liked",
        DomainEventKind::TrackUnliked { .. } => "track_unliked",
    }
}

fn unique_notification_id(event: &DomainEvent, items: &[NotificationEntry]) -> String {
    let base = format!("notification-{}-{}", event.timestamp_secs, event.id);
    if !items.iter().any(|entry| entry.id == base) {
        return base;
    }
    let mut suffix = 1u32;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !items.iter().any(|entry| entry.id == candidate) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

impl NotificationStore {
    fn from_items(mut items: Vec<NotificationEntry>) -> Self {
        items.truncate(MAX_NOTIFICATION_ENTRIES);
        Self { items }
    }

    fn state(&self) -> NotificationState {
        NotificationState {
            items: self.items.clone(),
            unread_count: self.items.iter().filter(|entry| !entry.read).count(),
        }
    }

    fn record_event(
        &mut self,
        event: &DomainEvent,
        preferences: &NotificationPreferences,
    ) -> NotificationUpdate {
        let draft = draft_from_domain_event(event);
        let category_key = notification_category_key(draft.category);
        let kind = domain_event_kind_key(&event.kind).to_owned();
        let muted = !preferences.allows_toast(draft.category);
        let window = if draft.category == NotificationCategory::Likes {
            NOTIFICATION_LIKE_COALESCE_WINDOW_SECS
        } else {
            NOTIFICATION_COALESCE_WINDOW_SECS
        };
        let coalesce_index = self.items.iter().enumerate().find_map(|(index, entry)| {
            if entry.group_key != draft.group_key || entry.category != category_key {
                return None;
            }
            let within_window = entry.timestamp_secs.abs_diff(event.timestamp_secs) <= window;
            let consecutive_like = draft.category == NotificationCategory::Likes && index == 0;
            (within_window || consecutive_like).then_some(index)
        });
        let entry = if let Some(index) = coalesce_index {
            let mut entry = self.items.remove(index);
            entry.event_id = event.id;
            entry.kind = kind;
            entry.title = draft.title;
            entry.detail = draft.detail;
            entry.tone = draft.tone;
            entry.timestamp_secs = event.timestamp_secs;
            entry.count = entry.count.saturating_add(1);
            entry.read = false;
            entry.muted = muted;
            entry
        } else {
            NotificationEntry {
                id: unique_notification_id(event, &self.items),
                event_id: event.id,
                category: category_key.to_owned(),
                kind,
                group_key: draft.group_key,
                title: draft.title,
                detail: draft.detail,
                tone: draft.tone,
                timestamp_secs: event.timestamp_secs,
                read: false,
                count: 1,
                muted,
            }
        };
        let toast = (!muted).then(|| NotificationToast {
            id: entry.id.clone(),
            category: entry.category.clone(),
            title: entry.title.clone(),
            detail: entry.detail.clone(),
            tone: entry.tone.clone(),
        });
        self.items.insert(0, entry);
        self.items.truncate(MAX_NOTIFICATION_ENTRIES);
        NotificationUpdate {
            state: self.state(),
            toast,
        }
    }

    fn apply_preferences(&mut self, preferences: &NotificationPreferences) -> bool {
        let mut changed = false;
        for entry in &mut self.items {
            let muted = match notification_category_from_key(&entry.category) {
                Some(category) => !preferences.allows_toast(category),
                None => preferences.master_muted,
            };
            if entry.muted != muted {
                entry.muted = muted;
                changed = true;
            }
        }
        changed
    }

    fn mark_read(&mut self, id: &str) -> bool {
        let Some(entry) = self.items.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        if entry.read {
            return false;
        }
        entry.read = true;
        true
    }

    fn mark_all_read(&mut self) -> bool {
        let mut changed = false;
        for entry in &mut self.items {
            if !entry.read {
                entry.read = true;
                changed = true;
            }
        }
        changed
    }

    fn clear(&mut self) -> bool {
        if self.items.is_empty() {
            return false;
        }
        self.items.clear();
        true
    }

    /// Records a Master-originated notification (queue-empty/auto-fill) without a domain event.
    #[allow(clippy::too_many_arguments)]
    fn record_local(
        &mut self,
        preferences: &NotificationPreferences,
        category: NotificationCategory,
        kind: &str,
        group_key: &str,
        title: &str,
        detail: &str,
        tone: &str,
        id: String,
        timestamp_secs: u64,
    ) -> NotificationUpdate {
        let category_key = notification_category_key(category).to_owned();
        let muted = !preferences.allows_toast(category);
        let entry = NotificationEntry {
            id: id.clone(),
            event_id: 0,
            category: category_key,
            kind: kind.to_owned(),
            group_key: group_key.to_owned(),
            title: title.to_owned(),
            detail: detail.to_owned(),
            tone: tone.to_owned(),
            timestamp_secs,
            read: false,
            count: 1,
            muted,
        };
        self.items.retain(|existing| existing.id != id);
        let toast = (!muted).then(|| NotificationToast {
            id: entry.id.clone(),
            category: entry.category.clone(),
            title: entry.title.clone(),
            detail: entry.detail.clone(),
            tone: entry.tone.clone(),
        });
        self.items.insert(0, entry);
        self.items.truncate(MAX_NOTIFICATION_ENTRIES);
        NotificationUpdate {
            state: self.state(),
            toast,
        }
    }

    fn update_local_detail(&mut self, id: &str, detail: &str) -> Option<NotificationState> {
        let entry = self.items.iter_mut().find(|entry| entry.id == id)?;
        if entry.detail == detail {
            return None;
        }
        entry.detail = detail.to_owned();
        Some(self.state())
    }
}

fn load_notifications_file(path: &Path) -> Vec<NotificationEntry> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(mut entries) = serde_json::from_str::<Vec<NotificationEntry>>(&text) else {
        return Vec::new();
    };
    entries.truncate(MAX_NOTIFICATION_ENTRIES);
    entries
}

fn save_notifications_file(path: &Path, entries: &[NotificationEntry]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| format!("create notifications dir: {error}"))?;
    }
    let capped = &entries[..entries.len().min(MAX_NOTIFICATION_ENTRIES)];
    let bytes = serde_json::to_vec_pretty(capped)
        .map_err(|error| format!("encode notifications: {error}"))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("notifications.json");
    let temp_path = path.with_file_name(format!(
        ".{file_name}-{}-{}.part",
        std::process::id(),
        unix_nanos_now()
    ));
    fs::write(&temp_path, bytes).map_err(|error| format!("write notifications: {error}"))?;
    if let Err(error) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!("rename notifications: {error}"));
    }
    Ok(())
}

fn persist_notifications_file(path: &Path, entries: &[NotificationEntry]) {
    if let Err(error) = save_notifications_file(path, entries) {
        eprintln!(
            "notifications save failed: {}",
            truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
        );
    }
}

fn persist_notifications_for_state(state: &AppState, entries: &[NotificationEntry]) {
    if let Some(db) = state.db.get() {
        if let Err(error) = db.queue_notifications(entries.to_vec()) {
            eprintln!(
                "notifications queue failed: {}",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
            );
        }
        return;
    }
    if let Some(path) = state.notifications_path.get() {
        persist_notifications_file(path, entries);
    }
}

fn persist_notifications_inner(
    entries: &[NotificationEntry],
    db: Option<&Arc<OnceLock<Arc<PartyDb>>>>,
    notifications_path: &Arc<OnceLock<PathBuf>>,
) {
    if let Some(db) = db.and_then(|slot| slot.get())
        && let Err(error) = db.queue_notifications(entries.to_vec())
    {
        eprintln!(
            "notifications queue failed: {}",
            truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
        );
        return;
    }
    if db.and_then(|slot| slot.get()).is_none()
        && let Some(path) = notifications_path.get()
    {
        persist_notifications_file(path, entries);
    }
}

fn handle_domain_event_notification(
    event: &DomainEvent,
    notifications: &Arc<Mutex<NotificationStore>>,
    notifications_path: &Arc<OnceLock<PathBuf>>,
    settings: &Arc<Mutex<AppSettings>>,
    app: &Arc<OnceLock<tauri::AppHandle>>,
    db: &Arc<OnceLock<Arc<PartyDb>>>,
) {
    let preferences = settings
        .lock()
        .map(|settings| settings.notifications)
        .unwrap_or_default();
    let update = {
        let mut store = notifications
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let update = store.record_event(event, &preferences);
        persist_notifications_inner(&update.state.items, Some(db), notifications_path);
        update
    };
    let Some(app) = app.get() else {
        return;
    };
    let _ = app.emit("party://notifications", &update.state);
    if let Some(toast) = update.toast {
        let _ = app.emit("party://notification-toast", &toast);
    }
}

fn subscribe_notification_events(
    event_bus: &EventBus,
    notifications: Arc<Mutex<NotificationStore>>,
    notifications_path: Arc<OnceLock<PathBuf>>,
    settings: Arc<Mutex<AppSettings>>,
    app: Arc<OnceLock<tauri::AppHandle>>,
    db: Arc<OnceLock<Arc<PartyDb>>>,
) {
    event_bus.subscribe(move |event| {
        handle_domain_event_notification(
            event,
            &notifications,
            &notifications_path,
            &settings,
            &app,
            &db,
        );
    });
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

const ANALYSIS_LANE_COUNT: usize = 1;

const ANALYSIS_LOOP_INTERVAL: Duration = Duration::from_millis(250);
const ANALYSIS_JOB_TIMEOUT: Duration = Duration::from_secs(240);
const ANALYSIS_TIMEOUT_RETRY_DELAY: Duration = Duration::from_secs(10);
const MAX_ANALYSIS_TIMEOUT_RETRIES: u8 = 1;
const ANALYSIS_TIMED_OUT_ERROR: &str = "Analysis timed out";
/// Heavy DJ analysis only looks ahead at the current track plus this many queued tracks.
const ANALYSIS_LOOKAHEAD: usize = 2;
const METADATA_BATCH_SIZE: usize = 16;
const METADATA_WORKER_COUNT: usize = 4;
const METADATA_PROBE_TIMEOUT: Duration = Duration::from_secs(9);
type MetadataProbeJob = (
    collection::LocalSource,
    tokio::sync::oneshot::Sender<collection::MetadataUpdate>,
);

fn spawn_metadata_worker(
    index: usize,
) -> Result<std::sync::mpsc::Sender<MetadataProbeJob>, String> {
    let (sender, receiver) = std::sync::mpsc::channel::<MetadataProbeJob>();
    std::thread::Builder::new()
        .name(format!("party-metadata-{index}"))
        .spawn(move || {
            let _ = party_analysis::lower_current_thread_priority();
            while let Ok((source, reply)) = receiver.recv() {
                let update = collection::probe_metadata_for_source(&source);
                let _ = reply.send(update);
            }
        })
        .map(|_| sender)
        .map_err(|error| format!("metadata worker {index} start failed: {error}"))
}
const ATTACH_LEAD_SECS: f64 = 8.0;
const MIX_ATTACH_START_MARGIN_SECS: f64 = 0.05;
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
    last_collection: Option<CollectionSnapshotDto>,
    last_collection_revision: Option<u64>,
    last_collection_scan: Option<std::time::Instant>,
    was_queue_empty: bool,
    queue_empty_generation: u64,
    queue_notification_id: Option<String>,
    auto_fill_armed: bool,
    auto_fill_last_id: Option<String>,
    auto_fill_replacement_used: bool,
    auto_fill_suppressed: bool,
    background_cooldown_until: Option<std::time::Instant>,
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
    let display_volume = state
        .audio_duck_saved_volume
        .lock()
        .ok()
        .and_then(|saved| *saved)
        .unwrap_or(status.volume);
    PlaybackStatusDto {
        playing: status.playing,
        paused: status.paused,
        path: status.path,
        position_secs: status.position_secs,
        duration_secs: status.duration_secs.or(waveform_duration),
        volume: display_volume,
        preparing: loading.playback_id.is_some(),
        prepare_progress: loading.progress,
        prepare_bytes: loading.bytes,
        xruns: status.xruns,
        seekable: status.seekable,
    }
}

const AUDIO_FOCUS_DUCK_FACTOR: f32 = 0.3;

/// Temporarily lowers the Rust audio output for Android audio-focus ducking while keeping the
/// user's logical volume stored in `audio_duck_saved_volume` (so the UI slider does not move).
#[cfg(target_os = "android")]
fn apply_audio_focus_duck(state: &AppState) {
    let Ok(mut saved) = state.audio_duck_saved_volume.lock() else {
        return;
    };
    if saved.is_some() {
        return;
    }
    let current = state.audio.status().volume;
    let ducked = (current * AUDIO_FOCUS_DUCK_FACTOR).clamp(0.0, 1.0);
    if state.audio.set_volume(ducked).is_ok() {
        *saved = Some(current);
    }
}

/// Restores the user's logical volume after Android audio-focus ducking.
fn restore_audio_focus_duck(state: &AppState) {
    let saved = state
        .audio_duck_saved_volume
        .lock()
        .ok()
        .and_then(|mut saved| saved.take());
    if let Some(volume) = saved {
        let _ = state.audio.set_volume(volume);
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
    #[serde(default)]
    preferred_port_fallback: bool,
    #[serde(default)]
    preferred_port: Option<u16>,
}

#[derive(Clone, Debug, Serialize)]
struct AppInfoDto {
    name: String,
    version: String,
    target: String,
    git_branch: Option<String>,
    git_commit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct QualityInfoDto {
    tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    container: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bitrate_kbps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sample_rate_hz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bit_depth: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    channels: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
}

impl From<&QualityInfo> for QualityInfoDto {
    fn from(quality: &QualityInfo) -> Self {
        Self {
            tier: quality.tier.as_str().to_owned(),
            codec: quality.codec.clone(),
            container: quality.container.clone(),
            bitrate_kbps: quality.bitrate_kbps,
            sample_rate_hz: quality.sample_rate_hz,
            bit_depth: quality.bit_depth,
            channels: quality.channels,
            protocol: quality.protocol.clone(),
        }
    }
}

impl From<QualityInfo> for QualityInfoDto {
    fn from(quality: QualityInfo) -> Self {
        Self::from(&quality)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MusicSearchSourceDto {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    source_id: String,
    #[serde(default)]
    cached: bool,
    #[serde(default)]
    origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quality: Option<QualityInfoDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MusicSearchItemDto {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    source_id: String,
    #[serde(default)]
    title: String,
    /// Canonical artist field; legacy payloads with `author` deserialize into `artist`.
    #[serde(default, alias = "author")]
    artist: Option<String>,
    #[serde(default)]
    duration_secs: Option<u64>,
    #[serde(default)]
    thumbnail_url: Option<String>,
    #[serde(default)]
    cached: bool,
    #[serde(default)]
    origin: Option<String>,
    #[serde(default)]
    local: bool,
    #[serde(default)]
    album: Option<String>,
    #[serde(default)]
    album_artist: Option<String>,
    #[serde(default)]
    track_number: Option<u32>,
    #[serde(default)]
    year: Option<u32>,
    #[serde(default)]
    merge_key: String,
    #[serde(default)]
    sources: Vec<MusicSearchSourceDto>,
    #[serde(default)]
    quality: Option<QualityInfoDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MusicSearchPageDto {
    results: Vec<MusicSearchItemDto>,
    next_cursor: Option<String>,
    #[serde(default)]
    artist_filter: Option<String>,
    #[serde(default)]
    duration_filter: Option<GuestSearchDurationFilter>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MusicSuggestionDto {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    artist: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    providers: Vec<String>,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    cached: bool,
    #[serde(default)]
    local: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct QualityRequestItemDto {
    provider: String,
    source_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum QualityResolutionStatus {
    Resolved,
    Unavailable,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct QualityResolutionItemDto {
    provider: String,
    source_id: String,
    status: QualityResolutionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quality: Option<QualityInfoDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct QualityResolutionDto {
    results: Vec<QualityResolutionItemDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct SearchCommandError {
    code: String,
    error: String,
}

impl SearchCommandError {
    fn new(code: &str, error: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            error: error.into(),
        }
    }
}

impl std::fmt::Display for SearchCommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.error)
    }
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
        let settings = Arc::new(Mutex::new(AppSettings::default()));
        let app = Arc::new(OnceLock::new());
        let notifications = Arc::new(Mutex::new(NotificationStore::default()));
        let notifications_path = Arc::new(OnceLock::new());
        let db = Arc::new(OnceLock::new());
        let event_bus = Arc::new(EventBus::new());
        subscribe_notification_events(
            &event_bus,
            Arc::clone(&notifications),
            Arc::clone(&notifications_path),
            Arc::clone(&settings),
            Arc::clone(&app),
            Arc::clone(&db),
        );
        let mut service = PartyService::new_with_policy_and_events(
            "Party Player",
            JoinPolicy::Open,
            Arc::clone(&event_bus),
        );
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
        let innertube: InnertubeSlot = Arc::new(Mutex::new(None));
        let soundcloud: SoundCloudSlot = Arc::new(Mutex::new(None));
        let provider_health = Arc::new(Mutex::new(ProviderHealthState::default()));
        let cache_dir = Arc::new(OnceLock::new());
        let discovery_cache_dir = Arc::new(OnceLock::new());
        let collection = Arc::new(CollectionManager::new());
        let history = Arc::new(Mutex::new(Vec::new()));
        let discovery = Arc::new(DiscoveryService::new(DiscoveryDeps {
            innertube: Arc::clone(&innertube),
            soundcloud: Arc::clone(&soundcloud),
            provider_health: Arc::clone(&provider_health),
            settings: Arc::clone(&settings),
            audio_cache_dir: Arc::clone(&cache_dir),
            discovery_cache_dir: Arc::clone(&discovery_cache_dir),
            collection: Arc::clone(&collection),
            history: Arc::clone(&history),
        }));
        Self {
            party: Arc::new(Mutex::new(service)),
            innertube,
            soundcloud,
            audio: AudioPlayer::new(),
            guest_server: Arc::new(Mutex::new(None)),
            guest_state_path: Arc::new(OnceLock::new()),
            relay: Arc::new(relay::RelayManager::new()),
            notifications,
            notifications_path,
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
            cache_dir,
            discovery_cache_dir,
            thumbnail_dir: Arc::new(OnceLock::new()),
            host_participant,
            waveform: Arc::new(Mutex::new(WaveformState::default())),
            waveform_generation: Arc::new(AtomicU64::new(0)),
            waveform_cancel: Arc::new(Mutex::new(None)),
            #[cfg(desktop)]
            media_controls: Arc::new(Mutex::new(None)),
            analysis_lanes: Arc::new(Mutex::new(analysis_lanes)),
            analysis_records: Arc::new(Mutex::new(AnalysisRecordCache::default())),
            analysis_meta_attempted: Arc::new(Mutex::new(HashSet::new())),
            analysis_local_done: Arc::new(Mutex::new(HashSet::new())),
            analysis_inflight: Arc::new(Mutex::new(HashMap::new())),
            analysis_errors: Arc::new(Mutex::new(HashMap::new())),
            analysis_retry: Arc::new(Mutex::new(HashMap::new())),
            analysis_store_dir: Arc::new(OnceLock::new()),
            analysis_notify: Arc::new(tokio::sync::Notify::new()),
            metadata_notify: Arc::new(tokio::sync::Notify::new()),
            metadata_paused: Arc::new(AtomicBool::new(false)),
            metadata_stopped: Arc::new(AtomicBool::new(false)),
            heavy_cpu: Arc::new(tokio::sync::Semaphore::new(ANALYSIS_LANE_COUNT)),
            collection,
            collection_scan_queue: Arc::new(CollectionScanQueue::default()),
            collection_scan_notify: Arc::new(tokio::sync::Notify::new()),
            lyrics: Arc::new(Mutex::new(LyricsClient::new())),
            settings,
            settings_path: Arc::new(OnceLock::new()),
            planned_mixes: Arc::new(Mutex::new(HashMap::new())),
            transition_override: Arc::new(Mutex::new(None)),
            history,
            history_path: Arc::new(OnceLock::new()),
            history_seq: Arc::new(AtomicU64::new(0)),
            session_seen_playbacks: Arc::new(Mutex::new(HashMap::new())),
            likes: Arc::new(Mutex::new(BTreeMap::new())),
            likes_path: Arc::new(OnceLock::new()),
            provider_health,
            discovery,
            audio_duck_saved_volume: Arc::new(Mutex::new(None)),
            network_reconcile_generation: Arc::new(AtomicU64::new(0)),
            db,
            power: Arc::new(power::PowerMonitor::new()),
            app,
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

    fn emit_notifications(&self, state: &NotificationState) {
        self.emit_event("party://notifications", state);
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

    fn guest_playback_view(&self, status: &PlaybackStatusDto) -> GuestPlaybackView {
        GuestPlaybackView {
            playback_id: current_playback_id(self),
            playing: status.playing,
            paused: status.paused,
            preparing: status.preparing,
            position_secs: status.position_secs,
            duration_secs: status.duration_secs,
            prepare_progress: status.prepare_progress,
        }
    }

    fn publish_guest_playback(&self, status: &PlaybackStatusDto) {
        let view = self.guest_playback_view(status);
        if let Ok(guard) = self.guest_server.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.set_playback(view);
        }
    }

    /// Publishes a discrete playback jump (seek) immediately, bypassing the position resync
    /// throttle so clients re-anchor right away.
    fn publish_guest_playback_now(&self, status: &PlaybackStatusDto) {
        let view = self.guest_playback_view(status);
        if let Ok(guard) = self.guest_server.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.set_playback_immediate(view);
        }
    }

    fn publish_guest_waveform(&self) {
        let current_id = current_playback_id(self);
        let Some(current_id) = current_id else {
            return;
        };
        let waveform = match self.waveform.lock() {
            Ok(waveform) => {
                if !waveform.ready
                    || waveform.playback_id.as_deref() != Some(current_id.as_str())
                    || !waveform
                        .peaks
                        .iter()
                        .any(|peak| peak.is_finite() && *peak > 0.0)
                {
                    return;
                }
                waveform.peaks.clone()
            }
            Err(_) => return,
        };
        if let Ok(guard) = self.guest_server.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.set_waveform(GuestWaveformView {
                playback_id: Some(current_id),
                peaks: waveform,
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
    let info = guard.as_ref().map(|handle| {
        let mut info = handle.info().clone();
        // A rotated invite token updates the handle's invite view; keep the runtime DTO in sync
        // even if the immutable server info snapshot still carries the original URLs.
        let invite = handle.invite();
        if invite.lan_invite_url != info.invite_url {
            info.invite_url = invite.lan_invite_url;
            info.qr_svg = invite.lan_qr_svg;
            if let Some((base, fragment)) = info.invite_url.split_once("/join#") {
                info.screen_url = format!("{base}/screen#{fragment}");
            }
        }
        info
    });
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
    let preferred_port_fallback = info
        .as_ref()
        .is_some_and(|info| info.preferred_port_fallback);
    let preferred_port = info.as_ref().and_then(|info| info.preferred_port);
    Ok(RuntimeStatusDto {
        active: runtime.active && guest_running,
        guest_running,
        info,
        tunnel,
        public_invite_url,
        public_qr_svg,
        error: runtime.error.clone(),
        preferred_port_fallback,
        preferred_port,
    })
}

fn runtime_active(state: &AppState) -> bool {
    state
        .runtime
        .lock()
        .map(|runtime| runtime.active)
        .unwrap_or(false)
}

/// Search query-state LRU defaults: 64 states, 10-minute idle TTL, 2,000 merged results.
const DISCOVERY_SEARCH_CACHE_MAX_STATES: usize = 64;
const DISCOVERY_SEARCH_CACHE_TTL_SECS: u64 = 10 * 60;
const DISCOVERY_SEARCH_CACHE_MAX_RESULTS: usize = 2_000;
/// Suggestion LRU defaults: 256 prefixes, 5-minute TTL, maximum 8 items per response.
const DISCOVERY_SUGGESTION_CACHE_MAX: usize = 256;
const DISCOVERY_SUGGESTION_CACHE_TTL_SECS: u64 = 5 * 60;
const DISCOVERY_MAX_SUGGESTIONS: usize = 8;
/// Quality metadata cache defaults: 4,096 keys, 24-hour positive TTL, 10-minute negative TTL.
const DISCOVERY_QUALITY_CACHE_MAX: usize = 4_096;
const DISCOVERY_QUALITY_POSITIVE_TTL_SECS: u64 = 24 * 60 * 60;
const DISCOVERY_QUALITY_NEGATIVE_TTL_SECS: u64 = 10 * 60;
/// Artist metadata cache defaults: 2,048 entries, 7-day positive TTL, 10-minute negative TTL.
const DISCOVERY_ARTIST_CACHE_MAX: usize = 2_048;
const DISCOVERY_ARTIST_CACHE_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const DISCOVERY_ARTIST_NEGATIVE_TTL_SECS: u64 = 10 * 60;
/// Validation/page/refill constants for discovery requests.
const DISCOVERY_MAX_ARTIST_CHARS: usize = 200;
const DISCOVERY_MAX_QUALITY_SOURCE_ID_CHARS: usize = 128;
const DISCOVERY_MAX_CURSOR_LEN: usize = 512;
const DISCOVERY_DEFAULT_MASTER_LIMIT: usize = 12;
const DISCOVERY_REFILL_MAX_CALLS: usize = 4;
/// Quality batch and provider-concurrency limits (max 20 items, 2 concurrent lookups/provider).
const DISCOVERY_QUALITY_BATCH_MAX: usize = party_media::discovery::QUALITY_BATCH_MAX;
const DISCOVERY_PROVIDER_CONCURRENCY: usize = party_media::discovery::PROVIDER_LOOKUP_CONCURRENCY;
/// Cursor format version and single-flight waiter bounds.
const DISCOVERY_CURSOR_VERSION: u32 = 1;
const DISCOVERY_SEARCH_INFLIGHT_TIMEOUT: Duration = Duration::from_secs(30);
const DISCOVERY_SUGGESTION_INFLIGHT_TIMEOUT: Duration = Duration::from_secs(20);
const DISCOVERY_QUALITY_INFLIGHT_TIMEOUT: Duration = Duration::from_secs(30);
const DISCOVERY_ARTIST_INFLIGHT_TIMEOUT: Duration = Duration::from_secs(15);
/// Persisted JSON cache schema versions (future/unknown schemas are ignored safely).
const QUALITY_CACHE_VERSION: u32 = 1;
const ARTIST_CACHE_VERSION: u32 = 1;
/// Bound for recent-search authors feeding structured suggestions.
const DISCOVERY_RECENT_AUTHORS_MAX: usize = 256;

fn lock_unpoison<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DiscoveryError {
    code: &'static str,
    message: String,
}

impl DiscoveryError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn invalid_query(message: impl Into<String>) -> Self {
        Self::new("invalid_query", message)
    }

    fn invalid_artist() -> Self {
        Self::new(
            "invalid_artist",
            "artist filter must be non-empty, at most 200 characters and free of control characters",
        )
    }

    fn invalid_cursor() -> Self {
        Self::new("invalid_cursor", "invalid search cursor")
    }

    fn cursor_expired() -> Self {
        Self::new(
            "cursor_expired",
            "search results expired; restart the query from the first page",
        )
    }

    fn invalid_quality_batch(message: impl Into<String>) -> Self {
        Self::new("invalid_quality_batch", message)
    }

    fn provider_failed() -> Self {
        Self::new("provider_error", "Search provider failed")
    }

    fn suggestion_invalid() -> Self {
        Self::new(
            "invalid_query",
            "suggestion query must be non-empty, bounded and free of control characters",
        )
    }
}

impl From<DiscoveryError> for SearchCommandError {
    fn from(error: DiscoveryError) -> Self {
        Self::new(error.code, error.message)
    }
}

fn validate_discovery_query(raw: &str) -> Result<String, DiscoveryError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DiscoveryError::invalid_query("query must not be empty"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(DiscoveryError::invalid_query(
            "query must not contain control characters",
        ));
    }
    let count = trimmed.chars().count();
    if count > MAX_QUERY_CHARS {
        return Err(DiscoveryError::invalid_query(format!(
            "query must be at most {MAX_QUERY_CHARS} characters"
        )));
    }
    Ok(trimmed.to_owned())
}

fn validate_discovery_artist(raw: &str) -> Result<String, DiscoveryError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > DISCOVERY_MAX_ARTIST_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(DiscoveryError::invalid_artist());
    }
    Ok(trimmed.to_owned())
}

fn sanitize_discovery_text(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > max_chars
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn base64url_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied();
        let third = chunk.get(2).copied();
        output.push(TABLE[(first >> 2) as usize] as char);
        output.push(TABLE[(((first & 0x03) << 4) | (second.unwrap_or(0) >> 4)) as usize] as char);
        if let Some(second) = second {
            output
                .push(TABLE[(((second & 0x0f) << 2) | (third.unwrap_or(0) >> 6)) as usize] as char);
        }
        if let Some(third) = third {
            output.push(TABLE[(third & 0x3f) as usize] as char);
        }
    }
    output
}

fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    let mut values = Vec::with_capacity(input.len());
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        values.push(value);
    }
    if values.len() % 4 == 1 {
        return None;
    }
    let mut bytes = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        match chunk.len() {
            2 => {
                let (a, b) = (chunk[0], chunk[1]);
                bytes.push((a << 2) | (b >> 4));
            }
            3 => {
                let (a, b, c) = (chunk[0], chunk[1], chunk[2]);
                bytes.push((a << 2) | (b >> 4));
                bytes.push((b << 4) | (c >> 2));
            }
            4 => {
                let (a, b, c, d) = (chunk[0], chunk[1], chunk[2], chunk[3]);
                bytes.push((a << 2) | (b >> 4));
                bytes.push((b << 4) | (c >> 2));
                bytes.push((c << 6) | d);
            }
            _ => {}
        }
    }
    Some(bytes)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DiscoveryCursorToken {
    v: u32,
    sid: String,
    fp: String,
    offset: usize,
    rev: u64,
}

fn encode_discovery_cursor(token: &DiscoveryCursorToken) -> String {
    let bytes = serde_json::to_vec(token).unwrap_or_default();
    base64url_encode(&bytes)
}

fn decode_discovery_cursor(
    cursor: Option<&str>,
) -> Result<Option<DiscoveryCursorToken>, DiscoveryError> {
    let Some(cursor) = cursor.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if cursor.len() > DISCOVERY_MAX_CURSOR_LEN {
        return Err(DiscoveryError::invalid_cursor());
    }
    let bytes = base64url_decode(cursor).ok_or_else(DiscoveryError::invalid_cursor)?;
    let token: DiscoveryCursorToken =
        serde_json::from_slice(&bytes).map_err(|_| DiscoveryError::invalid_cursor())?;
    if token.v != DISCOVERY_CURSOR_VERSION
        || token.sid.is_empty()
        || token.sid.len() > 64
        || !token
            .sid
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        || token.fp.is_empty()
        || token.fp.len() > 128
    {
        return Err(DiscoveryError::invalid_cursor());
    }
    Ok(Some(token))
}

fn search_query_key(
    normalized_query: &str,
    normalized_artist: Option<&str>,
    provider_mask: u8,
) -> String {
    let artist = normalized_artist.unwrap_or_default();
    format!("q={normalized_query}\u{1f}a={artist}\u{1f}p={provider_mask}")
}

fn search_fingerprint(
    normalized_query: &str,
    normalized_artist: Option<&str>,
    provider_mask: u8,
) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"discovery-search-v1");
    hasher.update(normalized_query.as_bytes());
    hasher.update([0x1f]);
    hasher.update(normalized_artist.unwrap_or_default().as_bytes());
    hasher.update([0x1f]);
    hasher.update([provider_mask]);
    hex::encode(&hasher.finalize()[..16])
}

fn generate_discovery_sid() -> String {
    use sha2::{Digest, Sha256};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(unix_nanos_now().to_le_bytes());
    hasher.update(counter.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hex::encode(&hasher.finalize()[..16])
}

fn quality_cache_key(provider: &str, source_id: &str) -> String {
    format!("{provider}:{source_id}")
}

fn validate_quality_item(item: &QualityRequestItemDto) -> Result<(String, String), DiscoveryError> {
    let provider = item.provider.trim().to_ascii_lowercase();
    if !matches!(provider.as_str(), "youtube" | "soundcloud" | "local") {
        return Err(DiscoveryError::invalid_quality_batch(
            "quality provider must be youtube, soundcloud or local",
        ));
    }
    let source_id = item.source_id.trim();
    if source_id.is_empty()
        || source_id.len() > DISCOVERY_MAX_QUALITY_SOURCE_ID_CHARS
        || !source_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':'))
    {
        return Err(DiscoveryError::invalid_quality_batch(
            "quality source id is invalid",
        ));
    }
    Ok((provider, source_id.to_owned()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum QualityOutcome {
    Resolved(QualityInfo),
    Unavailable,
    Unsupported,
}

impl QualityOutcome {
    fn status(&self) -> QualityResolutionStatus {
        match self {
            Self::Resolved(_) => QualityResolutionStatus::Resolved,
            Self::Unavailable => QualityResolutionStatus::Unavailable,
            Self::Unsupported => QualityResolutionStatus::Unsupported,
        }
    }

    fn quality(&self) -> Option<QualityInfoDto> {
        match self {
            Self::Resolved(quality) => Some(QualityInfoDto::from(quality)),
            Self::Unavailable | Self::Unsupported => None,
        }
    }
}

trait DiscoveryBackend: Send + Sync {
    fn search_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<SearchPage, String>;
    fn suggestions(&self, query: &str) -> Result<Vec<ProviderSuggestionItem>, String>;
    fn quality_summary(&self, source_id: &str) -> Result<QualityInfo, String>;
}

struct InnertubeDiscoveryBackend {
    provider: Arc<InnertubeProvider>,
}

impl DiscoveryBackend for InnertubeDiscoveryBackend {
    fn search_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<SearchPage, String> {
        self.provider
            .search_page(SearchRequest::new(query, limit), cursor)
            .map_err(|error| error.to_string())
    }

    fn suggestions(&self, query: &str) -> Result<Vec<ProviderSuggestionItem>, String> {
        self.provider
            .search_suggestion_items(query)
            .map_err(|error| error.to_string())
    }

    fn quality_summary(&self, source_id: &str) -> Result<QualityInfo, String> {
        self.provider
            .audio_quality_summary(source_id)
            .map_err(|error| error.to_string())
    }
}

struct SoundCloudDiscoveryBackend {
    provider: Arc<SoundCloudAnonProvider>,
}

impl DiscoveryBackend for SoundCloudDiscoveryBackend {
    fn search_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<SearchPage, String> {
        self.provider
            .search_page(SearchRequest::new(query, limit), cursor)
            .map_err(|error| error.to_string())
    }

    fn suggestions(&self, _query: &str) -> Result<Vec<ProviderSuggestionItem>, String> {
        Ok(Vec::new())
    }

    fn quality_summary(&self, source_id: &str) -> Result<QualityInfo, String> {
        self.provider
            .audio_quality_summary(source_id)
            .map_err(|error| error.to_string())
    }
}

#[derive(Clone)]
struct FlightSlot<T> {
    #[allow(clippy::type_complexity)]
    outcome: Arc<(Mutex<Option<Result<T, DiscoveryError>>>, Condvar)>,
}

struct SingleFlight<T> {
    entries: Mutex<HashMap<String, FlightSlot<T>>>,
}

impl<T> SingleFlight<T> {
    fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }
}

impl<T> Default for SingleFlight<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> SingleFlight<T> {
    fn run<F>(&self, key: &str, wait_timeout: Duration, operation: F) -> Result<T, DiscoveryError>
    where
        F: FnOnce() -> Result<T, DiscoveryError>,
    {
        let (slot, is_leader) = {
            let mut entries = lock_unpoison(&self.entries);
            if let Some(existing) = entries.get(key) {
                (existing.clone(), false)
            } else {
                let slot = FlightSlot {
                    outcome: Arc::new((Mutex::new(None), Condvar::new())),
                };
                entries.insert(key.to_owned(), slot.clone());
                (slot, true)
            }
        };
        if is_leader {
            let outcome = operation();
            {
                let (mutex, ready) = &*slot.outcome;
                *lock_unpoison(mutex) = Some(outcome.clone());
                ready.notify_all();
            }
            let mut entries = lock_unpoison(&self.entries);
            let remove = entries
                .get(key)
                .is_some_and(|existing| Arc::ptr_eq(&existing.outcome, &slot.outcome));
            if remove {
                entries.remove(key);
            }
            outcome
        } else {
            let deadline = Instant::now() + wait_timeout;
            let (mutex, ready) = &*slot.outcome;
            let mut guard = lock_unpoison(mutex);
            loop {
                if let Some(outcome) = guard.as_ref() {
                    return outcome.clone();
                }
                let now = Instant::now();
                if now >= deadline {
                    return Err(DiscoveryError::new("timeout", "request timed out"));
                }
                let remaining = deadline.saturating_duration_since(now);
                let (next, _) = match ready.wait_timeout(guard, remaining) {
                    Ok(pair) => pair,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard = next;
            }
        }
    }
}

struct ProviderGate {
    active: Mutex<HashMap<String, usize>>,
    ready: Condvar,
}

impl Default for ProviderGate {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderGate {
    fn new() -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
            ready: Condvar::new(),
        }
    }

    fn acquire(self: &Arc<Self>, provider: &str) -> ProviderPermit {
        let mut active = lock_unpoison(&self.active);
        loop {
            let count = active.get(provider).copied().unwrap_or(0);
            if count < DISCOVERY_PROVIDER_CONCURRENCY {
                *active.entry(provider.to_owned()).or_default() += 1;
                return ProviderPermit {
                    gate: Arc::clone(self),
                    provider: provider.to_owned(),
                };
            }
            active = match self.ready.wait(active) {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
    }
}

struct ProviderPermit {
    gate: Arc<ProviderGate>,
    provider: String,
}

impl Drop for ProviderPermit {
    fn drop(&mut self) {
        let mut active = lock_unpoison(&self.gate.active);
        if let Some(count) = active.get_mut(&self.provider) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                active.remove(&self.provider);
            }
        }
        self.gate.ready.notify_all();
    }
}

#[derive(Clone, Debug, Default)]
struct ProviderPagination {
    started: bool,
    exhausted: bool,
    next_cursor: Option<String>,
    seen_cursors: HashSet<String>,
}

impl ProviderPagination {
    fn is_active(&self) -> bool {
        !self.exhausted
    }

    fn request_cursor(&self) -> Option<String> {
        if self.started {
            self.next_cursor.clone()
        } else {
            None
        }
    }

    fn apply_page(&mut self, previous_request_cursor: Option<&str>, next_cursor: Option<String>) {
        self.started = true;
        let Some(next_cursor) = next_cursor.filter(|value| !value.is_empty()) else {
            self.exhausted = true;
            self.next_cursor = None;
            return;
        };
        let repeated = previous_request_cursor == Some(next_cursor.as_str())
            || self.seen_cursors.contains(&next_cursor)
            || self.next_cursor.as_deref() == Some(next_cursor.as_str());
        if repeated {
            self.exhausted = true;
            self.next_cursor = None;
            return;
        }
        self.seen_cursors.insert(next_cursor.clone());
        self.next_cursor = Some(next_cursor);
    }

    fn mark_failed(&mut self) {
        self.exhausted = true;
        self.next_cursor = None;
    }
}

#[derive(Clone, Debug)]
struct SearchQueryState {
    sid: String,
    fingerprint: String,
    key: String,
    provider_query: String,
    revision: u64,
    next_order: u64,
    provider_rounds: u32,
    candidates: Vec<MergeCandidate>,
    merged: Vec<MergedResult>,
    seen_sources: HashSet<String>,
    youtube: ProviderPagination,
    soundcloud: ProviderPagination,
}

struct SearchCacheMeta {
    sid: String,
    last_access_secs: u64,
    last_access_seq: u64,
    result_count: usize,
}

struct SearchStateCache {
    states: HashMap<String, Arc<Mutex<SearchQueryState>>>,
    sid_to_key: HashMap<String, String>,
    meta: HashMap<String, SearchCacheMeta>,
    access_seq: u64,
    total_results: usize,
}

impl SearchStateCache {
    fn new() -> Self {
        Self {
            states: HashMap::new(),
            sid_to_key: HashMap::new(),
            meta: HashMap::new(),
            access_seq: 0,
            total_results: 0,
        }
    }

    fn remove_key(&mut self, key: &str) {
        if let Some(meta) = self.meta.remove(key) {
            self.total_results = self.total_results.saturating_sub(meta.result_count);
            self.sid_to_key.remove(&meta.sid);
        }
        self.states.remove(key);
    }

    fn prune_expired(&mut self, now: u64) {
        let expired: Vec<String> = self
            .meta
            .iter()
            .filter(|(_, meta)| {
                now.saturating_sub(meta.last_access_secs) >= DISCOVERY_SEARCH_CACHE_TTL_SECS
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in expired {
            self.remove_key(&key);
        }
    }

    fn enforce_limits(&mut self) {
        while (self.states.len() > DISCOVERY_SEARCH_CACHE_MAX_STATES
            || self.total_results > DISCOVERY_SEARCH_CACHE_MAX_RESULTS)
            && self.states.len() > 1
        {
            let Some(oldest_key) = self
                .meta
                .iter()
                .min_by_key(|(_, meta)| meta.last_access_seq)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.remove_key(&oldest_key);
        }
    }

    fn touch(&mut self, key: &str, now: u64) {
        self.access_seq = self.access_seq.saturating_add(1);
        let seq = self.access_seq;
        if let Some(meta) = self.meta.get_mut(key) {
            meta.last_access_secs = now;
            meta.last_access_seq = seq;
        }
    }

    fn get_by_key(&mut self, key: &str, now: u64) -> Option<Arc<Mutex<SearchQueryState>>> {
        self.prune_expired(now);
        let state = self.states.get(key).cloned()?;
        self.touch(key, now);
        Some(state)
    }

    fn get_by_sid(
        &mut self,
        sid: &str,
        now: u64,
    ) -> Option<(String, Arc<Mutex<SearchQueryState>>)> {
        self.prune_expired(now);
        let key = self.sid_to_key.get(sid).cloned()?;
        let state = self.states.get(&key).cloned()?;
        self.touch(&key, now);
        Some((key, state))
    }

    fn insert(
        &mut self,
        key: String,
        sid: String,
        state: Arc<Mutex<SearchQueryState>>,
        result_count: usize,
        now: u64,
    ) {
        self.access_seq = self.access_seq.saturating_add(1);
        let seq = self.access_seq;
        if let Some(old) = self.meta.get(&key) {
            self.total_results = self.total_results.saturating_sub(old.result_count);
        }
        self.states.insert(key.clone(), state);
        self.sid_to_key.insert(sid.clone(), key.clone());
        self.meta.insert(
            key,
            SearchCacheMeta {
                sid,
                last_access_secs: now,
                last_access_seq: seq,
                result_count,
            },
        );
        self.total_results = self.total_results.saturating_add(result_count);
        self.enforce_limits();
    }

    fn update_result_count(&mut self, key: &str, result_count: usize, now: u64) {
        self.access_seq = self.access_seq.saturating_add(1);
        let seq = self.access_seq;
        if let Some(meta) = self.meta.get_mut(key) {
            self.total_results = self
                .total_results
                .saturating_sub(meta.result_count)
                .saturating_add(result_count);
            meta.result_count = result_count;
            meta.last_access_secs = now;
            meta.last_access_seq = seq;
        }
        self.enforce_limits();
    }
}

struct SuggestionCacheEntry {
    suggestions: Vec<MusicSuggestionDto>,
    last_access_secs: u64,
    last_access_seq: u64,
}

struct SuggestionCache {
    entries: HashMap<String, SuggestionCacheEntry>,
    access_seq: u64,
}

impl SuggestionCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            access_seq: 0,
        }
    }

    fn get(&mut self, key: &str, now: u64) -> Option<Vec<MusicSuggestionDto>> {
        self.prune(now);
        self.access_seq = self.access_seq.saturating_add(1);
        let seq = self.access_seq;
        let entry = self.entries.get_mut(key)?;
        entry.last_access_secs = now;
        entry.last_access_seq = seq;
        Some(entry.suggestions.clone())
    }

    fn insert(&mut self, key: String, suggestions: Vec<MusicSuggestionDto>, now: u64) {
        self.prune(now);
        self.access_seq = self.access_seq.saturating_add(1);
        let seq = self.access_seq;
        self.entries.insert(
            key,
            SuggestionCacheEntry {
                suggestions,
                last_access_secs: now,
                last_access_seq: seq,
            },
        );
        while self.entries.len() > DISCOVERY_SUGGESTION_CACHE_MAX {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_access_seq)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.entries.remove(&oldest);
        }
    }

    fn prune(&mut self, now: u64) {
        self.entries.retain(|_, entry| {
            now.saturating_sub(entry.last_access_secs) < DISCOVERY_SUGGESTION_CACHE_TTL_SECS
        });
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct QualityCacheEntry {
    provider: String,
    source_id: String,
    #[serde(default)]
    quality: Option<QualityInfo>,
    #[serde(default)]
    negative: bool,
    #[serde(default)]
    fetched_at_secs: u64,
    #[serde(default)]
    last_access: u64,
}

#[derive(Serialize, Deserialize)]
struct QualityCacheFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: Vec<QualityCacheEntry>,
}

struct PersistentQualityCache {
    loaded_path: Option<PathBuf>,
    entries: HashMap<String, QualityCacheEntry>,
    access_seq: u64,
    dirty: bool,
}

impl PersistentQualityCache {
    fn new() -> Self {
        Self {
            loaded_path: None,
            entries: HashMap::new(),
            access_seq: 0,
            dirty: false,
        }
    }

    fn ensure_loaded(&mut self, path: Option<&Path>) {
        let Some(path) = path else {
            return;
        };
        if self.loaded_path.as_deref() == Some(path) {
            return;
        }
        self.loaded_path = Some(path.to_path_buf());
        self.entries.clear();
        let Ok(text) = fs::read_to_string(path) else {
            return;
        };
        let Ok(file) = serde_json::from_str::<QualityCacheFile>(&text) else {
            return;
        };
        if file.version != QUALITY_CACHE_VERSION {
            return;
        }
        let mut entries: Vec<QualityCacheEntry> = file
            .entries
            .into_iter()
            .filter(|entry| {
                !entry.provider.trim().is_empty()
                    && !entry.source_id.trim().is_empty()
                    && entry.fetched_at_secs > 0
            })
            .collect();
        if entries.len() > DISCOVERY_QUALITY_CACHE_MAX {
            entries.sort_by_key(|entry| entry.last_access);
            let remove_count = entries.len() - DISCOVERY_QUALITY_CACHE_MAX;
            entries.drain(..remove_count);
        }
        for entry in entries {
            self.access_seq = self.access_seq.max(entry.last_access);
            self.entries
                .insert(quality_cache_key(&entry.provider, &entry.source_id), entry);
        }
    }

    fn is_expired(entry: &QualityCacheEntry, now: u64) -> bool {
        let ttl = if entry.negative {
            DISCOVERY_QUALITY_NEGATIVE_TTL_SECS
        } else {
            DISCOVERY_QUALITY_POSITIVE_TTL_SECS
        };
        now.saturating_sub(entry.fetched_at_secs) >= ttl
    }

    fn lookup(&mut self, provider: &str, source_id: &str, now: u64) -> Option<QualityCacheEntry> {
        let key = quality_cache_key(provider, source_id);
        let expired = self
            .entries
            .get(&key)
            .is_some_and(|entry| Self::is_expired(entry, now));
        if expired {
            self.entries.remove(&key);
            return None;
        }
        self.access_seq = self.access_seq.saturating_add(1);
        let seq = self.access_seq;
        let entry = self.entries.get_mut(&key)?;
        entry.last_access = seq;
        Some(entry.clone())
    }

    fn insert(&mut self, provider: &str, source_id: &str, outcome: &QualityOutcome, now: u64) {
        let (quality, negative) = match outcome {
            QualityOutcome::Resolved(quality) => (Some(quality.clone()), false),
            QualityOutcome::Unavailable => (None, true),
            QualityOutcome::Unsupported => return,
        };
        let key = quality_cache_key(provider, source_id);
        self.access_seq = self.access_seq.saturating_add(1);
        let seq = self.access_seq;
        self.entries.insert(
            key,
            QualityCacheEntry {
                provider: provider.to_owned(),
                source_id: source_id.to_owned(),
                quality,
                negative,
                fetched_at_secs: now,
                last_access: seq,
            },
        );
        self.enforce_max();
        self.dirty = true;
    }

    fn enforce_max(&mut self) {
        while self.entries.len() > DISCOVERY_QUALITY_CACHE_MAX {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_access)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.entries.remove(&oldest);
        }
    }

    fn persist_if_dirty(&mut self, path: Option<&Path>) {
        let Some(path) = path else {
            return;
        };
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let mut entries: Vec<QualityCacheEntry> = self.entries.values().cloned().collect();
        entries.sort_by(|left, right| {
            left.provider
                .cmp(&right.provider)
                .then_with(|| left.source_id.cmp(&right.source_id))
        });
        let file = QualityCacheFile {
            version: QUALITY_CACHE_VERSION,
            entries,
        };
        if let Ok(bytes) = serde_json::to_vec(&file) {
            let _ = write_json_atomic(path, &bytes);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ArtistMetadataRecord {
    key: String,
    display_name: String,
    #[serde(default)]
    providers: Vec<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    avatar_ref: Option<String>,
    #[serde(default)]
    fetched_at_secs: u64,
    #[serde(default)]
    negative: bool,
    #[serde(default)]
    last_access: u64,
}

#[derive(Serialize, Deserialize)]
struct ArtistCacheFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: Vec<ArtistMetadataRecord>,
}

struct PersistentArtistCache {
    loaded_path: Option<PathBuf>,
    entries: HashMap<String, ArtistMetadataRecord>,
    access_seq: u64,
    dirty: bool,
}

impl PersistentArtistCache {
    fn new() -> Self {
        Self {
            loaded_path: None,
            entries: HashMap::new(),
            access_seq: 0,
            dirty: false,
        }
    }

    fn ensure_loaded(&mut self, path: Option<&Path>) {
        let Some(path) = path else {
            return;
        };
        if self.loaded_path.as_deref() == Some(path) {
            return;
        }
        self.loaded_path = Some(path.to_path_buf());
        self.entries.clear();
        let Ok(text) = fs::read_to_string(path) else {
            return;
        };
        let Ok(file) = serde_json::from_str::<ArtistCacheFile>(&text) else {
            return;
        };
        if file.version != ARTIST_CACHE_VERSION {
            return;
        }
        let mut entries: Vec<ArtistMetadataRecord> = file
            .entries
            .into_iter()
            .filter(|entry| !entry.key.is_empty() && !entry.display_name.trim().is_empty())
            .collect();
        if entries.len() > DISCOVERY_ARTIST_CACHE_MAX {
            entries.sort_by_key(|entry| entry.last_access);
            let remove_count = entries.len() - DISCOVERY_ARTIST_CACHE_MAX;
            entries.drain(..remove_count);
        }
        for entry in entries {
            self.access_seq = self.access_seq.max(entry.last_access);
            self.entries.insert(entry.key.clone(), entry);
        }
    }

    fn is_expired(entry: &ArtistMetadataRecord, now: u64) -> bool {
        let ttl = if entry.negative {
            DISCOVERY_ARTIST_NEGATIVE_TTL_SECS
        } else {
            DISCOVERY_ARTIST_CACHE_TTL_SECS
        };
        now.saturating_sub(entry.fetched_at_secs) >= ttl
    }

    fn lookup(&mut self, key: &str, now: u64) -> Option<ArtistMetadataRecord> {
        let expired = self
            .entries
            .get(key)
            .is_some_and(|entry| Self::is_expired(entry, now));
        if expired {
            self.entries.remove(key);
            return None;
        }
        self.access_seq = self.access_seq.saturating_add(1);
        let seq = self.access_seq;
        let entry = self.entries.get_mut(key)?;
        entry.last_access = seq;
        Some(entry.clone())
    }

    fn upsert(&mut self, mut record: ArtistMetadataRecord, now: u64) {
        self.access_seq = self.access_seq.saturating_add(1);
        let seq = self.access_seq;
        record.last_access = seq;
        if record.fetched_at_secs == 0 {
            record.fetched_at_secs = now;
        }
        if let Some(existing) = self.entries.get(&record.key) {
            // Preserve previously observed aliases/providers and avatar references.
            for provider in &existing.providers {
                if !record.providers.contains(provider) {
                    record.providers.push(provider.clone());
                }
            }
            for alias in &existing.aliases {
                if !record.aliases.contains(alias) {
                    record.aliases.push(alias.clone());
                }
            }
            if record.avatar_ref.is_none() {
                record.avatar_ref = existing.avatar_ref.clone();
            }
        }
        self.entries.insert(record.key.clone(), record);
        while self.entries.len() > DISCOVERY_ARTIST_CACHE_MAX {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_access)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.dirty = true;
    }

    fn persist_if_dirty(&mut self, path: Option<&Path>) {
        let Some(path) = path else {
            return;
        };
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let mut entries: Vec<ArtistMetadataRecord> = self.entries.values().cloned().collect();
        entries.sort_by(|left, right| left.key.cmp(&right.key));
        let file = ArtistCacheFile {
            version: ARTIST_CACHE_VERSION,
            entries,
        };
        if let Ok(bytes) = serde_json::to_vec(&file) {
            let _ = write_json_atomic(path, &bytes);
        }
    }
}

fn write_json_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "cache path has no parent".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("cache.json");
    let temp = path.with_file_name(format!(
        ".{file_name}-{}-{}.part",
        std::process::id(),
        unix_nanos_now()
    ));
    fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error.to_string());
    }
    Ok(())
}

#[derive(Clone, Debug)]
struct RecentAuthorInfo {
    display_name: String,
    provider: String,
    cached: bool,
    local: bool,
}

type DiscoveryClock = Arc<dyn Fn() -> u64 + Send + Sync>;

struct DiscoveryDeps {
    innertube: InnertubeSlot,
    soundcloud: SoundCloudSlot,
    provider_health: Arc<Mutex<ProviderHealthState>>,
    settings: Arc<Mutex<AppSettings>>,
    audio_cache_dir: Arc<OnceLock<PathBuf>>,
    discovery_cache_dir: Arc<OnceLock<PathBuf>>,
    collection: Arc<CollectionManager>,
    history: Arc<Mutex<Vec<TrackHistoryEntryDto>>>,
}

#[derive(Clone, Debug)]
struct DiscoveryPage {
    results: Vec<MergedResult>,
    next_cursor: Option<String>,
    artist_filter: Option<String>,
}

/// Shared discovery service used by Master commands and the guest server.
///
/// It owns the bounded search/suggestion LRU caches, persisted quality/artist metadata caches,
/// in-flight request coalescing and provider concurrency gates for one Master process.
struct DiscoveryService {
    innertube: InnertubeSlot,
    soundcloud: SoundCloudSlot,
    provider_health: Arc<Mutex<ProviderHealthState>>,
    settings: Arc<Mutex<AppSettings>>,
    audio_cache_dir: Arc<OnceLock<PathBuf>>,
    discovery_cache_dir: Arc<OnceLock<PathBuf>>,
    collection: Arc<CollectionManager>,
    history: Arc<Mutex<Vec<TrackHistoryEntryDto>>>,
    clock: Mutex<DiscoveryClock>,
    search_cache: Mutex<SearchStateCache>,
    suggestion_cache: Mutex<SuggestionCache>,
    quality_cache: Mutex<PersistentQualityCache>,
    artist_cache: Mutex<PersistentArtistCache>,
    search_inflight: SingleFlight<DiscoveryPage>,
    suggestion_inflight: SingleFlight<Vec<MusicSuggestionDto>>,
    quality_inflight: SingleFlight<QualityOutcome>,
    artist_inflight: SingleFlight<ArtistMetadataRecord>,
    provider_gate: Arc<ProviderGate>,
    recent_authors: Mutex<BTreeMap<String, RecentAuthorInfo>>,
    test_backends: Mutex<HashMap<String, Arc<dyn DiscoveryBackend>>>,
}

impl DiscoveryService {
    fn new(deps: DiscoveryDeps) -> Self {
        let clock: DiscoveryClock = Arc::new(unix_secs_now);
        Self {
            innertube: deps.innertube,
            soundcloud: deps.soundcloud,
            provider_health: deps.provider_health,
            settings: deps.settings,
            audio_cache_dir: deps.audio_cache_dir,
            discovery_cache_dir: deps.discovery_cache_dir,
            collection: deps.collection,
            history: deps.history,
            clock: Mutex::new(clock),
            search_cache: Mutex::new(SearchStateCache::new()),
            suggestion_cache: Mutex::new(SuggestionCache::new()),
            quality_cache: Mutex::new(PersistentQualityCache::new()),
            artist_cache: Mutex::new(PersistentArtistCache::new()),
            search_inflight: SingleFlight::new(),
            suggestion_inflight: SingleFlight::new(),
            quality_inflight: SingleFlight::new(),
            artist_inflight: SingleFlight::new(),
            provider_gate: Arc::new(ProviderGate::new()),
            recent_authors: Mutex::new(BTreeMap::new()),
            test_backends: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(test)]
    fn set_clock(&self, clock: DiscoveryClock) {
        *lock_unpoison(&self.clock) = clock;
    }

    #[cfg(test)]
    fn set_test_backend(&self, provider: &str, backend: Arc<dyn DiscoveryBackend>) {
        lock_unpoison(&self.test_backends).insert(provider.to_owned(), backend);
    }

    fn now(&self) -> u64 {
        let clock = lock_unpoison(&self.clock).clone();
        clock()
    }

    fn audio_cache_path(&self) -> PathBuf {
        self.audio_cache_dir
            .get()
            .cloned()
            .unwrap_or_else(|| std::env::temp_dir().join("party-player-audio"))
    }

    fn discovery_dir(&self) -> Option<PathBuf> {
        if let Some(path) = self.discovery_cache_dir.get() {
            return Some(path.clone());
        }
        let audio = self.audio_cache_dir.get()?;
        let base = if audio.file_name().and_then(|name| name.to_str()) == Some("audio") {
            audio.parent().unwrap_or(audio).to_path_buf()
        } else {
            audio.clone()
        };
        Some(base.join("discovery"))
    }

    fn quality_cache_path(&self) -> Option<PathBuf> {
        Some(self.discovery_dir()?.join("quality-cache.json"))
    }

    fn artist_cache_path(&self) -> Option<PathBuf> {
        Some(self.discovery_dir()?.join("artist-cache.json"))
    }

    fn provider_mask(&self) -> u8 {
        let health = lock_unpoison(&self.provider_health);
        let mut mask = 0_u8;
        if health.provider_available("youtube") {
            mask |= 1;
        }
        if health.provider_available("soundcloud") {
            mask |= 2;
        }
        mask
    }

    fn provider_is_available(&self, provider: &str) -> bool {
        lock_unpoison(&self.provider_health).provider_available(provider)
    }

    fn backend(&self, provider: &str) -> Result<Arc<dyn DiscoveryBackend>, DiscoveryError> {
        if let Some(backend) = lock_unpoison(&self.test_backends).get(provider).cloned() {
            return Ok(backend);
        }
        match provider {
            "youtube" => {
                let provider = innertube_from_slot(&self.innertube)
                    .map_err(|_| DiscoveryError::provider_failed())?;
                Ok(Arc::new(InnertubeDiscoveryBackend { provider }))
            }
            "soundcloud" => {
                let provider = soundcloud_from_slot(&self.soundcloud)
                    .map_err(|_| DiscoveryError::provider_failed())?;
                Ok(Arc::new(SoundCloudDiscoveryBackend { provider }))
            }
            _ => Err(DiscoveryError::new(
                "provider_error",
                "Unsupported search provider",
            )),
        }
    }

    fn fetch_backend_page(
        &self,
        provider: &str,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<SearchPage, String> {
        let backend = self.backend(provider).map_err(|error| error.message)?;
        backend.search_page(query, cursor, limit)
    }

    fn duration_filter_opt(&self) -> Option<GuestSearchDurationFilter> {
        let settings = self.settings.lock().ok()?;
        Some(GuestSearchDurationFilter {
            enabled: settings.search_duration_filter_enabled,
            minutes: clamp_search_duration_filter_minutes(settings.search_duration_filter_minutes),
        })
    }

    fn record_recent_author(&self, artist: Option<&str>, provider: &str, cached: bool) {
        let Some(artist) = sanitize_artist_metadata(artist.map(str::to_owned)) else {
            return;
        };
        let key = normalize_artist_key(&artist);
        if key.is_empty() {
            return;
        }
        let mut authors = lock_unpoison(&self.recent_authors);
        let entry = authors.entry(key).or_insert_with(|| RecentAuthorInfo {
            display_name: artist,
            provider: provider.to_owned(),
            cached,
            local: false,
        });
        entry.cached |= cached;
        if authors.len() > DISCOVERY_RECENT_AUTHORS_MAX
            && let Some(first) = authors.keys().next().cloned()
        {
            authors.remove(&first);
        }
    }

    fn quality_lookup_positive(&self, provider: &str, source_id: &str) -> Option<QualityInfo> {
        let now = self.now();
        let path = self.quality_cache_path();
        let mut cache = lock_unpoison(&self.quality_cache);
        cache.ensure_loaded(path.as_deref());
        let entry = cache.lookup(provider, source_id, now)?;
        if entry.negative { None } else { entry.quality }
    }

    fn flush_quality_cache(&self) {
        let path = self.quality_cache_path();
        let mut cache = lock_unpoison(&self.quality_cache);
        cache.ensure_loaded(path.as_deref());
        cache.persist_if_dirty(path.as_deref());
    }

    fn flush_artist_cache(&self) {
        let path = self.artist_cache_path();
        let mut cache = lock_unpoison(&self.artist_cache);
        cache.ensure_loaded(path.as_deref());
        cache.persist_if_dirty(path.as_deref());
    }

    fn observe_artist(
        &self,
        display_name: &str,
        provider: Option<&str>,
        cached: bool,
        local: bool,
    ) {
        let Some(display_name) = sanitize_artist_metadata(Some(display_name.to_owned())) else {
            return;
        };
        let key = normalize_artist_key(&display_name);
        if key.is_empty() {
            return;
        }
        let now = self.now();
        let path = self.artist_cache_path();
        let mut cache = lock_unpoison(&self.artist_cache);
        cache.ensure_loaded(path.as_deref());
        let existing = cache.lookup(&key, now);
        let mut providers = existing
            .as_ref()
            .map(|entry| entry.providers.clone())
            .unwrap_or_default();
        if let Some(provider) = provider {
            let provider = provider.trim().to_ascii_lowercase();
            if !provider.is_empty() && !providers.contains(&provider) {
                providers.push(provider);
            }
        }
        if local && !providers.contains(&"local".to_owned()) {
            providers.push("local".to_owned());
        }
        let mut aliases = existing
            .as_ref()
            .map(|entry| entry.aliases.clone())
            .unwrap_or_default();
        if let Some(existing) = existing.as_ref()
            && !existing.display_name.eq_ignore_ascii_case(&display_name)
            && !aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(&existing.display_name))
        {
            aliases.push(existing.display_name.clone());
        }
        let _ = cached;
        let record = ArtistMetadataRecord {
            key: key.clone(),
            display_name,
            providers,
            aliases,
            avatar_ref: existing.as_ref().and_then(|entry| entry.avatar_ref.clone()),
            fetched_at_secs: now,
            negative: false,
            last_access: 0,
        };
        cache.upsert(record, now);
    }

    fn local_track_quality(&self, track: &CollectionTrackDto) -> Option<QualityInfo> {
        if let Some(quality) = track.quality.clone() {
            return Some(quality);
        }
        let extension = track
            .file_name
            .as_deref()
            .and_then(|name| Path::new(name).extension().and_then(|ext| ext.to_str()))
            .map(str::to_owned)
            .or_else(|| {
                self.collection
                    .path_for_source(&track.source_id)
                    .and_then(|path| {
                        path.extension()
                            .and_then(|ext| ext.to_str())
                            .map(str::to_owned)
                    })
            });
        extension
            .and_then(|extension| {
                quality_from_local_properties(
                    &extension,
                    track.bitrate_kbps,
                    track.sample_rate_hz,
                    track.bit_depth,
                    track.channels,
                )
            })
            .or_else(|| {
                track
                    .format
                    .as_deref()
                    .and_then(|format| quality_from_extension(format, track.bitrate_kbps))
            })
    }

    fn local_search_candidates(
        &self,
        normalized_query: &str,
        artist_filter: Option<&str>,
    ) -> Vec<MergeCandidate> {
        let snapshot = self.collection.snapshot();
        let query_terms: Vec<&str> = normalized_query.split_whitespace().collect();
        let mut candidates = Vec::new();
        for track in snapshot.tracks {
            if track.provider != "local" || !track.cached {
                continue;
            }
            let artist = sanitize_artist_metadata(track.artist.clone());
            if let Some(filter) = artist_filter
                && !artist_matches(filter, artist.as_deref().unwrap_or_default())
            {
                continue;
            }
            let title_key = normalize_words(&track.title);
            let artist_key = artist
                .as_deref()
                .map(normalize_artist_key)
                .unwrap_or_default();
            let haystack = format!("{title_key} {artist_key}");
            let haystack_words: Vec<&str> = haystack.split_whitespace().collect();
            let matches_query = query_terms.is_empty()
                || query_terms.iter().all(|term| haystack_words.contains(term));
            if !matches_query {
                continue;
            }
            let order = candidates.len() as u64;
            let quality = self.local_track_quality(&track);
            let mut candidate = MergeCandidate::new("local", track.source_id, track.title, order);
            candidate.artist = artist;
            candidate.duration_secs = track
                .duration_secs
                .filter(|duration| duration.is_finite() && *duration > 0.0)
                .map(|duration| duration.round() as u64);
            candidate.cached = false;
            candidate.origin = Some("folder".to_owned());
            candidate.local = true;
            candidate.quality = quality;
            candidates.push(candidate);
        }

        // Host-verified cached tracks from playback history are searchable even when a provider
        // is unavailable. They are ordinary cached rows and never merge with local-only rows.
        let history = self
            .history
            .lock()
            .map(|entries| entries.clone())
            .unwrap_or_default();
        let mut seen_cached = HashSet::new();
        for entry in history {
            let provider = entry.provider.trim().to_ascii_lowercase();
            if !matches!(provider.as_str(), "youtube" | "soundcloud") {
                continue;
            }
            let source_id = entry.source_id.trim();
            if source_id.is_empty() || !seen_cached.insert((provider.clone(), source_id.to_owned()))
            {
                continue;
            }
            let Some(cached_path) = cached_audio_path_in(
                &self.audio_cache_path(),
                &self.collection,
                &provider,
                source_id,
            ) else {
                continue;
            };
            let artist = sanitize_artist_metadata(entry.artist.clone());
            if let Some(filter) = artist_filter
                && !artist_matches(filter, artist.as_deref().unwrap_or_default())
            {
                continue;
            }
            let artist_key = artist
                .as_deref()
                .map(normalize_artist_key)
                .unwrap_or_default();
            let haystack = format!("{} {artist_key}", normalize_words(&entry.title));
            let haystack_words: Vec<&str> = haystack.split_whitespace().collect();
            let matches_query = query_terms.is_empty()
                || query_terms.iter().all(|term| haystack_words.contains(term));
            if !matches_query {
                continue;
            }
            let quality = cached_path
                .extension()
                .and_then(|extension| extension.to_str())
                .and_then(|extension| quality_from_extension(extension, None));
            let order = candidates.len() as u64;
            let mut candidate =
                MergeCandidate::new(provider.clone(), source_id, entry.title, order);
            candidate.artist = artist;
            candidate.thumbnail_url = Some(format!("/api/thumbnail/{provider}/{source_id}"));
            candidate.cached = true;
            candidate.origin = Some("cache".to_owned());
            candidate.quality = quality;
            candidates.push(candidate);
        }
        candidates
    }

    fn new_search_state(
        &self,
        query: &str,
        artist_filter: Option<&str>,
        normalized_query: &str,
        normalized_artist: Option<&str>,
        key: &str,
        fingerprint: &str,
    ) -> SearchQueryState {
        let local_candidates = self.local_search_candidates(normalized_query, artist_filter);
        let next_order = local_candidates.len() as u64;
        let merged = build_merged_result(&local_candidates);
        let provider_query = match artist_filter {
            Some(artist) => {
                if normalized_artist == Some(normalized_query) {
                    artist.to_owned()
                } else {
                    format!("{artist} {query}")
                }
            }
            None => query.to_owned(),
        };
        SearchQueryState {
            sid: generate_discovery_sid(),
            fingerprint: fingerprint.to_owned(),
            key: key.to_owned(),
            provider_query,
            revision: 0,
            next_order,
            provider_rounds: 0,
            candidates: local_candidates,
            merged,
            seen_sources: HashSet::new(),
            youtube: ProviderPagination::default(),
            soundcloud: ProviderPagination::default(),
        }
    }

    fn candidate_from_provider_result(
        &self,
        provider: &str,
        result: SearchResult,
        order: u64,
        artist_filter: Option<&str>,
    ) -> Option<MergeCandidate> {
        let artist = sanitize_artist_metadata(result.artist.or(result.author));
        if let Some(filter) = artist_filter
            && !artist_matches(filter, artist.as_deref().unwrap_or_default())
        {
            return None;
        }
        let cached_path = cached_audio_path_in(
            &self.audio_cache_path(),
            &self.collection,
            provider,
            &result.source_id,
        );
        let cached = cached_path.is_some();
        let cached_quality = cached_path
            .as_deref()
            .and_then(|path| path.extension().and_then(|ext| ext.to_str()))
            .and_then(|ext| quality_from_extension(ext, None));
        let quality = cached_quality.or(result.quality_hint);
        let thumbnail_url = match provider {
            "youtube" | "soundcloud" => {
                Some(format!("/api/thumbnail/{provider}/{}", result.source_id))
            }
            _ => None,
        };
        self.record_recent_author(artist.as_deref(), provider, cached);
        Some(MergeCandidate {
            provider: provider.to_owned(),
            source_id: result.source_id,
            title: result.title,
            artist,
            duration_secs: result.duration_secs,
            url: result.url,
            thumbnail_url,
            cached,
            origin: cached.then(|| "cache".to_owned()),
            local: false,
            album: sanitize_discovery_text(result.album.as_deref(), 250),
            album_artist: sanitize_discovery_text(result.album_artist.as_deref(), 250),
            track_number: result.track_number,
            year: result.year,
            quality,
            order,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_search_page(
        &self,
        query: &str,
        artist_filter: Option<&str>,
        normalized_query: &str,
        normalized_artist: Option<&str>,
        provider_mask: u8,
        key: &str,
        fingerprint: &str,
        token: Option<&DiscoveryCursorToken>,
        limit: usize,
    ) -> Result<DiscoveryPage, DiscoveryError> {
        let now = self.now();
        let (state_arc, created_new) = if let Some(token) = token {
            if token.v != DISCOVERY_CURSOR_VERSION || token.fp != fingerprint {
                return Err(DiscoveryError::cursor_expired());
            }
            let found = {
                let mut cache = lock_unpoison(&self.search_cache);
                cache.get_by_sid(&token.sid, now)
            };
            let Some((state_key, state_arc)) = found else {
                return Err(DiscoveryError::cursor_expired());
            };
            if state_key != key {
                return Err(DiscoveryError::cursor_expired());
            }
            (state_arc, false)
        } else {
            let existing = {
                let mut cache = lock_unpoison(&self.search_cache);
                cache.get_by_key(key, now)
            };
            if let Some(state_arc) = existing {
                (state_arc, false)
            } else {
                let built = self.new_search_state(
                    query,
                    artist_filter,
                    normalized_query,
                    normalized_artist,
                    key,
                    fingerprint,
                );
                let built_sid = built.sid.clone();
                let built_arc = Arc::new(Mutex::new(built));
                {
                    let mut cache = lock_unpoison(&self.search_cache);
                    if let Some(existing) = cache.get_by_key(key, now) {
                        (existing, false)
                    } else {
                        cache.insert(
                            key.to_owned(),
                            built_sid,
                            Arc::clone(&built_arc),
                            built_arc
                                .lock()
                                .map(|state| state.merged.len())
                                .unwrap_or(0),
                            now,
                        );
                        (built_arc, true)
                    }
                }
            }
        };
        let offset = token.map(|token| token.offset).unwrap_or(0);
        let page_result: Result<(Vec<MergedResult>, Option<String>, usize), DiscoveryError> = {
            let mut state = lock_unpoison(&state_arc);
            if state.key != key || state.fingerprint != fingerprint {
                return Err(DiscoveryError::cursor_expired());
            }
            if let Some(token) = token
                && (token.sid != state.sid || token.fp != state.fingerprint)
            {
                return Err(DiscoveryError::cursor_expired());
            }
            if offset > state.merged.len() {
                return Err(DiscoveryError::cursor_expired());
            }
            let target = offset.saturating_add(limit);
            let mut budget = DISCOVERY_REFILL_MAX_CALLS;
            let mut had_success = false;
            let mut had_error = false;
            let refill_allowed = token.is_some() || created_new || state.provider_rounds == 0;
            while refill_allowed
                && (state.merged.len() < target || state.provider_rounds == 0)
                && budget > 0
            {
                let youtube_active = (provider_mask & 1 != 0) && state.youtube.is_active();
                let soundcloud_active = (provider_mask & 2 != 0) && state.soundcloud.is_active();
                if !youtube_active && !soundcloud_active {
                    break;
                }
                let youtube_cursor = if youtube_active {
                    state.youtube.request_cursor()
                } else {
                    None
                };
                let soundcloud_cursor = if soundcloud_active {
                    state.soundcloud.request_cursor()
                } else {
                    None
                };
                let provider_query = state.provider_query.clone();
                let request_limit = limit.clamp(1, 20);
                let (youtube_result, soundcloud_result) = std::thread::scope(|scope| {
                    let youtube_handle = if youtube_active {
                        Some(scope.spawn(|| {
                            self.fetch_backend_page(
                                "youtube",
                                &provider_query,
                                youtube_cursor.as_deref(),
                                request_limit,
                            )
                        }))
                    } else {
                        None
                    };
                    let soundcloud_handle = if soundcloud_active {
                        Some(scope.spawn(|| {
                            self.fetch_backend_page(
                                "soundcloud",
                                &provider_query,
                                soundcloud_cursor.as_deref(),
                                request_limit,
                            )
                        }))
                    } else {
                        None
                    };
                    (
                        youtube_handle.map(|handle| {
                            handle
                                .join()
                                .unwrap_or_else(|_| Err("youtube search task failed".to_owned()))
                        }),
                        soundcloud_handle.map(|handle| {
                            handle
                                .join()
                                .unwrap_or_else(|_| Err("soundcloud search task failed".to_owned()))
                        }),
                    )
                });
                let calls = usize::from(youtube_active) + usize::from(soundcloud_active);
                budget = budget.saturating_sub(calls);
                state.provider_rounds = state.provider_rounds.saturating_add(1);

                let youtube_results = match youtube_result {
                    Some(Ok(page)) => {
                        had_success = true;
                        state
                            .youtube
                            .apply_page(youtube_cursor.as_deref(), page.next_cursor);
                        page.results
                    }
                    Some(Err(_)) => {
                        had_error = true;
                        state.youtube.mark_failed();
                        Vec::new()
                    }
                    None => Vec::new(),
                };
                let soundcloud_results = match soundcloud_result {
                    Some(Ok(page)) => {
                        had_success = true;
                        state
                            .soundcloud
                            .apply_page(soundcloud_cursor.as_deref(), page.next_cursor);
                        page.results
                    }
                    Some(Err(_)) => {
                        had_error = true;
                        state.soundcloud.mark_failed();
                        Vec::new()
                    }
                    None => Vec::new(),
                };

                let mut youtube_iter = youtube_results.into_iter();
                let mut soundcloud_iter = soundcloud_results.into_iter();
                loop {
                    let mut any = false;
                    if let Some(result) = youtube_iter.next() {
                        any = true;
                        let source_key = format!("youtube:{}", result.source_id.trim());
                        if state.seen_sources.insert(source_key) {
                            let order = state.next_order;
                            if let Some(candidate) = self.candidate_from_provider_result(
                                "youtube",
                                result,
                                order,
                                artist_filter,
                            ) {
                                state.next_order = state.next_order.saturating_add(1);
                                state.candidates.push(candidate);
                            }
                        }
                    }
                    if let Some(result) = soundcloud_iter.next() {
                        any = true;
                        let source_key = format!("soundcloud:{}", result.source_id.trim());
                        if state.seen_sources.insert(source_key) {
                            let order = state.next_order;
                            if let Some(candidate) = self.candidate_from_provider_result(
                                "soundcloud",
                                result,
                                order,
                                artist_filter,
                            ) {
                                state.next_order = state.next_order.saturating_add(1);
                                state.candidates.push(candidate);
                            }
                        }
                    }
                    if !any {
                        break;
                    }
                }
                let merged = build_merged_result(&state.candidates);
                state.merged = merged;
            }
            if !had_success && had_error && state.merged.is_empty() {
                Err(DiscoveryError::provider_failed())
            } else {
                let merged_len = state.merged.len();
                let start = offset.min(merged_len);
                let end = start.saturating_add(limit).min(merged_len);
                let results = state.merged[start..end].to_vec();
                let providers_remaining = ((provider_mask & 1 != 0) && state.youtube.is_active())
                    || ((provider_mask & 2 != 0) && state.soundcloud.is_active());
                let has_more = end < merged_len || providers_remaining;
                let next_cursor = if has_more {
                    state.revision = state.revision.saturating_add(1);
                    let next = DiscoveryCursorToken {
                        v: DISCOVERY_CURSOR_VERSION,
                        sid: state.sid.clone(),
                        fp: state.fingerprint.clone(),
                        offset: end,
                        rev: state.revision,
                    };
                    Some(encode_discovery_cursor(&next))
                } else {
                    None
                };
                Ok((results, next_cursor, merged_len))
            }
        };
        match page_result {
            Ok((results, next_cursor, result_count)) => {
                {
                    let mut cache = lock_unpoison(&self.search_cache);
                    cache.update_result_count(key, result_count, self.now());
                }
                Ok(DiscoveryPage {
                    results,
                    next_cursor,
                    artist_filter: artist_filter.map(str::to_owned),
                })
            }
            Err(error) => {
                if created_new {
                    let mut cache = lock_unpoison(&self.search_cache);
                    cache.remove_key(key);
                }
                Err(error)
            }
        }
    }

    fn search_merged_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
        artist: Option<&str>,
    ) -> Result<DiscoveryPage, DiscoveryError> {
        let query = validate_discovery_query(query)?;
        let artist_filter = match artist {
            Some(raw) if raw.trim().is_empty() => None,
            Some(raw) => Some(validate_discovery_artist(raw)?),
            None => None,
        };
        if limit == 0 {
            return Ok(DiscoveryPage {
                results: Vec::new(),
                next_cursor: None,
                artist_filter,
            });
        }
        let limit = limit.min(20);
        let token = decode_discovery_cursor(cursor)?;
        let provider_mask = self.provider_mask();
        if provider_mask == 0 {
            return Err(DiscoveryError::new(
                "providers_unavailable",
                "Search providers are unavailable",
            ));
        }
        let normalized_query = normalize_words(&query);
        let normalized_artist = artist_filter
            .as_deref()
            .map(normalize_artist_key)
            .filter(|value| !value.is_empty());
        let key = search_query_key(
            &normalized_query,
            normalized_artist.as_deref(),
            provider_mask,
        );
        let fingerprint = search_fingerprint(
            &normalized_query,
            normalized_artist.as_deref(),
            provider_mask,
        );
        let flight_key = format!("{key}\u{1f}{}\u{1f}{limit}", cursor.unwrap_or_default());
        self.search_inflight
            .run(&flight_key, DISCOVERY_SEARCH_INFLIGHT_TIMEOUT, || {
                self.execute_search_page(
                    &query,
                    artist_filter.as_deref(),
                    &normalized_query,
                    normalized_artist.as_deref(),
                    provider_mask,
                    &key,
                    &fingerprint,
                    token.as_ref(),
                    limit,
                )
            })
    }

    fn merged_qualities(
        &self,
        merged: &MergedResult,
    ) -> (Option<QualityInfo>, Vec<Option<QualityInfo>>) {
        let mut source_qualities = Vec::with_capacity(merged.sources.len());
        for source in &merged.sources {
            let resolved = self.quality_lookup_positive(&source.provider, &source.source_id);
            let quality = best_quality(source.quality.clone().into_iter().chain(resolved));
            source_qualities.push(quality);
        }
        let primary_resolved = self.quality_lookup_positive(&merged.provider, &merged.source_id);
        let overall = best_quality(
            merged
                .quality
                .clone()
                .into_iter()
                .chain(source_qualities.iter().flatten().cloned())
                .chain(primary_resolved),
        );
        (overall, source_qualities)
    }

    fn merged_result_to_dto(&self, merged: &MergedResult) -> MusicSearchItemDto {
        let (overall_quality, source_qualities) = self.merged_qualities(merged);
        let sources = merged
            .sources
            .iter()
            .zip(source_qualities)
            .map(|(source, quality)| MusicSearchSourceDto {
                provider: source.provider.clone(),
                source_id: source.source_id.clone(),
                cached: source.cached,
                origin: source.origin.clone(),
                quality: quality.map(QualityInfoDto::from),
            })
            .collect();
        MusicSearchItemDto {
            provider: merged.provider.clone(),
            source_id: merged.source_id.clone(),
            title: merged.title.clone(),
            artist: sanitize_artist_metadata(merged.artist.clone()),
            duration_secs: merged.duration_secs,
            thumbnail_url: merged.thumbnail_url.clone(),
            cached: merged.cached,
            origin: merged.origin.clone(),
            local: merged.local,
            album: sanitize_discovery_text(merged.album.as_deref(), 250),
            album_artist: sanitize_discovery_text(merged.album_artist.as_deref(), 250),
            track_number: merged.track_number,
            year: merged.year,
            merge_key: merged.merge_key.clone(),
            sources,
            quality: overall_quality.map(QualityInfoDto::from),
        }
    }

    fn search_page_dto(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
        artist: Option<&str>,
    ) -> Result<MusicSearchPageDto, DiscoveryError> {
        let page = self.search_merged_page(query, cursor, limit, artist)?;
        Ok(MusicSearchPageDto {
            results: page
                .results
                .iter()
                .map(|merged| self.merged_result_to_dto(merged))
                .collect(),
            next_cursor: page.next_cursor,
            artist_filter: page.artist_filter,
            duration_filter: self.duration_filter_opt(),
        })
    }

    fn suggestion_cache_key(prefix: &str) -> String {
        format!("s:v1:{prefix}")
    }

    fn prefix_matches_artist(prefix: &str, display: &str) -> bool {
        if prefix.is_empty() {
            return false;
        }
        let key = normalize_artist_key(display);
        if key.is_empty() {
            return false;
        }
        key == prefix
            || key.starts_with(prefix)
            || key.split_whitespace().any(|word| word.starts_with(prefix))
    }

    fn normalize_suggestion_provider(provider: Option<&str>) -> Option<String> {
        provider
            .map(str::trim)
            .filter(|provider| !provider.is_empty())
            .map(str::to_ascii_lowercase)
    }

    fn build_suggestions(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<(Vec<MusicSuggestionDto>, bool), DiscoveryError> {
        let prefix = normalize_words(query);
        let prefix_key = if prefix.is_empty() {
            query.trim().to_ascii_lowercase()
        } else {
            prefix.clone()
        };
        let max_items = limit.min(DISCOVERY_MAX_SUGGESTIONS);

        struct ArtistCandidate {
            key: String,
            display: String,
            provider: Option<String>,
            cached: bool,
            local: bool,
        }

        let mut suggestions: Vec<MusicSuggestionDto> = Vec::new();
        let mut artist_index: HashMap<String, usize> = HashMap::new();
        let mut seen_queries: HashSet<String> = HashSet::new();

        let push_artist = |suggestions: &mut Vec<MusicSuggestionDto>,
                           artist_index: &mut HashMap<String, usize>,
                           display: &str,
                           provider: Option<&str>,
                           cached: bool,
                           local: bool,
                           icon_url: Option<&str>| {
            let Some(display) = sanitize_artist_metadata(Some(display.to_owned())) else {
                return;
            };
            if !Self::prefix_matches_artist(&prefix_key, &display) {
                return;
            }
            let key = normalize_artist_key(&display);
            if key.is_empty() {
                return;
            }
            let provider = Self::normalize_suggestion_provider(provider);
            let icon_url = icon_url
                .map(str::trim)
                .filter(|icon_url| !icon_url.is_empty())
                .map(str::to_owned);
            if let Some(&index) = artist_index.get(&key) {
                let existing = &mut suggestions[index];
                if existing.provider.is_none() {
                    existing.provider = provider.clone();
                }
                if let Some(primary) = existing.provider.clone()
                    && !existing.providers.contains(&primary)
                {
                    existing.providers.push(primary);
                }
                if let Some(provider) = provider
                    && !existing.providers.contains(&provider)
                {
                    existing.providers.push(provider);
                }
                existing.cached |= cached;
                existing.local |= local;
                if existing.icon_url.is_none() && icon_url.is_some() {
                    existing.icon_url = icon_url;
                }
                return;
            }
            if suggestions.len() >= max_items {
                return;
            }
            let providers = provider.iter().cloned().collect::<Vec<_>>();
            let index = suggestions.len();
            suggestions.push(MusicSuggestionDto {
                kind: "artist".to_owned(),
                text: display.clone(),
                artist: Some(display),
                provider,
                providers,
                icon_url,
                cached,
                local,
            });
            artist_index.insert(key, index);
        };

        let collect_candidate = |candidates: &mut Vec<ArtistCandidate>,
                                 candidate_index: &mut HashMap<(String, Option<String>), usize>,
                                 display: &str,
                                 provider: Option<&str>,
                                 cached: bool,
                                 local: bool| {
            let Some(display) = sanitize_artist_metadata(Some(display.to_owned())) else {
                return;
            };
            if !Self::prefix_matches_artist(&prefix_key, &display) {
                return;
            }
            let key = normalize_artist_key(&display);
            if key.is_empty() {
                return;
            }
            let provider = Self::normalize_suggestion_provider(provider);
            let dedupe_key = (key.clone(), provider.clone());
            if let Some(&index) = candidate_index.get(&dedupe_key) {
                candidates[index].cached |= cached;
                candidates[index].local |= local;
                return;
            }
            let index = candidates.len();
            candidate_index.insert(dedupe_key, index);
            candidates.push(ArtistCandidate {
                key,
                display,
                provider,
                cached,
                local,
            });
        };

        let mut candidates: Vec<ArtistCandidate> = Vec::new();
        let mut candidate_index: HashMap<(String, Option<String>), usize> = HashMap::new();

        let collection_snapshot = self.collection.snapshot();
        for track in &collection_snapshot.tracks {
            if track.provider != "local" {
                continue;
            }
            if let Some(artist) = track.artist.as_deref() {
                collect_candidate(
                    &mut candidates,
                    &mut candidate_index,
                    artist,
                    Some("local"),
                    false,
                    true,
                );
            }
        }

        if let Ok(history) = self.history.lock() {
            for entry in history.iter() {
                if let Some(artist) = entry.artist.as_deref() {
                    collect_candidate(
                        &mut candidates,
                        &mut candidate_index,
                        artist,
                        Some(entry.provider.as_str()),
                        entry.cached,
                        entry.provider == "local",
                    );
                }
            }
        }

        for author in lock_unpoison(&self.recent_authors).values() {
            collect_candidate(
                &mut candidates,
                &mut candidate_index,
                &author.display_name,
                Some(author.provider.as_str()),
                author.cached,
                author.local,
            );
        }

        // Limit the initial local/history/recent-author fill so provider-backed suggestions
        // always get a chance to appear and merge before remaining local candidates fill the list.
        let initial_artist_cap = max_items.min(3);
        let mut processed = 0;
        while processed < candidates.len() && suggestions.len() < initial_artist_cap {
            let candidate = &candidates[processed];
            push_artist(
                &mut suggestions,
                &mut artist_index,
                &candidate.display,
                candidate.provider.as_deref(),
                candidate.cached,
                candidate.local,
                None,
            );
            processed += 1;
        }

        let mut had_provider_error = false;
        if self.provider_is_available("youtube") {
            match self.backend("youtube").and_then(|backend| {
                backend
                    .suggestions(query)
                    .map_err(|_| DiscoveryError::provider_failed())
            }) {
                Ok(items) => {
                    let mut youtube_items: Vec<(String, bool)> = Vec::new();
                    for item in items {
                        if let Some(text) = sanitize_artist_metadata(Some(item.text)) {
                            youtube_items.push((text, item.is_artist));
                        }
                    }
                    for (text, is_artist) in &youtube_items {
                        if *is_artist {
                            push_artist(
                                &mut suggestions,
                                &mut artist_index,
                                text,
                                Some("youtube"),
                                false,
                                false,
                                None,
                            );
                        }
                    }
                    for (text, is_artist) in &youtube_items {
                        if *is_artist {
                            continue;
                        }
                        let text_key = normalize_artist_key(text);
                        let existing_index = artist_index.get(&text_key).copied().or_else(|| {
                            suggestions.iter().position(|suggestion| {
                                suggestion.kind == "artist"
                                    && (suggestion.text.eq_ignore_ascii_case(text)
                                        || suggestion.artist.as_deref().is_some_and(|artist| {
                                            artist.eq_ignore_ascii_case(text)
                                        }))
                            })
                        });
                        if let Some(index) = existing_index {
                            let display = suggestions[index]
                                .artist
                                .clone()
                                .unwrap_or_else(|| suggestions[index].text.clone());
                            push_artist(
                                &mut suggestions,
                                &mut artist_index,
                                &display,
                                Some("youtube"),
                                false,
                                false,
                                None,
                            );
                            continue;
                        }
                        if !text_key.is_empty()
                            && let Some(candidate) = candidates[processed..]
                                .iter()
                                .find(|candidate| candidate.key == text_key)
                        {
                            let candidate_display = candidate.display.clone();
                            let candidate_provider = candidate.provider.clone();
                            let candidate_cached = candidate.cached;
                            let candidate_local = candidate.local;
                            push_artist(
                                &mut suggestions,
                                &mut artist_index,
                                &candidate_display,
                                candidate_provider.as_deref(),
                                candidate_cached,
                                candidate_local,
                                None,
                            );
                            if artist_index.contains_key(&text_key) {
                                push_artist(
                                    &mut suggestions,
                                    &mut artist_index,
                                    &candidate_display,
                                    Some("youtube"),
                                    false,
                                    false,
                                    None,
                                );
                            }
                            continue;
                        }
                        if !seen_queries.insert(text.to_lowercase()) {
                            continue;
                        }
                        if suggestions.len() >= max_items {
                            continue;
                        }
                        suggestions.push(MusicSuggestionDto {
                            kind: "query".to_owned(),
                            text: text.clone(),
                            artist: None,
                            provider: Some("youtube".to_owned()),
                            providers: vec!["youtube".to_owned()],
                            icon_url: None,
                            cached: false,
                            local: false,
                        });
                    }
                }
                Err(_) => {
                    had_provider_error = true;
                }
            }
        }

        for candidate in &candidates[processed..] {
            if suggestions.len() >= max_items && !artist_index.contains_key(&candidate.key) {
                continue;
            }
            push_artist(
                &mut suggestions,
                &mut artist_index,
                &candidate.display,
                candidate.provider.as_deref(),
                candidate.cached,
                candidate.local,
                None,
            );
        }

        suggestions.truncate(max_items);
        Ok((suggestions, had_provider_error))
    }

    fn suggestions_structured(
        &self,
        raw_query: &str,
        limit: usize,
    ) -> Result<Vec<MusicSuggestionDto>, DiscoveryError> {
        let query = raw_query.trim();
        if query.is_empty()
            || query.chars().any(char::is_control)
            || query.chars().count() > MAX_QUERY_CHARS
        {
            return Err(DiscoveryError::suggestion_invalid());
        }
        if limit == 0 {
            return Ok(Vec::new());
        }
        let prefix = normalize_words(query);
        let prefix_key = if prefix.is_empty() {
            query.to_ascii_lowercase()
        } else {
            prefix
        };
        let cache_key = Self::suggestion_cache_key(&format!("{prefix_key}\u{1f}"));
        let now = self.now();
        if let Some(cached) = lock_unpoison(&self.suggestion_cache).get(&cache_key, now) {
            return Ok(cached);
        }
        let flight_key = format!("{prefix_key}\u{1f}");
        let suggestions = self.suggestion_inflight.run(
            &flight_key,
            DISCOVERY_SUGGESTION_INFLIGHT_TIMEOUT,
            || {
                let now = self.now();
                if let Some(cached) = lock_unpoison(&self.suggestion_cache).get(&cache_key, now) {
                    return Ok(cached);
                }
                let (suggestions, had_provider_error) = self.build_suggestions(query, limit)?;
                if had_provider_error && suggestions.is_empty() {
                    return Err(DiscoveryError::provider_failed());
                }
                for suggestion in &suggestions {
                    if suggestion.kind == "artist" {
                        let display = suggestion
                            .artist
                            .as_deref()
                            .unwrap_or(suggestion.text.as_str());
                        self.observe_artist(
                            display,
                            suggestion.provider.as_deref(),
                            suggestion.cached,
                            suggestion.local,
                        );
                        for provider in &suggestion.providers {
                            if suggestion.provider.as_deref() == Some(provider.as_str()) {
                                continue;
                            }
                            self.observe_artist(
                                display,
                                Some(provider.as_str()),
                                suggestion.cached,
                                suggestion.local,
                            );
                        }
                    }
                }
                if !had_provider_error {
                    lock_unpoison(&self.suggestion_cache).insert(
                        cache_key.clone(),
                        suggestions.clone(),
                        now,
                    );
                }
                Ok(suggestions)
            },
        )?;
        if !suggestions.is_empty() {
            self.flush_artist_cache();
        }
        Ok(suggestions)
    }

    #[allow(dead_code)]
    fn resolve_artist_metadata(
        &self,
        raw_artist: &str,
    ) -> Result<ArtistMetadataRecord, DiscoveryError> {
        let artist = validate_discovery_artist(raw_artist)?;
        let key = normalize_artist_key(&artist);
        if key.is_empty() {
            return Err(DiscoveryError::invalid_artist());
        }
        let flight_key = format!("artist:{key}");
        let now = self.now();
        let path = self.artist_cache_path();
        let record =
            self.artist_inflight
                .run(&flight_key, DISCOVERY_ARTIST_INFLIGHT_TIMEOUT, || {
                    {
                        let mut cache = lock_unpoison(&self.artist_cache);
                        cache.ensure_loaded(path.as_deref());
                        if let Some(entry) = cache.lookup(&key, now) {
                            return Ok(entry);
                        }
                    }
                    let mut providers = Vec::new();
                    let mut aliases = Vec::new();
                    let mut matched = false;
                    if let Ok(history) = self.history.lock() {
                        for entry in history.iter() {
                            if let Some(entry_artist) = entry.artist.as_deref()
                                && artist_matches(&artist, entry_artist)
                            {
                                matched = true;
                                if !providers.contains(&entry.provider) {
                                    providers.push(entry.provider.clone());
                                }
                                if !aliases
                                    .iter()
                                    .any(|alias: &String| alias.eq_ignore_ascii_case(entry_artist))
                                {
                                    aliases.push(entry_artist.to_owned());
                                }
                            }
                        }
                    }
                    for track in self.collection.snapshot().tracks {
                        if let Some(track_artist) = track.artist.as_deref()
                            && artist_matches(&artist, track_artist)
                        {
                            matched = true;
                            if track.provider == "local" && !providers.contains(&"local".to_owned())
                            {
                                providers.push("local".to_owned());
                            }
                            if !aliases
                                .iter()
                                .any(|alias: &String| alias.eq_ignore_ascii_case(track_artist))
                            {
                                aliases.push(track_artist.to_owned());
                            }
                        }
                    }
                    for author in lock_unpoison(&self.recent_authors).values() {
                        if artist_matches(&artist, &author.display_name) {
                            matched = true;
                            if !providers.contains(&author.provider) {
                                providers.push(author.provider.clone());
                            }
                        }
                    }
                    let record = ArtistMetadataRecord {
                        key: key.clone(),
                        display_name: artist.clone(),
                        providers,
                        aliases,
                        avatar_ref: None,
                        fetched_at_secs: now,
                        negative: !matched,
                        last_access: 0,
                    };
                    let mut cache = lock_unpoison(&self.artist_cache);
                    cache.ensure_loaded(path.as_deref());
                    cache.upsert(record.clone(), now);
                    Ok(record)
                })?;
        self.flush_artist_cache();
        Ok(record)
    }

    fn resolve_local_quality(&self, source_id: &str) -> QualityOutcome {
        let snapshot = self.collection.snapshot();
        let Some(track) = snapshot.tracks.iter().find(|track| {
            track.provider == "local" && track.source_id == source_id && track.cached
        }) else {
            return QualityOutcome::Unavailable;
        };
        match self.local_track_quality(track) {
            Some(quality) => QualityOutcome::Resolved(quality),
            None => QualityOutcome::Unsupported,
        }
    }

    fn resolve_quality_key_leader(
        &self,
        provider: &str,
        source_id: &str,
    ) -> Result<QualityOutcome, DiscoveryError> {
        let now = self.now();
        let path = self.quality_cache_path();
        {
            let mut cache = lock_unpoison(&self.quality_cache);
            cache.ensure_loaded(path.as_deref());
            if let Some(entry) = cache.lookup(provider, source_id, now) {
                if entry.negative {
                    return Ok(QualityOutcome::Unavailable);
                }
                if let Some(quality) = entry.quality {
                    return Ok(QualityOutcome::Resolved(quality));
                }
            }
        }
        let outcome = if provider == "local" {
            self.resolve_local_quality(source_id)
        } else {
            let cached_path = cached_audio_path_in(
                &self.audio_cache_path(),
                &self.collection,
                provider,
                source_id,
            );
            let immediate = cached_path
                .as_deref()
                .and_then(|path| path.extension().and_then(|ext| ext.to_str()))
                .and_then(|ext| quality_from_extension(ext, None));
            if let Some(quality) = immediate {
                QualityOutcome::Resolved(quality)
            } else if !self.provider_is_available(provider) {
                QualityOutcome::Unavailable
            } else {
                match self.backend(provider) {
                    Ok(backend) => {
                        let _permit = self.provider_gate.acquire(provider);
                        match backend.quality_summary(source_id) {
                            Ok(quality) => QualityOutcome::Resolved(quality),
                            Err(_) => QualityOutcome::Unavailable,
                        }
                    }
                    Err(_) => QualityOutcome::Unavailable,
                }
            }
        };
        {
            let mut cache = lock_unpoison(&self.quality_cache);
            cache.ensure_loaded(path.as_deref());
            cache.insert(provider, source_id, &outcome, now);
        }
        Ok(outcome)
    }

    fn resolve_quality_key(
        &self,
        provider: &str,
        source_id: &str,
    ) -> Result<QualityOutcome, DiscoveryError> {
        let key = quality_cache_key(provider, source_id);
        self.quality_inflight
            .run(&key, DISCOVERY_QUALITY_INFLIGHT_TIMEOUT, || {
                self.resolve_quality_key_leader(provider, source_id)
            })
    }

    fn resolve_quality_batch_checked(
        &self,
        items: &[QualityRequestItemDto],
    ) -> Result<QualityResolutionDto, DiscoveryError> {
        if items.len() > DISCOVERY_QUALITY_BATCH_MAX {
            return Err(DiscoveryError::invalid_quality_batch(format!(
                "quality batch must contain at most {DISCOVERY_QUALITY_BATCH_MAX} items"
            )));
        }
        let mut validated = Vec::with_capacity(items.len());
        for item in items {
            validated.push(validate_quality_item(item)?);
        }
        if validated.is_empty() {
            return Ok(QualityResolutionDto {
                results: Vec::new(),
            });
        }
        let mut unique: Vec<(String, String)> = Vec::new();
        let mut seen = HashSet::new();
        for (provider, source_id) in &validated {
            let key = quality_cache_key(provider, source_id);
            if seen.insert(key) {
                unique.push((provider.clone(), source_id.clone()));
            }
        }
        let now = self.now();
        let path = self.quality_cache_path();
        let mut outcomes: HashMap<String, QualityOutcome> = HashMap::new();
        let mut pending: Vec<(String, String)> = Vec::new();
        {
            let mut cache = lock_unpoison(&self.quality_cache);
            cache.ensure_loaded(path.as_deref());
            for (provider, source_id) in &unique {
                let key = quality_cache_key(provider, source_id);
                match cache.lookup(provider, source_id, now) {
                    Some(entry) if entry.negative => {
                        outcomes.insert(key, QualityOutcome::Unavailable);
                    }
                    Some(entry) => {
                        if let Some(quality) = entry.quality {
                            outcomes.insert(key, QualityOutcome::Resolved(quality));
                        } else {
                            pending.push((provider.clone(), source_id.clone()));
                        }
                    }
                    None => pending.push((provider.clone(), source_id.clone())),
                }
            }
        }
        if !pending.is_empty() {
            let resolved: Vec<(String, QualityOutcome)> = std::thread::scope(|scope| {
                let handles: Vec<_> = pending
                    .iter()
                    .map(|(provider, source_id)| {
                        let provider = provider.clone();
                        let source_id = source_id.clone();
                        scope.spawn(move || {
                            let key = quality_cache_key(&provider, &source_id);
                            let outcome = self
                                .resolve_quality_key(&provider, &source_id)
                                .unwrap_or(QualityOutcome::Unavailable);
                            (key, outcome)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|handle| {
                        handle
                            .join()
                            .unwrap_or_else(|_| (String::new(), QualityOutcome::Unavailable))
                    })
                    .filter(|(key, _)| !key.is_empty())
                    .collect()
            });
            for (key, outcome) in resolved {
                outcomes.insert(key, outcome);
            }
            self.flush_quality_cache();
        }
        let results = validated
            .into_iter()
            .map(|(provider, source_id)| {
                let key = quality_cache_key(&provider, &source_id);
                let outcome = outcomes
                    .get(&key)
                    .cloned()
                    .unwrap_or(QualityOutcome::Unavailable);
                QualityResolutionItemDto {
                    provider,
                    source_id,
                    status: outcome.status(),
                    quality: outcome.quality(),
                }
            })
            .collect();
        Ok(QualityResolutionDto { results })
    }

    #[cfg(test)]
    fn clear_search_cache_for_tests(&self) {
        let mut cache = lock_unpoison(&self.search_cache);
        let keys: Vec<String> = cache.states.keys().cloned().collect();
        for key in keys {
            cache.remove_key(&key);
        }
    }
}

fn guest_error_string(error: DiscoveryError) -> String {
    let code = error.code;
    let message = error.message;
    format!("{code}: {message}")
}

fn guest_quality_info(quality: &QualityInfoDto) -> GuestQualityInfo {
    GuestQualityInfo {
        tier: GuestQualityTier::from_wire(&quality.tier),
        codec: quality.codec.clone(),
        container: quality.container.clone(),
        bitrate_kbps: quality.bitrate_kbps,
        sample_rate_hz: quality.sample_rate_hz,
        bit_depth: quality.bit_depth,
        channels: quality.channels,
        protocol: quality.protocol.clone(),
    }
}

fn guest_search_item_from_dto(dto: MusicSearchItemDto) -> GuestSearchItem {
    let quality = dto.quality.as_ref().map(guest_quality_info);
    let sources = dto
        .sources
        .into_iter()
        .map(|source| GuestSearchSource {
            provider: source.provider,
            source_id: source.source_id,
            cached: source.cached,
            origin: source.origin,
            quality: source.quality.as_ref().map(guest_quality_info),
        })
        .collect();
    GuestSearchItem {
        provider: dto.provider,
        source_id: dto.source_id,
        title: dto.title,
        artist: dto.artist,
        duration_secs: dto.duration_secs,
        thumbnail_url: dto.thumbnail_url,
        cached: dto.cached,
        origin: dto.origin,
        local: dto.local,
        album: dto.album,
        album_artist: dto.album_artist,
        track_number: dto.track_number,
        year: dto.year,
        merge_key: dto.merge_key,
        sources,
        quality,
    }
}

fn guest_suggestion_from_dto(dto: MusicSuggestionDto) -> GuestSuggestion {
    GuestSuggestion {
        kind: dto.kind,
        text: dto.text,
        artist: dto.artist,
        provider: dto.provider,
        icon_url: dto.icon_url,
        cached: dto.cached,
        local: dto.local,
    }
}

impl GuestSearchProvider for DiscoveryService {
    fn duration_filter(&self) -> Option<GuestSearchDurationFilter> {
        self.duration_filter_opt()
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        self.search_page_with_artist(query, None, None, limit)
            .map(|page| page.results)
    }

    fn search_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GuestSearchPage, String> {
        self.search_page_with_artist(query, None, cursor, limit)
    }

    fn search_page_with_artist(
        &self,
        query: &str,
        artist: Option<&str>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GuestSearchPage, String> {
        let page = self
            .search_merged_page(query, cursor, limit, artist)
            .map_err(guest_error_string)?;
        Ok(GuestSearchPage {
            results: page
                .results
                .iter()
                .map(|merged| guest_search_item_from_dto(self.merged_result_to_dto(merged)))
                .collect(),
            next_cursor: page.next_cursor,
        })
    }

    fn suggestions(&self, query: &str, limit: usize) -> Result<Vec<String>, String> {
        let suggestions = self
            .suggestions_structured(query, limit)
            .map_err(guest_error_string)?;
        Ok(suggestions.into_iter().map(|item| item.text).collect())
    }

    fn suggest_structured(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<GuestSuggestion>, String> {
        let suggestions = self
            .suggestions_structured(query, limit)
            .map_err(guest_error_string)?;
        Ok(suggestions
            .into_iter()
            .map(guest_suggestion_from_dto)
            .collect())
    }

    fn quality_batch(&self, items: &[GuestQualityItem]) -> Result<Vec<GuestQualityResult>, String> {
        let request: Vec<QualityRequestItemDto> = items
            .iter()
            .map(|item| QualityRequestItemDto {
                provider: item.provider.clone(),
                source_id: item.source_id.clone(),
            })
            .collect();
        let resolution = self
            .resolve_quality_batch_checked(&request)
            .map_err(guest_error_string)?;
        Ok(resolution
            .results
            .into_iter()
            .map(|result| GuestQualityResult {
                provider: result.provider,
                source_id: result.source_id,
                status: match result.status {
                    QualityResolutionStatus::Resolved => "resolved".to_owned(),
                    QualityResolutionStatus::Unavailable => "unavailable".to_owned(),
                    QualityResolutionStatus::Unsupported => "unsupported".to_owned(),
                },
                quality: result.quality.as_ref().map(guest_quality_info),
            })
            .collect())
    }

    fn resolve_url(&self, url: &str) -> Result<Option<GuestSearchItem>, String> {
        let dto = resolve_music_url_inner(&self.innertube, &self.soundcloud, url)
            .map_err(|error| format!("{}: {}", error.code, error.error))?;
        Ok(Some(guest_search_item_from_dto(dto)))
    }

    fn track_badges(&self, provider: &str, source_id: &str) -> Option<GuestTrackBadges> {
        let provider = provider.trim().to_ascii_lowercase();
        let source_id = source_id.trim();
        if source_id.is_empty() {
            return None;
        }
        if provider == "local" {
            let info = self.collection.track_info(source_id)?;
            return info.available.then(|| GuestTrackBadges {
                cached: false,
                origin: Some("folder".to_owned()),
            });
        }
        if matches!(provider.as_str(), "youtube" | "soundcloud")
            && cached_audio_path_in(
                &self.audio_cache_path(),
                &self.collection,
                &provider,
                source_id,
            )
            .is_some()
        {
            return Some(GuestTrackBadges {
                cached: true,
                origin: Some("cache".to_owned()),
            });
        }
        None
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

const PARTY_SESSION_META_KEY: &str = "party_session_v1";
const MAX_PARTY_SESSION_BYTES: usize = 4 * 1024 * 1024;

/// Restores the persisted room/queue into the shared party service from SQLite.
///
/// Invalid, unknown-version or oversized payloads are logged and ignored so the app still
/// starts in a clean default host room.
fn restore_party_session(state: &AppState) {
    let Some(db) = state.db.get() else {
        return;
    };
    let raw = match db.get_meta(PARTY_SESSION_META_KEY) {
        Ok(Some(raw)) => raw,
        Ok(None) => return,
        Err(error) => {
            eprintln!(
                "party session read failed: {}",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
            );
            return;
        }
    };
    if raw.len() > MAX_PARTY_SESSION_BYTES {
        eprintln!("party session ignored: persisted payload exceeds size limit");
        return;
    }
    let session: party_node::PersistedPartySession = match serde_json::from_str(&raw) {
        Ok(session) => session,
        Err(error) => {
            eprintln!(
                "party session parse failed: {}",
                truncate_error_detail(&error.to_string(), ERROR_DETAIL_MAX_CHARS)
            );
            return;
        }
    };
    let mut party = match state.party.lock() {
        Ok(party) => party,
        Err(_) => {
            eprintln!("party session restore failed: party state lock is poisoned");
            return;
        }
    };
    if let Err(error) = party.restore_persisted_session(session) {
        eprintln!(
            "party session restore failed: {}",
            truncate_error_detail(&error.to_string(), ERROR_DETAIL_MAX_CHARS)
        );
    }
}

/// Persists the durable room/queue state to the canonical SQLite store.
///
/// Failures are logged and never interrupt playback or guest commands.
fn persist_party_session(state: &AppState) {
    let Some(db) = state.db.get() else {
        return;
    };
    let session = match state.party.lock() {
        Ok(party) => party.persisted_session(),
        Err(_) => {
            eprintln!("party session persist failed: party state lock is poisoned");
            return;
        }
    };
    let json = match serde_json::to_string(&session) {
        Ok(json) => json,
        Err(error) => {
            eprintln!(
                "party session serialize failed: {}",
                truncate_error_detail(&error.to_string(), ERROR_DETAIL_MAX_CHARS)
            );
            return;
        }
    };
    if json.len() > MAX_PARTY_SESSION_BYTES {
        eprintln!("party session persist skipped: payload exceeds size limit");
        return;
    }
    if let Err(error) = db.set_meta(PARTY_SESSION_META_KEY, &json) {
        eprintln!(
            "party session persist failed: {}",
            truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
        );
    }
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
            let local_available =
                provider == "local" && state.collection.local_source_for(&source_id).is_some();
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
            let cache_state = if cached.is_some() || local_available {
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

const DEFAULT_GUEST_SERVER_PORT: u16 = 43123;

fn guest_server_config(state: &AppState) -> GuestServerConfig {
    GuestServerConfig {
        preferred_port: Some(DEFAULT_GUEST_SERVER_PORT),
        state_path: state.guest_state_path.get().cloned(),
        ..GuestServerConfig::default()
    }
}

fn ensure_guest_server(state: &AppState) -> Result<u16, String> {
    let mut guard = state
        .guest_server
        .lock()
        .map_err(|_| "guest server lock is poisoned".to_owned())?;
    if let Some(handle) = guard.as_ref() {
        return Ok(handle.info().port);
    }
    let search: Arc<dyn GuestSearchProvider> = state.discovery.clone();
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
    let relay_enabled = state
        .settings
        .lock()
        .map(|settings| settings.relay_enabled)
        .unwrap_or(false);
    state.relay.set_enabled(relay_enabled);
    let relay_provider: Arc<dyn GuestRelayProvider> = Arc::new(HostRelay {
        state: state.clone(),
    });
    let handle = GuestServer::start_with_services_and_timings_and_relay(
        Arc::clone(&state.party),
        guest_server_config(state),
        Some(search),
        Some(thumbnails),
        Some(lyrics),
        Some(relay_provider),
        GuestServerTimings::default(),
    )
    .map_err(|error| format!("failed to start guest server: {error}"))?;
    handle.set_relay_config(state.relay.guest_config());
    if relay_enabled {
        state.relay.refresh_master_egress();
    }
    let info = handle.info();
    let port = info.port;
    let preferred_port_fallback = info.preferred_port_fallback;
    let preferred_port = info.preferred_port;
    *guard = Some(handle);
    drop(guard);
    if preferred_port_fallback {
        let message = match preferred_port {
            Some(preferred) => format!(
                "Port {preferred} is unavailable — guests must rescan the new QR code or open the new invite link on port {port}."
            ),
            None => format!(
                "The preferred guest port is unavailable — guests must rescan the new QR code or open the new invite link on port {port}."
            ),
        };
        state.emit_notice("warning", message);
    }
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
    restore_audio_focus_duck(state);
    state.audio.stop_with_fade(0.5);
    {
        let mut controller = state.controller.lock().await;
        controller.active_playback_id = None;
        controller.handled_playback_id = None;
    }
    wake_analysis_after_playback_change(state);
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
        handle.stop_party();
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
    let playback_id = current.map(|playback| playback.playback_id.to_string());
    let skip = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.skip.as_ref())
        .filter(|skip| playback_id.as_deref() == Some(skip.playback_id.as_str()));
    let skip_vote_open = skip.is_some_and(|skip| skip.open);
    let host_voted = skip.is_some_and(|skip| skip.host_vote.is_some());
    let vote_closed = skip.is_some_and(|skip| !skip.open);
    let can_next = current.is_some() && !host_voted && !vote_closed;
    let position_ms = playback
        .position_secs
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .map(|seconds| (seconds * 1000.0).round() as u64)
        .unwrap_or(0);
    let duration_ms = playback
        .duration_secs
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(|seconds| (seconds * 1000.0).round() as u64);
    let active = (playback.playing && !playback.paused) || playback.preparing;
    let base = if active {
        android_media::AndroidMediaState::playing(title, artist, can_next)
    } else if current.is_some() && (playback.playing || playback.paused) {
        android_media::AndroidMediaState::paused(title, artist, can_next)
    } else {
        return android_media::AndroidMediaState::stopped();
    };
    base.with_artwork(artwork_path.as_deref())
        .with_progress(position_ms, duration_ms)
        .with_skip_vote(can_next, skip_vote_open, host_voted)
}

#[cfg(target_os = "android")]
async fn reconcile_android_network(
    state: &AppState,
    network: android_network::AndroidNetworkState,
) {
    if !network.available {
        let tunnel = Arc::clone(&state.tunnel);
        let _ = tauri::async_runtime::spawn_blocking(move || tunnel.stop()).await;
        state.publish_runtime();
        return;
    }
    let active = state
        .runtime
        .lock()
        .map(|runtime| runtime.active)
        .unwrap_or(false);
    if active {
        let port = state
            .guest_server
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|handle| handle.info().port));
        let generation = state
            .runtime
            .lock()
            .map(|runtime| runtime.generation)
            .unwrap_or(0);
        if let Some(port) = port {
            // Restarts the tunnel lease for the same runtime generation; the guest server,
            // active playback and guest sessions stay untouched.
            spawn_tunnel_start(state.clone(), port, generation);
        }
    }
    state.publish_runtime();
    let invite = state
        .guest_server
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|handle| handle.invite()));
    if let Some(invite) = invite {
        state.emit_event("party://invite", &invite);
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
    restore_audio_focus_duck(state);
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
    persist_party_session(state);
    if let Some(db) = state.db.get()
        && let Err(error) = db.flush_and_checkpoint()
    {
        eprintln!(
            "database shutdown checkpoint failed: {}",
            truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
        );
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

fn persist_likes_for_state(state: &AppState, likes: &BTreeMap<String, Vec<String>>) {
    if let Some(db) = state.db.get() {
        if let Err(error) = db.queue_likes(likes.clone()) {
            eprintln!(
                "likes queue failed: {}",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
            );
        }
        // Like toggles are explicit user actions reflected immediately in collection queries;
        // history/notification rows keep their own coalesced batched writer path.
        if let Err(error) = db.flush_pending() {
            eprintln!(
                "likes flush failed: {}",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
            );
        }
        return;
    }
    persist_likes(state, likes);
}

fn persist_history_for_state(state: &AppState, records: &[TrackHistoryEntryDto]) {
    if let Some(db) = state.db.get() {
        if let Err(error) = db.queue_history(records.to_vec()) {
            eprintln!(
                "history queue failed: {}",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
            );
        }
        return;
    }
    persist_history(state, records);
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
    persist_likes_for_state(state, &party_likes);
    let changed_records = {
        let Ok(mut history) = state.history.lock() else {
            return true;
        };
        let history_changed = update_history_likes(&mut history, &party_likes);
        if history_changed {
            persist_history_for_state(state, &history);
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
            dto.origin = if entry.provider.eq_ignore_ascii_case("local") {
                Some("folder".to_owned())
            } else if dto.cached {
                Some("cache".to_owned())
            } else {
                None
            };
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
            let origin = if entry.provider.eq_ignore_ascii_case("local") {
                Some("folder".to_owned())
            } else if cached {
                Some("cache".to_owned())
            } else {
                None
            };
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
                origin,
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
        persist_history_for_state(state, &records);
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
    } else if provider_key == "local" {
        format!(
            "Couldn't play \"{title}\" — this local file is no longer available. Skipped to the next track."
        )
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

/// Returns a measured duration from a validated analysis or waveform sidecar next to `audio_path`.
///
/// Sidecars only count when their recorded `file_size` matches the current file so stale data
/// from a previous cached download is never applied.
fn cached_sidecar_duration(audio_path: &std::path::Path) -> Option<f64> {
    let file_size = fs::metadata(audio_path).ok()?.len();
    if let Some(data) = AnalysisEngine::read_valid_sidecar_file(
        &party_analysis::sidecar_path(audio_path),
        file_size,
    ) && data.duration_secs.is_finite()
        && data.duration_secs > 0.0
    {
        return Some(data.duration_secs);
    }
    let waveform_sidecar = waveform_sidecar_path(audio_path);
    if let Ok(text) = fs::read_to_string(&waveform_sidecar)
        && let Ok(metadata) = serde_json::from_str::<WaveformSidecar>(&text)
        && metadata.version == WAVEFORM_SIDECAR_VERSION
        && metadata.file_size == file_size
        && metadata.duration_secs.is_finite()
        && metadata.duration_secs > 0.0
    {
        return Some(metadata.duration_secs);
    }
    None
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
    let duration = (analysis.duration_secs.is_finite() && analysis.duration_secs > 0.0)
        .then_some(analysis.duration_secs)
        .or_else(|| duration_hint_secs.filter(|seconds| seconds.is_finite() && *seconds > 0.0))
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
    write_sidecar: bool,
) -> Result<party_audio::WaveformAnalysis, String> {
    let sidecar = waveform_sidecar_path(audio_path);
    let file_size = fs::metadata(audio_path)
        .map_err(|error| format!("waveform metadata failed: {error}"))?
        .len();
    if write_sidecar {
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
    if write_sidecar
        && analysis.duration_secs.is_finite()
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

fn cached_track_fallback_title(provider: &str, source_id: &str) -> String {
    let short: String = source_id.chars().take(10).collect();
    match provider {
        "youtube" => format!("Cached YouTube track {short}"),
        "soundcloud" => format!("Cached SoundCloud track {short}"),
        other => format!("Cached {other} track {short}"),
    }
}

fn build_collection_snapshot(state: &AppState) -> CollectionSnapshotDto {
    let mut snapshot = state.collection.snapshot();
    snapshot.tracks.extend(cached_collection_tracks(state));
    snapshot
}

fn sync_collection_tracks_to_party(state: &AppState, tracks: &[CollectionTrackDto]) {
    let Ok(mut party) = state.party.lock() else {
        return;
    };
    for track in tracks {
        if track.provider == "local" && track.cached {
            if let Some(artist) = sanitize_artist_metadata(track.artist.clone()) {
                party.set_track_artist("local", &track.source_id, &artist);
            }
            party.set_track_availability("local", &track.source_id, false, Some("folder"));
        } else if matches!(track.provider.as_str(), "youtube" | "soundcloud")
            && track.origin == "cache"
        {
            if let Some(artist) = sanitize_artist_metadata(track.artist.clone()) {
                party.set_track_artist(&track.provider, &track.source_id, &artist);
            }
            party.set_track_availability(&track.provider, &track.source_id, true, Some("cache"));
        }
    }
}

fn sync_collection_track_metadata(state: &AppState, snapshot: &CollectionSnapshotDto) {
    sync_collection_tracks_to_party(state, &snapshot.tracks);
}

fn publish_collection_snapshot(state: &AppState) -> CollectionSnapshotDto {
    let snapshot = build_collection_snapshot(state);
    sync_collection_track_metadata(state, &snapshot);
    if let Ok(mut monitor) = state.monitor.lock() {
        monitor.last_collection_revision = Some(snapshot.revision);
        monitor.last_collection = Some(snapshot.clone());
        monitor.last_collection_scan = Some(std::time::Instant::now());
    }
    state.emit_event("party://collection", &snapshot);
    snapshot
}

fn publish_collection_summary(state: &AppState) -> CollectionSummaryDto {
    let summary = state.collection.summary();
    if let Ok(mut monitor) = state.monitor.lock() {
        monitor.last_collection_revision = Some(summary.revision);
    }
    state.emit_event("party://collection-progress", &summary);
    summary
}

fn publish_collection_metadata_delta(
    state: &AppState,
    updated_ids: &[String],
) -> CollectionMetadataDeltaDto {
    let (revision, tracks) = state.collection.track_dtos_for_ids(updated_ids);
    let delta = CollectionMetadataDeltaDto { revision, tracks };
    if !delta.tracks.is_empty() {
        sync_collection_tracks_to_party(state, &delta.tracks);
        if let Ok(mut monitor) = state.monitor.lock() {
            monitor.last_collection_revision = Some(delta.revision);
        }
        state.emit_event("party://collection-metadata", &delta);
    }
    delta
}

fn publish_cached_track_delta(state: &AppState, provider: &str, source_id: &str) {
    let mut wanted = HashSet::new();
    wanted.insert((provider.to_owned(), source_id.to_owned()));
    let tracks = cached_collection_tracks_filtered(state, Some(&wanted));
    if tracks.is_empty() {
        return;
    }
    sync_collection_tracks_to_party(state, &tracks);
    let delta = CollectionMetadataDeltaDto {
        revision: state.collection.revision(),
        tracks,
    };
    if let Ok(mut monitor) = state.monitor.lock() {
        monitor.last_collection_revision = Some(delta.revision);
    }
    state.emit_event("party://collection-metadata", &delta);
}

fn publish_collection_track_delta(state: &AppState, source_ids: &[String]) {
    let _ = publish_collection_metadata_delta(state, source_ids);
    let _ = publish_collection_summary(state);
}

fn enqueue_collection_scan(state: &AppState, request: CollectionScanRequest) -> bool {
    let key = request.folder_id().to_owned();
    let should_spawn = {
        let Ok(mut queue) = state.collection_scan_queue.state.lock() else {
            return false;
        };
        if queue.queued_keys.contains(&key)
            || queue
                .running
                .as_ref()
                .is_some_and(|(running_key, _)| running_key == &key)
        {
            return false;
        }
        queue.queued_keys.insert(key);
        queue.pending.push_back(request);
        if !queue.worker_started {
            queue.worker_started = true;
            true
        } else {
            false
        }
    };
    if state.metadata_stopped.swap(false, Ordering::SeqCst) {
        state.metadata_paused.store(false, Ordering::SeqCst);
    }
    state.metadata_notify.notify_one();
    state.collection_scan_notify.notify_one();
    if should_spawn {
        tauri::async_runtime::spawn(collection_scan_loop(state.clone()));
    }
    true
}

fn collection_scan_is_active(state: &AppState, folder_id: &str) -> bool {
    state
        .collection_scan_queue
        .state
        .lock()
        .map(|queue| {
            queue.queued_keys.contains(folder_id)
                || queue
                    .running
                    .as_ref()
                    .is_some_and(|(running_key, _)| running_key == folder_id)
        })
        .unwrap_or(false)
}

fn cancel_collection_scan(state: &AppState, folder_id: &str) {
    let Ok(mut queue) = state.collection_scan_queue.state.lock() else {
        return;
    };
    queue
        .pending
        .retain(|request| request.folder_id() != folder_id);
    queue.queued_keys.remove(folder_id);
    if let Some((running_key, cancel)) = queue.running.as_ref()
        && running_key == folder_id
    {
        cancel.store(true, Ordering::SeqCst);
    }
}

async fn collection_scan_loop(state: AppState) {
    loop {
        let next = {
            let Ok(mut queue) = state.collection_scan_queue.state.lock() else {
                eprintln!("collection scan queue lock is poisoned");
                return;
            };
            queue.pending.pop_front().map(|request| {
                let cancel = Arc::new(AtomicBool::new(false));
                queue.running = Some((request.folder_id().to_owned(), Arc::clone(&cancel)));
                (request, cancel)
            })
        };
        let Some((request, cancel)) = next else {
            let _ = tokio::time::timeout(
                Duration::from_millis(250),
                state.collection_scan_notify.notified(),
            )
            .await;
            continue;
        };
        let folder_id = request.folder_id().to_owned();
        process_collection_scan_request(&state, request, Arc::clone(&cancel)).await;
        if let Ok(mut queue) = state.collection_scan_queue.state.lock() {
            queue.running = None;
            queue.queued_keys.remove(&folder_id);
        }
        state.analysis_notify.notify_one();
    }
}

async fn process_collection_scan_request(
    state: &AppState,
    request: CollectionScanRequest,
    cancel: Arc<AtomicBool>,
) {
    match request {
        CollectionScanRequest::Path { folder_id, path } => {
            match state.collection.mark_folder_scanning(&folder_id) {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    eprintln!("collection folder scan state failed: {error}");
                }
            }
            let _ = publish_collection_summary(state);
            let manager = Arc::clone(&state.collection);
            let progress_state = state.clone();
            let progress_folder = folder_id.clone();
            let scan_cancel = Arc::clone(&cancel);
            let result = run_low_priority_task("party-collection-scan", move || {
                let mut last_publish: Option<Instant> = None;
                let mut progress = |value: Option<f32>| {
                    if progress_state
                        .collection
                        .set_scan_progress(&progress_folder, value)
                    {
                        let due = last_publish
                            .is_none_or(|at| at.elapsed() >= Duration::from_millis(1500));
                        if due {
                            last_publish = Some(Instant::now());
                            let _ = publish_collection_summary(&progress_state);
                        }
                    }
                };
                manager.scan_folder_with_progress(&path, &mut progress, Some(scan_cancel.as_ref()))
            })
            .await;
            match result {
                Ok(Ok(())) => {
                    state.collection.set_scan_progress(&folder_id, None);
                    publish_collection_snapshot(state);
                    state.metadata_notify.notify_one();
                }
                Ok(Err(error)) if error == "scan cancelled" => {
                    let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                    publish_collection_snapshot(state);
                }
                Ok(Err(error)) => {
                    eprintln!("collection folder scan failed: {error}");
                    state.emit_notice("error", format!("Couldn't scan folder: {error}"));
                    let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                    publish_collection_snapshot(state);
                }
                Err(error) => {
                    eprintln!("collection folder scan task failed: {error}");
                    state.emit_notice("error", "Couldn't scan the selected folder.");
                    let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                    publish_collection_snapshot(state);
                }
            }
        }
        CollectionScanRequest::Tree {
            folder_id,
            tree_uri,
            display_name,
        } => {
            match state.collection.mark_folder_scanning(&folder_id) {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    eprintln!("collection SAF folder scan state failed: {error}");
                }
            }
            let _ = publish_collection_summary(state);
            #[cfg(target_os = "android")]
            {
                let scan_tree = tree_uri.clone();
                let scan_cancel = Arc::clone(&cancel);
                let progress_state = state.clone();
                let progress_folder = folder_id.clone();
                let scanned = run_low_priority_task("party-collection-scan", move || {
                    let mut entries: Vec<TreeDocumentEntry> = Vec::new();
                    let mut last_publish: Option<Instant> = Some(Instant::now());
                    let total = android_saf::scan_tree_streaming(
                        &scan_tree,
                        Some(scan_cancel.as_ref()),
                        &mut |batch| {
                            entries.extend(batch);
                            let count = entries.len() as u64;
                            progress_state
                                .collection
                                .set_scan_found(&progress_folder, count);
                            if last_publish
                                .is_none_or(|at| at.elapsed() >= Duration::from_millis(1500))
                            {
                                last_publish = Some(Instant::now());
                                let _ = publish_collection_summary(&progress_state);
                            }
                            Ok(())
                        },
                    )?;
                    Ok::<(usize, Vec<TreeDocumentEntry>), String>((total, entries))
                })
                .await;
                let entries = match scanned {
                    Ok(Ok((_, entries))) => entries,
                    Ok(Err(error)) => {
                        if cancel.load(Ordering::SeqCst) || error == "scan cancelled" {
                            let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                            publish_collection_snapshot(state);
                            return;
                        }
                        if is_saf_access_error(&error) {
                            let _ = state
                                .collection
                                .set_tree_folder_available(&folder_id, false);
                            state.emit_notice(
                                "warning",
                                "Folder access was revoked. Pick the folder again to re-authorize it.",
                            );
                        } else {
                            eprintln!("collection SAF folder scan failed: {error}");
                            state.emit_notice("error", format!("Couldn't scan folder: {error}"));
                        }
                        let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                        publish_collection_snapshot(state);
                        return;
                    }
                    Err(error) => {
                        eprintln!("collection SAF folder scan task failed: {error}");
                        state.emit_notice("error", "Couldn't scan the selected folder.");
                        let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                        publish_collection_snapshot(state);
                        return;
                    }
                };
                if cancel.load(Ordering::SeqCst) {
                    let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                    publish_collection_snapshot(state);
                    return;
                }
                let manager = Arc::clone(&state.collection);
                let add_tree = tree_uri.clone();
                let add_name = display_name.clone();
                let added = run_low_priority_task("party-collection-tree", move || {
                    manager.add_tree_folder(&add_tree, &add_name, entries)
                })
                .await;
                match added {
                    Ok(Ok(())) => {
                        state.collection.set_scan_progress(&folder_id, None);
                        state.collection.set_scan_found(&folder_id, 0);
                        publish_collection_snapshot(state);
                        state.metadata_notify.notify_one();
                        state.analysis_notify.notify_one();
                    }
                    Ok(Err(error)) => {
                        if is_saf_access_error(&error) {
                            let _ = state
                                .collection
                                .set_tree_folder_available(&folder_id, false);
                            state.emit_notice(
                                "warning",
                                "Folder access was revoked. Pick the folder again to re-authorize it.",
                            );
                        } else {
                            eprintln!("collection SAF folder import failed: {error}");
                            state.emit_notice("error", format!("Couldn't scan folder: {error}"));
                        }
                        let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                        publish_collection_snapshot(state);
                    }
                    Err(error) => {
                        eprintln!("collection SAF folder import task failed: {error}");
                        state.emit_notice("error", "Couldn't scan the selected folder.");
                        let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                        publish_collection_snapshot(state);
                    }
                }
            }
            #[cfg(not(target_os = "android"))]
            {
                let _ = (cancel, tree_uri, display_name);
                state.emit_notice(
                    "error",
                    "Android SAF folder scanning is only available on Android.",
                );
                let _ = state.collection.finish_folder_scan_state(&folder_id, None);
                publish_collection_snapshot(state);
            }
        }
    }
}

fn enqueue_resumed_collection_scans(state: &AppState) {
    for (folder_id, kind, value, name) in state.collection.folders_needing_resume() {
        let request = if kind == "tree" {
            CollectionScanRequest::Tree {
                folder_id,
                tree_uri: value,
                display_name: name,
            }
        } else {
            CollectionScanRequest::Path {
                folder_id,
                path: value,
            }
        };
        enqueue_collection_scan(state, request);
    }
}

/// Lists downloaded YouTube/SoundCloud audio from the app audio cache as library rows.
///
/// File names in the cache are provider-scoped identifiers; no filesystem path is exposed.
fn cached_collection_tracks(state: &AppState) -> Vec<CollectionTrackDto> {
    cached_collection_tracks_filtered(state, None)
}

fn cached_collection_tracks_filtered(
    state: &AppState,
    only: Option<&HashSet<(String, String)>>,
) -> Vec<CollectionTrackDto> {
    let cache_dir = audio_cache_dir(state);
    let Ok(entries) = fs::read_dir(&cache_dir) else {
        return Vec::new();
    };
    let mut keys: HashSet<(String, String)> = HashSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if name.starts_with('.')
            || lower.ends_with(".part")
            || lower.ends_with(".tmp")
            || lower.ends_with(".analysis.v1")
            || lower.contains(".waveform")
            || lower.ends_with(".duration")
        {
            continue;
        }
        let Some((stem, extension)) = name.rsplit_once('.') else {
            continue;
        };
        let extension = extension.to_ascii_lowercase();
        if let Some(raw_id) = stem.strip_prefix("soundcloud-") {
            if matches!(extension.as_str(), "m4a" | "mp3")
                && !raw_id.is_empty()
                && raw_id.len() <= 20
                && raw_id.bytes().all(|byte| byte.is_ascii_digit())
            {
                let key = ("soundcloud".to_owned(), raw_id.to_owned());
                if only.is_none_or(|set| set.contains(&key)) {
                    keys.insert(key);
                }
            }
            continue;
        }
        if matches!(extension.as_str(), "webm" | "m4a")
            && let Ok(video_id) = normalize_video_id(stem)
        {
            let key = ("youtube".to_owned(), video_id);
            if only.is_none_or(|set| set.contains(&key)) {
                keys.insert(key);
            }
        }
    }
    if keys.is_empty() {
        return Vec::new();
    }

    let history_meta: HashMap<(String, String), (String, Option<String>)> = state
        .history
        .lock()
        .map(|entries| {
            let mut meta: HashMap<(String, String), (String, Option<String>)> = HashMap::new();
            for entry in entries.iter() {
                let key = (entry.provider.clone(), entry.source_id.clone());
                match meta.get_mut(&key) {
                    Some((_, artist)) => {
                        if artist.is_none() && entry.artist.is_some() {
                            *artist = entry.artist.clone();
                        }
                    }
                    None => {
                        meta.insert(key, (entry.title.clone(), entry.artist.clone()));
                    }
                }
            }
            meta
        })
        .unwrap_or_default();
    let mut queued_titles: HashMap<(String, String), String> = current_party_snapshot(state)
        .map(|snapshot| {
            let mut titles = HashMap::new();
            if let Some(current) = snapshot.current_playback {
                titles.insert((current.provider, current.source_id), current.title);
            }
            for proposal in snapshot.pending_proposals {
                titles.insert((proposal.provider, proposal.source_id), proposal.title);
            }
            titles
        })
        .unwrap_or_default();
    let known_artists = state
        .party
        .lock()
        .map(|party| party.track_artists_snapshot())
        .unwrap_or_default();
    let record_summaries: HashMap<String, CollectionAnalysisSummary> = state
        .analysis_records
        .lock()
        .map(|records| {
            records
                .iter()
                .map(|(key, data)| (key.clone(), CollectionAnalysisSummary::from_analysis(data)))
                .collect()
        })
        .unwrap_or_default();
    let inflight: HashMap<String, AnalysisProgress> = state
        .analysis_inflight
        .lock()
        .map(|inflight| inflight.clone())
        .unwrap_or_default();
    let errors: HashMap<String, String> = state
        .analysis_errors
        .lock()
        .map(|errors| errors.clone())
        .unwrap_or_default();

    let likes_map = state
        .likes
        .lock()
        .map(|likes| likes.clone())
        .unwrap_or_default();
    let mut keys: Vec<(String, String)> = keys.into_iter().collect();
    keys.sort();
    let mut tracks = Vec::with_capacity(keys.len());
    for (provider, source_id) in keys {
        let Some(path) = cached_audio_path(state, &provider, &source_id) else {
            continue;
        };
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        let file_size = metadata.len();
        let modified_secs = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let key = track_key(&provider, &source_id);
        let summary = if let Some(summary) = record_summaries.get(&key) {
            Some(summary.clone())
        } else if let Some(data) =
            read_valid_analysis_sidecar(state, &path, file_size, &provider, &source_id)
        {
            store_analysis_record(state, &key, &data);
            Some(CollectionAnalysisSummary::from_analysis(&data))
        } else {
            None
        };
        let progress = inflight.get(&key);
        let analysis_state = if progress.is_some() {
            "analyzing"
        } else if summary.is_some() {
            "done"
        } else if errors.contains_key(&key) {
            "failed"
        } else {
            "pending"
        };
        let track_meta_key = (provider.clone(), source_id.clone());
        let title = history_meta
            .get(&track_meta_key)
            .map(|(title, _)| title.clone())
            .or_else(|| queued_titles.remove(&track_meta_key))
            .unwrap_or_else(|| cached_track_fallback_title(&provider, &source_id));
        let artist = history_meta
            .get(&track_meta_key)
            .and_then(|(_, artist)| artist.clone())
            .or_else(|| known_artists.get(&track_meta_key).cloned());
        let summary = summary.as_ref();
        let like_count = track_like_count(&likes_map, &provider, &source_id);
        let format = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase());
        let waveform_available = state
            .db
            .get()
            .is_some_and(|db| db.waveform_available(&provider, &source_id, file_size));
        tracks.push(CollectionTrackDto {
            key: key.clone(),
            provider: provider.clone(),
            source_id,
            title,
            artist,
            album: None,
            album_artist: None,
            genre: None,
            year: None,
            track_number: None,
            disc_number: None,
            format,
            bitrate_kbps: None,
            sample_rate_hz: None,
            bit_depth: None,
            channels: None,
            quality: None,
            liked: like_count > 0,
            like_count,
            waveform_available,
            duration_secs: summary.and_then(|value| value.duration_secs),
            cached: true,
            origin: "cache".to_owned(),
            folder_id: None,
            folder_name: None,
            file_name: None,
            added_at_secs: Some(modified_secs),
            file_size: Some(file_size),
            analysis_state: analysis_state.to_owned(),
            analysis_stage: progress.map(|value| value.stage.clone()),
            analysis_progress: progress.map(|value| value.progress),
            analysis_error: (analysis_state == "failed")
                .then(|| "Analysis failed. Try reanalyzing this track.".to_owned()),
            metadata_probed: true,
            analysis_source: summary
                .map(|value| value.source.clone())
                .unwrap_or_default(),
            bpm: summary.and_then(|value| value.bpm),
            bpm_raw: summary.and_then(|value| value.bpm_raw),
            bpm_confidence: summary.and_then(|value| value.bpm_confidence),
            musical_key: summary.and_then(|value| value.musical_key.clone()),
            key_camelot: summary.and_then(|value| value.key_camelot.clone()),
            intro_energy: summary.and_then(|value| value.intro_energy),
            outro_energy: summary.and_then(|value| value.outro_energy),
            vocal_score: summary.and_then(|value| value.vocal_score),
            rms_dbfs: summary.and_then(|value| value.rms_dbfs),
            peak_dbfs: summary.and_then(|value| value.peak_dbfs),
            style_tags: summary
                .map(|value| value.style_tags.clone())
                .unwrap_or_default(),
            confidence: summary.map_or(0.0, |value| value.confidence),
            analyzed_at_secs: None,
        });
    }
    tracks.sort_by(|left, right| {
        left.title
            .to_lowercase()
            .cmp(&right.title.to_lowercase())
            .then_with(|| left.source_id.cmp(&right.source_id))
    });
    tracks
}

fn cached_collection_query(
    state: &AppState,
    query: &CollectionQueryDto,
) -> Result<Vec<CollectionTrackDto>, String> {
    let sort = query.sort.trim().to_ascii_lowercase();
    let sort = if sort.is_empty() {
        "title".to_owned()
    } else {
        sort
    };
    if !matches!(
        sort.as_str(),
        "title" | "artist" | "album" | "duration" | "bpm" | "year" | "recent" | "likes"
    ) {
        return Err(
            "collection sort must be title, artist, album, duration, bpm, year, recent or likes"
                .to_owned(),
        );
    }
    let mut tracks = cached_collection_tracks(state);
    let filter_text = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let text_query = query.query.trim().to_lowercase();
    let style = filter_text(&query.style).map(|value| value.to_lowercase());
    let artist = filter_text(&query.artist);
    let album = filter_text(&query.album);
    let genre = filter_text(&query.genre);
    let format = filter_text(&query.format);
    let mut year_from = query.year_from;
    let mut year_to = query.year_to;
    if let Some(year) = query.year {
        year_from = Some(year);
        year_to = Some(year);
    }
    if let (Some(from), Some(to)) = (year_from, year_to)
        && from > to
    {
        year_from = Some(to);
        year_to = Some(from);
    }
    tracks.retain(|track| {
        if query.liked_only && !track.liked {
            return false;
        }
        if let Some(style) = style.as_deref()
            && !track
                .style_tags
                .iter()
                .any(|tag| tag.to_lowercase().contains(style))
        {
            return false;
        }
        if artist.as_deref().is_some_and(|value| {
            !track
                .artist
                .as_deref()
                .is_some_and(|artist| artist.eq_ignore_ascii_case(value))
        }) {
            return false;
        }
        if album.as_deref().is_some_and(|value| {
            !track
                .album
                .as_deref()
                .is_some_and(|album| album.eq_ignore_ascii_case(value))
        }) {
            return false;
        }
        if genre.as_deref().is_some_and(|value| {
            !track
                .genre
                .as_deref()
                .is_some_and(|genre| genre.eq_ignore_ascii_case(value))
        }) {
            return false;
        }
        if format.as_deref().is_some_and(|value| {
            !track
                .format
                .as_deref()
                .is_some_and(|format| format.eq_ignore_ascii_case(value))
        }) {
            return false;
        }
        if year_from.is_some_and(|from| track.year.is_none_or(|year| year < from))
            || year_to.is_some_and(|to| track.year.is_none_or(|year| year > to))
        {
            return false;
        }
        if !text_query.is_empty() {
            let haystack = [
                track.title.as_str(),
                track.artist.as_deref().unwrap_or(""),
                track.album.as_deref().unwrap_or(""),
                track.album_artist.as_deref().unwrap_or(""),
                track.genre.as_deref().unwrap_or(""),
                track.file_name.as_deref().unwrap_or(""),
                track.folder_name.as_deref().unwrap_or(""),
                &track.style_tags.join(" "),
            ]
            .iter()
            .any(|value| value.to_lowercase().contains(&text_query));
            if !haystack {
                return false;
            }
        }
        true
    });
    match sort.as_str() {
        "artist" => tracks.sort_by(|left, right| {
            left.artist
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&right.artist.as_deref().unwrap_or("").to_lowercase())
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "album" => tracks.sort_by(|left, right| {
            left.album
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&right.album.as_deref().unwrap_or("").to_lowercase())
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "duration" => tracks.sort_by(|left, right| {
            left.duration_secs
                .unwrap_or(0.0)
                .partial_cmp(&right.duration_secs.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "bpm" => tracks.sort_by(|left, right| {
            left.bpm
                .unwrap_or(0.0)
                .partial_cmp(&right.bpm.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "year" => tracks.sort_by(|left, right| {
            left.year
                .unwrap_or(0)
                .cmp(&right.year.unwrap_or(0))
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "recent" => tracks.sort_by(|left, right| {
            right
                .added_at_secs
                .unwrap_or(0)
                .cmp(&left.added_at_secs.unwrap_or(0))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "likes" => tracks.sort_by(|left, right| {
            right
                .like_count
                .cmp(&left.like_count)
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        _ => tracks.sort_by(|left, right| {
            left.title
                .to_lowercase()
                .cmp(&right.title.to_lowercase())
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
    }
    Ok(tracks)
}

fn build_autofill_input(
    state: &AppState,
    snapshot: &PartySnapshot,
    auto_fill_enabled: bool,
) -> AutoFillInput {
    let collection_snapshot = build_collection_snapshot(state);
    let mut candidates: Vec<AutoFillCandidate> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for track in &collection_snapshot.tracks {
        let key = (track.provider.clone(), track.source_id.clone());
        if !seen.insert(key) {
            continue;
        }
        let playable = if track.provider == "local" {
            track.cached
        } else {
            track.cached || cached_audio_usable(state, &track.provider, &track.source_id)
        };
        let analysis_state = match track.analysis_state.as_str() {
            "failed" => AutoFillAnalysisState::Failed,
            "done" => AutoFillAnalysisState::Analyzed,
            _ => AutoFillAnalysisState::Pending,
        };
        candidates.push(AutoFillCandidate {
            provider: track.provider.clone(),
            source_id: track.source_id.clone(),
            title: track.title.clone(),
            artist: sanitize_artist_metadata(track.artist.clone()),
            playable,
            analysis_state,
            analysis_confidence: if track.confidence.is_finite() {
                track.confidence.clamp(0.0, 1.0)
            } else {
                0.0
            },
        });
    }
    let history_entries = state
        .history
        .lock()
        .map(|history| history.clone())
        .unwrap_or_default();
    let known_artists = state
        .party
        .lock()
        .map(|party| party.track_artists_snapshot())
        .unwrap_or_default();
    let analysis_records = state
        .analysis_records
        .lock()
        .map(|records| records.clone())
        .unwrap_or_default();
    let analysis_errors = state
        .analysis_errors
        .lock()
        .map(|errors| errors.clone())
        .unwrap_or_default();
    for entry in &history_entries {
        let key = (entry.provider.clone(), entry.source_id.clone());
        if seen.contains(&key) {
            continue;
        }
        let playable = if entry.provider == "local" {
            state
                .collection
                .track_info(&entry.source_id)
                .is_some_and(|info| info.available)
        } else if matches!(entry.provider.as_str(), "youtube" | "soundcloud") {
            cached_audio_usable(state, &entry.provider, &entry.source_id)
                || provider_available(state, &entry.provider)
        } else {
            cached_audio_path(state, &entry.provider, &entry.source_id).is_some()
        };
        if !playable {
            continue;
        }
        seen.insert(key.clone());
        let analysis_key = track_key(&entry.provider, &entry.source_id);
        let record = analysis_records.get(&analysis_key);
        let failed = analysis_errors.contains_key(&analysis_key);
        let analysis_state = if failed {
            AutoFillAnalysisState::Failed
        } else if record.is_some() {
            AutoFillAnalysisState::Analyzed
        } else if entry.provider == "local" {
            let pending = state.collection.track_info(&entry.source_id).is_some();
            if pending {
                AutoFillAnalysisState::Pending
            } else {
                AutoFillAnalysisState::Failed
            }
        } else {
            AutoFillAnalysisState::Pending
        };
        let artist = sanitize_artist_metadata(entry.artist.clone()).or_else(|| {
            known_artists
                .get(&(entry.provider.clone(), entry.source_id.clone()))
                .cloned()
        });
        candidates.push(AutoFillCandidate {
            provider: entry.provider.clone(),
            source_id: entry.source_id.clone(),
            title: entry.title.clone(),
            artist,
            playable,
            analysis_state,
            analysis_confidence: record
                .map(|record| record.confidence.clamp(0.0, 1.0))
                .unwrap_or(0.0),
        });
    }
    let likes_map = state
        .likes
        .lock()
        .map(|likes| likes.clone())
        .unwrap_or_default();
    let mut likes = BTreeMap::new();
    for (key, participants) in likes_map {
        let Some((provider, source_id)) = key.split_once(':') else {
            continue;
        };
        let unique: HashSet<&str> = participants
            .iter()
            .map(String::as_str)
            .filter(|participant| !participant.trim().is_empty())
            .collect();
        let count = u32::try_from(unique.len()).unwrap_or(u32::MAX);
        likes.insert(
            TrackKey::new(provider, source_id),
            TrackLikeStats::new(count, count),
        );
    }
    let history: Vec<AutoFillHistoryEntry> = history_entries
        .iter()
        .map(|entry| {
            AutoFillHistoryEntry::new(
                entry.provider.clone(),
                entry.source_id.clone(),
                entry.played_at_secs,
            )
        })
        .collect();
    let current = snapshot
        .current_playback
        .as_ref()
        .map(|playback| TrackKey::new(playback.provider.clone(), playback.source_id.clone()));
    let pending: Vec<TrackKey> = snapshot
        .pending_proposals
        .iter()
        .filter(|proposal| !proposal.auto_filled)
        .map(|proposal| TrackKey::new(proposal.provider.clone(), proposal.source_id.clone()))
        .collect();
    AutoFillInput {
        candidates,
        likes,
        history,
        current,
        pending,
        auto_fill_enabled,
        selection_seed: 0,
    }
}

fn emit_local_notification(state: &AppState, draft: NotificationDraft, kind: &str, id: String) {
    let preferences = state
        .settings
        .lock()
        .map(|settings| settings.notifications)
        .unwrap_or_default();
    let update = {
        let mut store = state
            .notifications
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let update = store.record_local(
            &preferences,
            draft.category,
            kind,
            &draft.group_key,
            &draft.title,
            &draft.detail,
            &draft.tone,
            id,
            unix_secs_now(),
        );
        persist_notifications_for_state(state, &store.items);
        update
    };
    state.emit_event("party://notifications", &update.state);
    if let Some(toast) = update.toast {
        state.emit_event("party://notification-toast", &toast);
    }
}

fn queue_notification_id(generation: u64) -> String {
    format!("queue-empty-{}-{generation}", unix_secs_now())
}

fn notify_queue_empty_for_transition(
    state: &AppState,
    generation: u64,
    auto_filled: Option<(&str, Option<&str>)>,
) {
    let draft = draft_queue_notification(format!("queue:empty:{generation}"), auto_filled);
    let kind = if auto_filled.is_some() {
        "queue_auto_filled"
    } else {
        "queue_empty"
    };
    let id = queue_notification_id(generation);
    if let Ok(mut monitor) = state.monitor.lock() {
        monitor.queue_notification_id = Some(id.clone());
    }
    emit_local_notification(state, draft, kind, id);
}

fn update_queue_notification_detail(state: &AppState, detail: &str) {
    let id = state
        .monitor
        .lock()
        .ok()
        .and_then(|monitor| monitor.queue_notification_id.clone());
    let Some(id) = id else {
        return;
    };
    let updated = {
        let mut store = state
            .notifications
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let updated = store.update_local_detail(&id, detail);
        if updated.is_some() {
            persist_notifications_for_state(state, &store.items);
        }
        updated
    };
    if let Some(state_dto) = updated {
        state.emit_event("party://notifications", &state_dto);
    }
}

fn apply_auto_fill_choice(
    state: &AppState,
    choice: &party_core::autofill::AutoFillChoice,
) -> Result<(String, PartySnapshot), String> {
    let mut party = state
        .party
        .lock()
        .map_err(|_| "party state lock is poisoned".to_owned())?;
    party.clear_auto_fill_suppression();
    let proposal = party
        .set_auto_fill(
            &choice.title,
            &choice.provider,
            &choice.source_id,
            choice.artist.as_deref(),
        )
        .map_err(|error| error.to_string())?;
    let snapshot = party.snapshot();
    Ok((proposal.proposal_id.to_string(), snapshot))
}

fn record_auto_fill_added(state: &AppState, proposal_id: String) {
    if let Ok(mut monitor) = state.monitor.lock() {
        monitor.was_queue_empty = false;
        monitor.auto_fill_last_id = Some(proposal_id);
        monitor.auto_fill_suppressed = false;
        monitor.auto_fill_replacement_used = false;
    }
}

fn attempt_auto_fill_on_empty(state: &AppState, generation: u64) {
    let (armed, suppressed) = state
        .monitor
        .lock()
        .map(|monitor| (monitor.auto_fill_armed, monitor.auto_fill_suppressed))
        .unwrap_or((false, false));
    if !armed {
        return;
    }
    if suppressed {
        update_queue_notification_detail(state, "Auto-filled track removed.");
        return;
    }
    let settings = state
        .settings
        .lock()
        .map(|settings| settings.clone())
        .unwrap_or_default();
    let Ok(snapshot) = current_party_snapshot(state) else {
        return;
    };
    let _ = sync_likes_state(state);
    let _ = sync_history_state(state);
    let input = build_autofill_input(state, &snapshot, settings.auto_fill_enabled);
    if let Some(choice) = select_auto_fill(&input)
        && let Ok((proposal_id, snapshot)) = apply_auto_fill_choice(state, &choice)
    {
        record_auto_fill_added(state, proposal_id);
        state.publish_snapshot(&snapshot);
        notify_queue_empty_for_transition(
            state,
            generation,
            Some((&choice.title, choice.artist.as_deref())),
        );
        return;
    }
    if let Ok(mut monitor) = state.monitor.lock() {
        monitor.auto_fill_last_id = None;
    }
    notify_queue_empty_for_transition(state, generation, None);
}

fn observe_auto_fill_state(state: &AppState, snapshot: &PartySnapshot) {
    let pending_auto_id = snapshot
        .pending_proposals
        .iter()
        .find(|proposal| proposal.auto_filled)
        .map(|proposal| proposal.proposal_id.to_string());
    let current_auto = snapshot
        .current_playback
        .as_ref()
        .is_some_and(|playback| playback.auto_filled);
    let mut removed = false;
    if let Ok(mut monitor) = state.monitor.lock() {
        if let Some(id) = pending_auto_id {
            monitor.auto_fill_last_id = Some(id);
        } else if monitor.auto_fill_last_id.take().is_some() && !current_auto {
            removed = true;
        }
    }
    if removed {
        update_queue_notification_detail(state, "Auto-filled track removed.");
    }
}

fn handle_queue_state(state: &AppState, snapshot: &PartySnapshot) {
    let is_empty = snapshot.current_playback.is_none() && snapshot.pending_proposals.is_empty();
    let user_playback_started = snapshot
        .current_playback
        .as_ref()
        .is_some_and(|playback| !playback.auto_filled);
    let generation = match state.monitor.lock() {
        Ok(mut monitor) => {
            if user_playback_started {
                monitor.auto_fill_armed = true;
            }
            if is_empty {
                if !monitor.auto_fill_armed {
                    // Cold start / never-played empty queue: no auto-fill and no notification.
                    monitor.was_queue_empty = true;
                    monitor.auto_fill_replacement_used = false;
                    None
                } else if monitor.was_queue_empty {
                    None
                } else {
                    monitor.was_queue_empty = true;
                    monitor.queue_empty_generation = monitor.queue_empty_generation.wrapping_add(1);
                    monitor.auto_fill_replacement_used = false;
                    Some(monitor.queue_empty_generation)
                }
            } else {
                monitor.was_queue_empty = false;
                let user_activity = snapshot.current_playback.is_some()
                    || snapshot
                        .pending_proposals
                        .iter()
                        .any(|proposal| !proposal.auto_filled);
                if user_activity {
                    monitor.auto_fill_suppressed = false;
                }
                None
            }
        }
        Err(_) => None,
    };
    if let Some(generation) = generation {
        attempt_auto_fill_on_empty(state, generation);
    }
}

fn notify_auto_fill_analysis_updated(state: &AppState, _provider: &str, _source_id: &str) {
    let Ok(snapshot) = current_party_snapshot(state) else {
        return;
    };
    let Some(pending_auto) = snapshot
        .pending_proposals
        .iter()
        .find(|proposal| proposal.auto_filled)
        .cloned()
    else {
        return;
    };
    if snapshot.current_playback.is_some() {
        return;
    }
    let user_pending = snapshot
        .pending_proposals
        .iter()
        .any(|proposal| !proposal.auto_filled);
    if user_pending {
        let removed = state
            .party
            .lock()
            .ok()
            .and_then(|mut party| party.remove_auto_fill("user_proposal_pending"));
        if removed.is_some() {
            if let Ok(mut monitor) = state.monitor.lock() {
                monitor.auto_fill_suppressed = true;
                monitor.auto_fill_last_id = None;
            }
            if let Ok(updated) = current_party_snapshot(state) {
                state.publish_snapshot(&updated);
            }
            update_queue_notification_detail(
                state,
                "Auto-filled track removed for a user proposal.",
            );
        }
        return;
    }
    if state
        .monitor
        .lock()
        .map(|monitor| monitor.auto_fill_suppressed)
        .unwrap_or(true)
    {
        return;
    }
    let settings = state
        .settings
        .lock()
        .map(|settings| settings.clone())
        .unwrap_or_default();
    if !settings.auto_fill_enabled {
        return;
    }
    let input = build_autofill_input(state, &snapshot, true);
    let Some(best) = select_auto_fill(&input) else {
        return;
    };
    if best.provider == pending_auto.provider && best.source_id == pending_auto.source_id {
        return;
    }
    let auto_key = TrackKey::new(
        pending_auto.provider.clone(),
        pending_auto.source_id.clone(),
    );
    let mut auto_input = input.clone();
    let mut excluded_for_auto: Vec<TrackKey> = auto_input
        .candidates
        .iter()
        .filter(|candidate| {
            !(candidate.provider == auto_key.provider && candidate.source_id == auto_key.source_id)
        })
        .map(|candidate| TrackKey::new(candidate.provider.clone(), candidate.source_id.clone()))
        .collect();
    excluded_for_auto.extend(auto_input.pending.iter().cloned());
    auto_input.pending = excluded_for_auto;
    auto_input.current = None;
    let strictly_better = match select_auto_fill(&auto_input) {
        Some(auto_choice) => is_strictly_better_auto_fill_score(&best.score, &auto_choice.score),
        None => true,
    };
    if !strictly_better {
        return;
    }
    let replacement_used = state
        .monitor
        .lock()
        .map(|monitor| monitor.auto_fill_replacement_used)
        .unwrap_or(true);
    let policy = AutoFillRemovalPolicy {
        pending_auto_filled: true,
        playback_started: false,
        user_proposal_submitted: false,
        user_proposal_pending: false,
        user_track_analysis_changed: false,
        better_candidate_available: true,
        replacement_already_used: replacement_used,
    };
    let Some(reason) = should_remove_auto_fill(&policy) else {
        return;
    };
    if policy.replacement_allowed(reason) && !replacement_used {
        let replaced = {
            let mut party = match state.party.lock() {
                Ok(party) => party,
                Err(_) => return,
            };
            party.remove_auto_fill("better_analysis");
            let result = party.set_auto_fill(
                &best.title,
                &best.provider,
                &best.source_id,
                best.artist.as_deref(),
            );
            result.map(|proposal| (proposal, party.snapshot()))
        };
        if let Ok((proposal, snapshot)) = replaced {
            if let Ok(mut monitor) = state.monitor.lock() {
                monitor.auto_fill_replacement_used = true;
                monitor.auto_fill_last_id = Some(proposal.proposal_id.to_string());
                monitor.was_queue_empty = false;
            }
            state.publish_snapshot(&snapshot);
            let detail = match best.artist.as_deref() {
                Some(artist) => format!("Auto-filled {} by {artist}", best.title),
                None => format!("Auto-filled {}", best.title),
            };
            update_queue_notification_detail(state, &detail);
        }
        return;
    }
    let removed_snapshot = {
        let mut party = match state.party.lock() {
            Ok(party) => party,
            Err(_) => return,
        };
        party.remove_auto_fill("better_analysis");
        party.snapshot()
    };
    if let Ok(mut monitor) = state.monitor.lock() {
        monitor.auto_fill_suppressed = true;
        monitor.auto_fill_last_id = None;
    }
    state.publish_snapshot(&removed_snapshot);
    update_queue_notification_detail(
        state,
        "Auto-filled track removed for a better analyzed track.",
    );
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
    cached_audio_path_in(
        &audio_cache_dir(state),
        &state.collection,
        provider,
        source_id,
    )
}

fn cached_audio_path_in(
    cache_dir: &Path,
    collection: &CollectionManager,
    provider: &str,
    source_id: &str,
) -> Option<PathBuf> {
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
        "local" => collection.path_for_source(source_id),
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
    let resolved = match provider {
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
        "local" => match state.collection.local_source_for(source_id) {
            Some(LocalSource::Path(path)) => {
                Ok((path, state.collection.duration_for_source(source_id)))
            }
            Some(LocalSource::Tree { .. }) => Err(ResolveFailure::Failed(
                "This SAF track must be played through the Android document provider.".to_owned(),
            )),
            None => Err(ResolveFailure::Failed(
                "This local track is no longer available in Sounds.".to_owned(),
            )),
        },
        other => Err(ResolveFailure::Failed(format!(
            "provider '{other}' has no playable audio source yet"
        ))),
    };
    if resolved.is_ok() {
        if provider == "local" {
            record_host_track_state(state, provider, source_id, None, false, Some("folder"));
        } else {
            record_host_track_state(state, provider, source_id, None, true, Some("cache"));
        }
    }
    resolved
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
    /// Android SAF document read directly through a detached content-resolver descriptor.
    Saf {
        tree_uri: String,
        document_id: String,
        file_name: String,
        file_size: Option<u64>,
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
                SoundCloudDownloadStart::Cached(download) => {
                    let duration_hint =
                        cached_sidecar_duration(&download.path).or(download.duration_secs);
                    Ok(PreparedAudio::Complete {
                        path: download.path,
                        duration_hint,
                    })
                }
                SoundCloudDownloadStart::Streaming(job) => {
                    Ok(PreparedAudio::Streaming(StreamingJob::SoundCloud(job)))
                }
            }
        }
        "local" => match state.collection.local_source_for(source_id) {
            Some(LocalSource::Path(path)) => Ok(PreparedAudio::Complete {
                path,
                duration_hint: state.collection.duration_for_source(source_id),
            }),
            Some(LocalSource::Tree {
                tree_uri,
                document_id,
                file_name,
                file_size,
            }) => Ok(PreparedAudio::Saf {
                tree_uri,
                document_id,
                file_name,
                file_size,
                duration_hint: state.collection.duration_for_source(source_id),
            }),
            None => Err("This local track is no longer available in Sounds.".to_owned()),
        },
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

#[allow(clippy::too_many_arguments)]
async fn play_saf_track(
    state: &AppState,
    tree_uri: String,
    document_id: String,
    file_name: String,
    file_size: Option<u64>,
    duration_hint: Option<f64>,
    playback_id: &str,
    source_id: &str,
    cancel: &Arc<AtomicBool>,
    gain: f32,
) -> Result<PlayOutcome, String> {
    if cancel.load(Ordering::SeqCst)
        || !runtime_active(state)
        || !playback_is_current(state, playback_id)
    {
        return Ok(PlayOutcome::Aborted);
    }
    #[cfg(target_os = "android")]
    {
        let open_tree = tree_uri.clone();
        let open_document = document_id.clone();
        let open_name = file_name.clone();
        let stream = tauri::async_runtime::spawn_blocking(move || {
            android_saf::streaming_input(open_tree, open_document, &open_name, file_size)
        })
        .await
        .map_err(|error| format!("SAF reader task failed: {error}"))?;
        let stream = match stream {
            Ok(stream) => stream,
            Err(error) => {
                let lower = error.to_ascii_lowercase();
                if lower.contains("revoked")
                    || lower.contains("permission")
                    || lower.contains("securityexception")
                {
                    let _ = state.collection.mark_tree_source_unavailable(source_id);
                    state.emit_notice(
                        "warning",
                        "Folder access was revoked. Pick the folder again to re-authorize it.",
                    );
                }
                return Err(error);
            }
        };
        let audio = state.audio.clone();
        let play_result = tauri::async_runtime::spawn_blocking(move || {
            audio.play_stream_with_fades_and_duration_gain(stream, 1.5, 2.0, duration_hint, gain)
        })
        .await
        .map_err(|error| format!("SAF playback task failed: {error}"))?;
        play_result.map_err(|error| format!("playback failed: {error}"))?;
        if cancel.load(Ordering::SeqCst)
            || !runtime_active(state)
            || !playback_is_current(state, playback_id)
        {
            state.audio.stop_with_fade(0.3);
            return Ok(PlayOutcome::Aborted);
        }
        spawn_saf_waveform_task(state, playback_id, source_id, file_size, duration_hint);
        Ok(PlayOutcome::Started)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (
            state,
            tree_uri,
            document_id,
            file_name,
            file_size,
            duration_hint,
            playback_id,
            source_id,
            cancel,
            gain,
        );
        Err("Android SAF playback is only available on Android.".to_owned())
    }
}

#[allow(clippy::too_many_arguments)]
async fn play_complete_file(
    state: &AppState,
    path: PathBuf,
    start_secs: f64,
    duration_hint: Option<f64>,
    playback_id: &str,
    cancel: &Arc<AtomicBool>,
    gain: f32,
    write_waveform_sidecar: bool,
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
    if let Some(measured_duration) = cached_sidecar_duration(&path) {
        state.audio.set_measured_duration(&path, measured_duration);
    }

    if cancel.load(Ordering::SeqCst)
        || !runtime_active(state)
        || !playback_is_current(state, playback_id)
    {
        state.audio.stop_with_fade(0.3);
        return Ok(PlayOutcome::Aborted);
    }
    spawn_waveform_task(
        state,
        &path,
        playback_id,
        duration_hint,
        write_waveform_sidecar,
    );
    Ok(PlayOutcome::Started)
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn spawn_saf_waveform_task(
    state: &AppState,
    playback_id: &str,
    source_id: &str,
    file_size: Option<u64>,
    duration_hint_secs: Option<f64>,
) {
    if !playback_is_current(state, playback_id) {
        return;
    }
    let generation = {
        let Ok(mut waveform) = state.waveform.lock() else {
            return;
        };
        if waveform.playback_id.as_deref() != Some(playback_id) {
            return;
        }
        let generation = next_waveform_generation(state);
        waveform.path = Some(format!("saf:{source_id}"));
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
    let stored = state.db.get().and_then(|db| {
        let size = file_size?;
        db.load_waveform("local", source_id, size).ok().flatten()
    });
    let emitted_dto = if let Some(decoded) = stored {
        let peaks_ready = valid_waveform_peaks(&decoded.peaks);
        let duration = (decoded.duration_secs.is_finite() && decoded.duration_secs > 0.0)
            .then_some(decoded.duration_secs);
        let mut dto = None;
        if let Ok(mut waveform) = state.waveform.lock()
            && waveform.playback_id.as_deref() == Some(playback_id)
            && waveform_generation_is_current(state, generation)
        {
            waveform.peaks = decoded.peaks;
            waveform.duration_secs = duration;
            waveform.ready = peaks_ready;
            waveform.status = if peaks_ready { "ready" } else { "unavailable" }.to_owned();
            waveform.error = if peaks_ready {
                None
            } else {
                Some("decoded waveform is empty".to_owned())
            };
            dto = Some(waveform_dto(&waveform));
        }
        dto
    } else {
        mark_waveform_unavailable(
            state,
            playback_id,
            generation,
            "Waveform is not available yet. Analysis runs in the background.",
            duration_hint_secs,
        )
    };
    if let Some(dto) = emitted_dto {
        state.emit_event("party://waveform", &dto);
        state.publish_guest_waveform();
    }
}

fn spawn_waveform_task(
    state: &AppState,
    path: &Path,
    playback_id: &str,
    duration_hint_secs: Option<f64>,
    write_sidecar: bool,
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
    let waveform_track = current_party_snapshot(state)
        .ok()
        .and_then(|snapshot| snapshot.current_playback)
        .filter(|playback| playback.playback_id.as_str() == playback_id)
        .map(|playback| (playback.provider, playback.source_id));
    let waveform_db = state.db.get().cloned();
    let fallback_duration = cached_sidecar_duration(&waveform_path)
        .or_else(|| duration_hint_secs.filter(|seconds| seconds.is_finite() && *seconds > 0.0));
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
        let mut join = Box::pin(run_low_priority_task("party-waveform", move || {
            // Skip queued work for a track that was already skipped before decoding starts.
            if !waveform_generation_is_current(&compute_state, generation) {
                return None;
            }
            let file_size = fs::metadata(&waveform_path)
                .ok()
                .map(|metadata| metadata.len());
            if let (Some(db), Some((provider, source_id)), Some(file_size)) =
                (waveform_db.as_ref(), waveform_track.as_ref(), file_size)
                && let Ok(Some(decoded)) = db.load_waveform(provider, source_id, file_size)
            {
                return Some(Ok(party_audio::WaveformAnalysis {
                    peaks: decoded.peaks,
                    duration_secs: decoded.duration_secs,
                }));
            }
            let write_sidecar_effective = write_sidecar && waveform_db.is_none();
            let result = load_or_compute_waveform(
                &waveform_path,
                duration_hint_secs,
                Some(block_cancel.as_ref()),
                write_sidecar_effective,
            );
            if let Ok(analysis) = &result
                && let (Some(db), Some((provider, source_id)), Some(file_size)) =
                    (waveform_db.as_ref(), waveform_track.as_ref(), file_size)
                && analysis.duration_secs.is_finite()
                && analysis.duration_secs > 0.0
                && valid_waveform_peaks(&analysis.peaks)
            {
                let _ = db.store_waveform(
                    provider,
                    source_id,
                    file_size,
                    &analysis.peaks,
                    analysis.duration_secs,
                );
            }
            Some(result)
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
                        .set_measured_duration(&waveform_status_path, duration);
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
            waveform_state.publish_guest_waveform();
            let status = playback_status(&waveform_state);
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
    if !matches!(
        playback.provider.as_str(),
        "youtube" | "soundcloud" | "local"
    ) {
        return Err(format!(
            "provider '{}' has no playable audio source yet",
            playback.provider
        ));
    }
    if !runtime_active(state) || cancel.load(Ordering::SeqCst) {
        return Ok(PlayOutcome::Aborted);
    }
    if playback.provider == "local" && !state.collection.local_source_available(&playback.source_id)
    {
        return Err("This local track is no longer available in Sounds.".to_owned());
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
            if playback.provider == "local" {
                record_host_track_state(
                    state,
                    &playback.provider,
                    &playback.source_id,
                    None,
                    false,
                    Some("folder"),
                );
            } else {
                record_host_track_state(
                    state,
                    &playback.provider,
                    &playback.source_id,
                    None,
                    true,
                    Some("cache"),
                );
            }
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
                playback.provider != "local",
            )
            .await;
        }
        Ok(PreparedAudio::Saf {
            tree_uri,
            document_id,
            file_name,
            file_size,
            duration_hint,
        }) => {
            let playback_gain =
                track_playback_gain_for(state, &playback.provider, &playback.source_id);
            return play_saf_track(
                state,
                tree_uri,
                document_id,
                file_name,
                file_size,
                duration_hint,
                &playback_id,
                &source_id,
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
                            record_host_track_state(
                                &finish_state,
                                &finish_provider,
                                &finish_source,
                                None,
                                true,
                                Some("cache"),
                            );
                            spawn_waveform_task(
                                &finish_state,
                                &final_path,
                                &finish_id,
                                duration_hint,
                                true,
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
        playback.provider != "local",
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
    wake_analysis_after_playback_change(state);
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
    wake_analysis_after_playback_change(state);
    state.publish_snapshot(&snapshot);
    observe_auto_fill_state(state, &snapshot);
    handle_queue_state(state, &snapshot);
    Ok(snapshot)
}

/// Advances after a playback failure without crediting it as completed.
fn fail_and_advance_party(
    state: &AppState,
    failed_playback_id: &str,
) -> Result<PartySnapshot, String> {
    remove_auto_dj_plan(state, failed_playback_id);
    clear_transition_override(state);
    let failed_auto_filled = state
        .party
        .lock()
        .ok()
        .and_then(|party| party.snapshot().current_playback)
        .is_some_and(|playback| playback.auto_filled);
    if failed_auto_filled && let Ok(mut monitor) = state.monitor.lock() {
        monitor.auto_fill_suppressed = true;
        monitor.auto_fill_last_id = None;
    }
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
    wake_analysis_after_playback_change(state);
    state.publish_snapshot(&snapshot);
    observe_auto_fill_state(state, &snapshot);
    handle_queue_state(state, &snapshot);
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
    wake_analysis_after_playback_change(state);
    state.publish_snapshot(&snapshot);
    observe_auto_fill_state(state, &snapshot);
    handle_queue_state(state, &snapshot);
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

fn analysis_cache_preserve_keys(state: &AppState) -> Vec<String> {
    let Ok(snapshot) = current_party_snapshot(state) else {
        return Vec::new();
    };
    analysis_candidate_order(&snapshot)
        .into_iter()
        .map(|candidate| track_key(&candidate.provider, &candidate.source_id))
        .collect()
}

fn store_analysis_record_memory(state: &AppState, key: &str, data: &TrackAnalysisData) {
    let may_evict = state
        .analysis_records
        .lock()
        .map(|records| {
            !records.contains_key(key) && records.len() >= MAX_ANALYSIS_RECORDS_IN_MEMORY
        })
        .unwrap_or(false);
    let preserve = if may_evict {
        analysis_cache_preserve_keys(state)
    } else {
        Vec::new()
    };
    if let Ok(mut records) = state.analysis_records.lock() {
        records.insert_preserving(key.to_owned(), data.clone(), &preserve);
    }
}

fn store_analysis_record(state: &AppState, key: &str, data: &TrackAnalysisData) {
    store_analysis_record_memory(state, key, data);
    if let Some(db) = state.db.get()
        && let Some((provider, source_id)) = key.split_once(':')
        && let Err(error) = db.store_analysis(provider, source_id, data, None)
    {
        eprintln!(
            "analysis database store failed for {key}: {}",
            truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
        );
    }
}

/// `PlaybackStatus.playing` means "a track is loaded and not finished", so it stays true
/// while paused. Only an actively running (not paused) or transiently preparing/seeking/
/// transitioning playback must pause background work.
fn active_playback_state(
    playing: bool,
    paused: bool,
    preparing: bool,
    loading: bool,
    seeking: bool,
    transitioning: bool,
) -> bool {
    (playing && !paused) || preparing || loading || seeking || transitioning
}

fn playback_is_active(state: &AppState) -> bool {
    let status = playback_status(state);
    let loading = state
        .loading
        .lock()
        .map(|loading| loading.playback_id.is_some())
        .unwrap_or(false);
    let seeking = state.active_seeks.load(Ordering::SeqCst) > 0;
    let transitioning = state
        .audio
        .transition_status()
        .is_some_and(|status| status.active && status.phase != TransitionPhase::Finished);
    active_playback_state(
        status.playing,
        status.paused,
        status.preparing,
        loading,
        seeking,
        transitioning,
    )
}

/// Clears residual cooldowns and wakes the analysis loop after a playback stop/skip/removal
/// so pending on-demand work can resume immediately instead of waiting for a timer.
fn wake_analysis_after_playback_change(state: &AppState) {
    if let Ok(mut monitor) = state.monitor.lock() {
        monitor.background_cooldown_until = None;
    }
    state.analysis_notify.notify_one();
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
    // Only mirror completed local-model records. DSP/ReccoBeats-only fallbacks stay in memory
    // so a cancelled or degraded pass can be retried instead of poisoning the persistent cache.
    if !data.source.contains("local") || state.db.get().is_some() {
        return;
    }
    let dir = analysis_store_dir(state);
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let sidecar = analysis_store_sidecar_path(&dir, provider, source_id);
    if let Some(existing) = AnalysisEngine::read_valid_sidecar_file(&sidecar, data.file_size)
        && existing == *data
    {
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
    let inference_cache: Option<Arc<dyn party_analysis::InferenceCache>> =
        state.db.get().map(|db| {
            Arc::new(db::DbInferenceCache::new(Arc::clone(db)))
                as Arc<dyn party_analysis::InferenceCache>
        });
    for lane_engine in analysis_lane_engines(state) {
        let mut engine = lock_analysis_engine(&lane_engine);
        engine.set_models_dir(models_dir);
        engine.set_inference_cache(inference_cache.clone());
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

/// Runs CPU-heavy background work on a dedicated low-priority OS thread.
///
/// Analysis, waveform decoding and folder scans can run for seconds; lowering only these
/// threads keeps playback decoding, the output callback and the UI at normal priority.
async fn run_low_priority_task<T: Send + 'static>(
    name: &'static str,
    task: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = party_analysis::lower_current_thread_priority();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task))
                .map_err(|_| format!("{name} task panicked"));
            let _ = sender.send(outcome);
        });
    if let Err(error) = spawned {
        return Err(format!("{name} task could not start: {error}"));
    }
    match receiver.await {
        Ok(result) => result,
        Err(_) => Err(format!("{name} task stopped unexpectedly")),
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

/// Builds the bounded on-demand DJ analysis window from a snapshot:
/// current playback first, then the next [`ANALYSIS_LOOKAHEAD`] pending proposals
/// in the exact playback order exposed by `snapshot.pending_proposals`.
///
/// Everything else stays `On demand` until it enters this window. Pending proposals
/// are already ordered by round and within-round playback order by the scheduler;
/// re-ordering them here would analyze later tracks instead of the actual Up next
/// queue and leave the next tracks stuck on demand.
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
    let window = if snapshot.current_playback.is_some() {
        1 + ANALYSIS_LOOKAHEAD
    } else {
        ANALYSIS_LOOKAHEAD
    };
    for proposal in &snapshot.pending_proposals {
        if candidates.len() >= window {
            break;
        }
        push_analysis_candidate(
            &mut candidates,
            &mut seen,
            &proposal.provider,
            &proposal.source_id,
            &proposal.title,
        );
    }
    candidates.truncate(window);
    candidates
}

fn read_valid_analysis_sidecar(
    state: &AppState,
    audio_path: &Path,
    file_size: u64,
    provider: &str,
    source_id: &str,
) -> Option<TrackAnalysisData> {
    if let Some(db) = state.db.get()
        && let Ok(Some(data)) = db.load_analysis(provider, source_id, Some(file_size))
    {
        return Some(data);
    }
    let primary = party_analysis::sidecar_path(audio_path);
    if let Some(data) = AnalysisEngine::read_valid_sidecar_file(&primary, file_size) {
        return Some(data);
    }
    let store = analysis_store_sidecar_path(&analysis_store_dir(state), provider, source_id);
    AnalysisEngine::read_valid_sidecar_file(&store, file_size)
        .filter(|data| data.source.contains("local"))
}

fn analysis_record_loaded(state: &AppState, key: &str) -> bool {
    state
        .analysis_records
        .lock()
        .map(|records| records.contains_key(key))
        .unwrap_or(true)
}

/// Whether a local track already has both its persisted collection state and full analysis
/// record available in memory. A done collection row without a loaded record must remain
/// eligible for preload/reanalysis instead of being skipped forever.
fn local_analysis_ready(state: &AppState, key: &str, source_id: &str) -> bool {
    state.collection.analysis_done(source_id) && analysis_record_loaded(state, key)
}

/// Applies a persisted analysis sidecar for a cached candidate without taking a worker lane.
fn try_preload_cached_analysis(state: &AppState, provider: &str, source_id: &str) -> bool {
    let key = track_key(provider, source_id);
    let inflight = state
        .analysis_inflight
        .lock()
        .map(|inflight| inflight.contains_key(&key))
        .unwrap_or(true);
    if inflight {
        return false;
    }
    if provider == "local" {
        if !state.collection.analysis_done(source_id) || analysis_record_loaded(state, &key) {
            return false;
        }
        let Some(data) = state.collection.analysis_record(source_id) else {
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
        store_analysis_record_memory(state, &key, &data);
        apply_analysis_features(state, provider, source_id, &data);
        return true;
    }
    let done = state
        .analysis_local_done
        .lock()
        .map(|done| done.contains(&key))
        .unwrap_or(true);
    if done {
        return false;
    }
    let recorded = analysis_record_loaded(state, &key);
    if recorded {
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
        if let Some(source_id) = key.strip_prefix("local:")
            && state.collection.clear_progress(source_id)
        {
            publish_collection_track_delta(state, &[source_id.to_owned()]);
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

fn foreground_local_source(
    state: &AppState,
    provider: &str,
    source_id: &str,
) -> Option<LocalSource> {
    if provider == "local" {
        state.collection.local_source_for(source_id)
    } else {
        cached_audio_path(state, provider, source_id).map(LocalSource::Path)
    }
}

fn start_local_analysis_lane(
    state: &AppState,
    lane_index: usize,
    candidate: &AnalysisCandidate,
    source: LocalSource,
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
    let is_local_collection = provider == "local";
    if is_local_collection {
        state.collection.promote_job_to_foreground(&source_id);
        if state.collection.set_progress(
            &source_id,
            Some("decoding".to_owned()),
            Some(AnalysisStage::Decoding.progress().clamp(0.0, 1.0)),
        ) {
            publish_collection_track_delta(state, std::slice::from_ref(&source_id));
        }
    }
    let task_state = state.clone();
    let worker_cancel = Arc::clone(&cancel);
    let task_title = title;
    let task_key = key.clone();
    let task_provider = provider.clone();
    let task_source = source_id.clone();
    let wave_provider = provider.clone();
    let wave_source = source_id.clone();
    let waveform_file_size = match &source {
        LocalSource::Path(path) => fs::metadata(path).ok().map(|metadata| metadata.len()),
        LocalSource::Tree { file_size, .. } => *file_size,
    };
    let use_cache_sidecar = state.db.get().is_none();
    let write_primary_sidecar = provider != "local" && state.db.get().is_none();
    let finish_key = key;
    let finish_provider = provider;
    let finish_source = source_id;
    tauri::async_runtime::spawn(async move {
        let block_state = task_state.clone();
        let block_cancel = Arc::clone(&worker_cancel);
        let join = run_low_priority_task("party-analysis", move || {
            let _heavy_permit = heavy_permit;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let reccobeats_enabled = block_state
                    .settings
                    .lock()
                    .map(|settings| settings.reccobeats_enabled)
                    .unwrap_or(true);
                let progress_state = block_state.clone();
                let progress_key = task_key.clone();
                let progress_source = task_source.clone();
                let progress_is_local = task_provider.as_str() == "local";
                let mut last_collection_publish: Option<Instant> = None;
                let mut on_progress =
                    move |stage: AnalysisStage| {
                        let stage_name = stage.as_str().to_owned();
                        let progress = stage.progress().clamp(0.0, 1.0);
                        let stage_changed = progress_state.analysis_inflight.lock().ok().and_then(
                            |mut inflight| {
                                let entry = inflight.get_mut(&progress_key)?;
                                let changed = entry.stage != stage_name;
                                entry.stage = stage_name.clone();
                                entry.progress = progress;
                                Some(changed)
                            },
                        );
                        let Some(stage_changed) = stage_changed else {
                            // The lane was cancelled/timed out and its inflight entry removed;
                            // ignore late callbacks so progress cannot resurrect.
                            return;
                        };
                        if progress_is_local {
                            let collection_changed = progress_state.collection.set_progress(
                                &progress_source,
                                Some(stage_name),
                                Some(progress),
                            );
                            let publish_due = last_collection_publish
                                .is_none_or(|at| at.elapsed() >= Duration::from_millis(750));
                            if collection_changed && publish_due {
                                publish_collection_track_delta(
                                    &progress_state,
                                    std::slice::from_ref(&progress_source),
                                );
                                last_collection_publish = Some(Instant::now());
                            }
                        }
                        if stage_changed {
                            emit_track_insights(&progress_state);
                        }
                    };
                let partial_state = block_state.clone();
                let partial_key = task_key;
                let partial_provider = task_provider;
                let partial_source = task_source;
                let mut on_partial = move |data: &TrackAnalysisData| {
                    store_analysis_record_memory(&partial_state, &partial_key, data);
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
                let cache_sidecar = use_cache_sidecar.then_some(store_sidecar.as_path());
                let outcome = analyze_collection_source(
                    &mut engine,
                    &source,
                    cache_sidecar,
                    &task_title,
                    None,
                    Some(block_cancel.as_ref()),
                    Some(progress_callback),
                    Some(partial_callback),
                    false,
                    write_primary_sidecar,
                );
                if let Ok(outcome) = &outcome
                    && let Some(db) = block_state.db.get()
                    && let Some(waveform) = outcome.waveform.as_ref()
                    && waveform.duration_secs.is_finite()
                    && waveform.duration_secs > 0.0
                    && let Some(file_size) = waveform_file_size
                {
                    let _ = db.store_waveform(
                        &wave_provider,
                        &wave_source,
                        file_size,
                        &waveform.peaks,
                        waveform.duration_secs,
                    );
                }
                outcome.map(|outcome| outcome.data)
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
        let join = run_low_priority_task("party-analysis-metadata", move || {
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

fn is_cancelled_analysis_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    message == party_analysis::ANALYSIS_CANCELLED_ERROR
        || lower.contains("cancelled")
        || lower.contains("canceled")
}

/// Maps raw internal analysis failures to short, user-friendly strings for track insights.
fn clean_analysis_error(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if is_cancelled_analysis_error(message) {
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
            if provider == "local" {
                let _ = state.collection.finish_job(source_id, Ok(data.clone()));
                publish_collection_track_delta(state, &[source_id.to_owned()]);
            } else {
                publish_cached_track_delta(state, provider, source_id);
            }
            apply_analysis_features(state, provider, source_id, &data);
            notify_auto_fill_analysis_updated(state, provider, source_id);
        }
        Err(error) => {
            if is_cancelled_analysis_error(&error) {
                // An obsolete/cancelled job must stay retryable: do not mark it done, failed or
                // keep the partial DSP record as if the track had been analyzed.
                if let Ok(mut done) = state.analysis_local_done.lock() {
                    done.remove(key);
                }
                if let Ok(mut errors) = state.analysis_errors.lock() {
                    errors.remove(key);
                }
                if let Ok(mut retry) = state.analysis_retry.lock() {
                    retry.remove(key);
                }
                if let Ok(mut records) = state.analysis_records.lock() {
                    records.remove(key);
                }
                if provider == "local" {
                    state.collection.reset_cancelled_foreground(source_id);
                    publish_collection_track_delta(state, &[source_id.to_owned()]);
                } else {
                    publish_cached_track_delta(state, provider, source_id);
                }
            } else {
                eprintln!("local analysis failed for {key}: {error}");
                let clean = clean_analysis_error(&error);
                if provider == "local" {
                    if let Err(finish_error) =
                        state.collection.finish_job(source_id, Err(clean.clone()))
                    {
                        eprintln!(
                            "collection analysis failure persist failed for {key}: {finish_error}"
                        );
                    }
                } else if let Ok(mut done) = state.analysis_local_done.lock() {
                    done.insert(key.to_owned());
                }
                if let Ok(mut errors) = state.analysis_errors.lock() {
                    errors.insert(key.to_owned(), clean.clone());
                }
                if clean != ANALYSIS_TIMED_OUT_ERROR
                    && let Ok(mut retry) = state.analysis_retry.lock()
                {
                    retry.remove(key);
                }
                if provider == "local" {
                    publish_collection_track_delta(state, &[source_id.to_owned()]);
                } else {
                    publish_cached_track_delta(state, provider, source_id);
                }
            }
        }
    }
    emit_track_insights(state);
}

fn spawn_model_warmup(state: AppState) {
    let power_state = state.power.refresh_if_due();
    let pause_on_battery = state
        .settings
        .lock()
        .map(|settings| settings.pause_analysis_on_battery)
        .unwrap_or(true);
    if playback_is_active(&state)
        || power::should_pause_background_analysis(&power_state, pause_on_battery)
    {
        // Warmup is optional and deferred to the first foreground analysis under playback or
        // battery/power-saver conditions.
        return;
    }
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
        let join = run_low_priority_task("party-analysis-warmup", move || {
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

#[allow(clippy::too_many_arguments)]
fn analyze_collection_source(
    engine: &mut AnalysisEngine,
    source: &LocalSource,
    cache_sidecar: Option<&Path>,
    title: &str,
    artist: Option<&str>,
    cancel: Option<&AtomicBool>,
    progress: Option<&mut dyn FnMut(AnalysisStage)>,
    partial: Option<&mut dyn FnMut(&TrackAnalysisData)>,
    force: bool,
    write_primary_sidecar: bool,
) -> Result<party_analysis::AnalysisOutcome, String> {
    match source {
        LocalSource::Path(path) => engine.analyze_file_with_options_and_waveform(
            path,
            cache_sidecar,
            title,
            artist,
            cancel,
            progress,
            partial,
            force,
            write_primary_sidecar,
        ),
        LocalSource::Tree {
            tree_uri,
            document_id,
            file_name,
            file_size,
        } => {
            #[cfg(target_os = "android")]
            {
                let input = android_saf::analysis_input(
                    tree_uri.clone(),
                    document_id.clone(),
                    file_name,
                    *file_size,
                )?;
                engine.analyze_reader_with_options_and_waveform(
                    &input,
                    cache_sidecar,
                    title,
                    artist,
                    cancel,
                    progress,
                    partial,
                    force,
                    false,
                )
            }
            #[cfg(not(target_os = "android"))]
            {
                let _ = (
                    tree_uri,
                    document_id,
                    file_name,
                    file_size,
                    cache_sidecar,
                    title,
                    artist,
                    cancel,
                    progress,
                    partial,
                    force,
                    write_primary_sidecar,
                );
                Err("Android SAF analysis is only available on Android.".to_owned())
            }
        }
    }
}

fn is_saf_access_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("revoked")
        || lower.contains("permission")
        || lower.contains("securityexception")
        || lower.contains("lost access")
}

#[allow(dead_code)]
fn start_collection_analysis_lane(state: &AppState, lane_index: usize, job: CollectionJob) -> bool {
    let Ok(heavy_permit) = state.heavy_cpu.clone().try_acquire_owned() else {
        state.collection.requeue_job(job);
        return false;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    if !try_begin_analysis_lane(
        state,
        lane_index,
        None,
        ANALYSIS_JOB_TIMEOUT,
        Arc::clone(&cancel),
    ) {
        state.collection.requeue_job(job);
        return false;
    }
    let lane_engine = {
        let lanes = lock_analysis_lanes(state);
        lanes.get(lane_index).map(|lane| Arc::clone(&lane.engine))
    };
    let Some(lane_engine) = lane_engine else {
        let _ = finish_analysis_lane(state, lane_index, &cancel);
        state.collection.requeue_job(job);
        return false;
    };
    let task_state = state.clone();
    let worker_cancel = Arc::clone(&cancel);
    tauri::async_runtime::spawn(async move {
        let CollectionJob {
            source_id,
            source,
            title,
            artist,
            force,
            store_sidecar,
            priority,
            attempts,
        } = job;
        let finish_source = source_id.clone();
        let store_source = finish_source.clone();
        let waveform_file_size = match &source {
            LocalSource::Path(path) => fs::metadata(path).ok().map(|metadata| metadata.len()),
            LocalSource::Tree { file_size, .. } => *file_size,
        };
        let requeue_template = CollectionJob {
            source_id: source_id.clone(),
            source: source.clone(),
            title: title.clone(),
            artist: artist.clone(),
            force,
            store_sidecar: store_sidecar.clone(),
            priority,
            attempts,
        };
        let block_state = task_state.clone();
        let block_cancel = Arc::clone(&worker_cancel);
        let join = run_low_priority_task("party-collection-analysis", move || {
            let _heavy_permit = heavy_permit;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let reccobeats_enabled = block_state
                    .settings
                    .lock()
                    .map(|settings| settings.reccobeats_enabled)
                    .unwrap_or(true);
                let progress_state = block_state.clone();
                let progress_source = source_id.clone();
                let mut on_progress = move |stage: AnalysisStage| {
                    let stage_name = stage.as_str().to_owned();
                    let progress = stage.progress().clamp(0.0, 1.0);
                    if progress_state.collection.set_progress(
                        &progress_source,
                        Some(stage_name),
                        Some(progress),
                    ) {
                        publish_collection_track_delta(
                            &progress_state,
                            std::slice::from_ref(&progress_source),
                        );
                    }
                };
                let progress_callback: &mut dyn FnMut(AnalysisStage) = &mut on_progress;
                let mut engine = lock_analysis_engine(&lane_engine);
                engine.set_reccobeats_enabled(reccobeats_enabled);
                let cache_sidecar = block_state
                    .db
                    .get()
                    .is_none()
                    .then_some(store_sidecar.as_path());
                let outcome = analyze_collection_source(
                    &mut engine,
                    &source,
                    cache_sidecar,
                    &title,
                    artist.as_deref(),
                    Some(block_cancel.as_ref()),
                    Some(progress_callback),
                    None,
                    force,
                    false,
                );
                if let Ok(outcome) = &outcome
                    && let Some(db) = block_state.db.get()
                    && let Some(waveform) = outcome.waveform.as_ref()
                    && waveform.duration_secs.is_finite()
                    && waveform.duration_secs > 0.0
                    && let Some(file_size) = waveform_file_size
                {
                    let _ = db.store_waveform(
                        "local",
                        &store_source,
                        file_size,
                        &waveform.peaks,
                        waveform.duration_secs,
                    );
                }
                outcome.map(|outcome| outcome.data)
            }));
            match outcome {
                Ok(result) => result,
                Err(_) => Err("collection analysis panicked".to_owned()),
            }
        });
        let joined = join.await;
        let timed_out = finish_analysis_lane(&task_state, lane_index, &worker_cancel);
        let (result, timed_out_flag): (Result<TrackAnalysisData, String>, bool) = match joined {
            Ok(_) if timed_out => (Err(ANALYSIS_TIMED_OUT_ERROR.to_owned()), true),
            Ok(result) => (result, false),
            Err(error) => (
                Err(format!("collection analysis task failed: {error}")),
                false,
            ),
        };
        if let Err(error) = &result {
            let cancelled = is_cancelled_analysis_error(error);
            if cancelled || error.as_str() == ANALYSIS_TIMED_OUT_ERROR {
                if let Ok(mut monitor) = task_state.monitor.lock() {
                    monitor.background_cooldown_until = Some(
                        std::time::Instant::now() + party_analysis::background_analysis_cooldown(),
                    );
                }
                if cancelled {
                    task_state.collection.requeue_job(requeue_template.clone());
                    publish_collection_track_delta(
                        &task_state,
                        std::slice::from_ref(&finish_source),
                    );
                    task_state.analysis_notify.notify_one();
                    return;
                }
                if timed_out_flag && attempts <= 1 {
                    let mut retry_job = requeue_template;
                    retry_job.attempts = attempts;
                    task_state.collection.requeue_job(retry_job);
                    publish_collection_track_delta(
                        &task_state,
                        std::slice::from_ref(&finish_source),
                    );
                    task_state.analysis_notify.notify_one();
                    return;
                }
            }
        }
        if let Ok(data) = &result {
            let key = track_key("local", &finish_source);
            store_analysis_record(&task_state, &key, data);
            if let Ok(mut done) = task_state.analysis_local_done.lock() {
                done.insert(key.clone());
            }
            if let Ok(mut attempted) = task_state.analysis_meta_attempted.lock() {
                attempted.insert(key.clone());
            }
            apply_analysis_features(&task_state, "local", &finish_source, data);
            emit_track_insights(&task_state);
        } else if let Err(error) = &result {
            eprintln!(
                "collection analysis failed for local:{finish_source}: {}",
                truncate_error_detail(error, ERROR_DETAIL_MAX_CHARS)
            );
        }
        let analysis_succeeded = result.is_ok();
        let access_error = result
            .as_ref()
            .err()
            .filter(|error| is_saf_access_error(error))
            .cloned();
        if let Err(error) = task_state.collection.finish_job(&finish_source, result) {
            eprintln!(
                "collection analysis persist failed for local:{finish_source}: {}",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
            );
        }
        if access_error.is_some()
            && task_state
                .collection
                .mark_tree_source_unavailable(&finish_source)
                .unwrap_or(false)
        {
            task_state.emit_notice(
                "warning",
                "Folder access was revoked. Pick the folder again to re-authorize it.",
            );
        }
        if analysis_succeeded {
            notify_auto_fill_analysis_updated(&task_state, "local", &finish_source);
        }
        if let Ok(mut monitor) = task_state.monitor.lock() {
            monitor.background_cooldown_until =
                Some(std::time::Instant::now() + party_analysis::background_analysis_cooldown());
        }
        publish_collection_track_delta(&task_state, std::slice::from_ref(&finish_source));
        task_state.analysis_notify.notify_one();
    });
    true
}

fn foreground_analysis_pending(state: &AppState, candidates: &[AnalysisCandidate]) -> bool {
    if candidates.is_empty() {
        return false;
    }
    let running = analysis_running_keys(state);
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
    for candidate in candidates {
        let key = track_key(&candidate.provider, &candidate.source_id);
        if running.contains(&key) || inflight_keys.contains(&key) || errors.contains_key(&key) {
            continue;
        }
        if foreground_local_source(state, &candidate.provider, &candidate.source_id).is_some() {
            let done = if candidate.provider == "local" {
                local_analysis_ready(state, &key, &candidate.source_id)
            } else {
                local_done.contains(&key)
            };
            if !done {
                return true;
            }
        } else if !meta_attempted.contains(&key) {
            return true;
        }
    }
    false
}

async fn analysis_loop(state: AppState) {
    loop {
        let _ =
            tokio::time::timeout(ANALYSIS_LOOP_INTERVAL, state.analysis_notify.notified()).await;
        // Persisted sidecars/DB rows are applied immediately into features without a lane.
        let _ = preload_cached_analyses(&state);
        let runtime_is_active = runtime_active(&state);
        let power_state = state.power.refresh_if_due();
        let pause_on_battery = state
            .settings
            .lock()
            .map(|settings| settings.pause_analysis_on_battery)
            .unwrap_or(true);
        let analysis_power = party_analysis::PowerState {
            on_battery: power_state.on_battery,
            charging: power_state.charging,
            low_battery: power_state.low_battery,
            power_saver: power_state.power_saver,
        };
        let playback_active = playback_is_active(&state);
        let Ok(snapshot) = current_party_snapshot(&state) else {
            continue;
        };
        let candidates = if runtime_is_active {
            analysis_candidate_order(&snapshot)
        } else {
            Vec::new()
        };
        let candidate_keys: HashSet<String> = candidates
            .iter()
            .map(|candidate| track_key(&candidate.provider, &candidate.source_id))
            .collect();
        if let Ok(mut errors) = state.analysis_errors.lock() {
            errors.retain(|key, _| !key.starts_with("local:") || candidate_keys.contains(key));
        }
        if let Ok(mut retry) = state.analysis_retry.lock() {
            retry.retain(|key, _| !key.starts_with("local:") || candidate_keys.contains(key));
        }
        let mut changed = false;
        if runtime_is_active {
            let now = std::time::Instant::now();
            changed = check_analysis_lanes(&state, &candidate_keys, now);
            if apply_due_analysis_retries(&state, &candidate_keys, now) {
                changed = true;
            }
        }
        let foreground_pending = foreground_analysis_pending(&state, &candidates);
        if party_analysis::should_cancel_background_analysis(
            playback_active,
            foreground_pending,
            analysis_power,
            pause_on_battery,
        ) {
            // Cooperative yield: only background lanes (key None) are cancelled; foreground
            // queue/current analysis keeps its bounded share of CPU.
            let lanes = lock_analysis_lanes(&state);
            for lane in lanes.iter() {
                if lane.worker.busy
                    && lane.worker.key.is_none()
                    && let Some(cancel) = lane.worker.cancel.as_ref()
                {
                    cancel.store(true, Ordering::SeqCst);
                }
            }
        }
        if changed {
            emit_track_insights(&state);
        }
        let lane_count = lock_analysis_lanes(&state).len();
        // One local analysis job at a time keeps CPU pressure bounded; its ONNX pool is
        // separately capped to at most two low-priority worker threads.
        for lane_index in 0..lane_count {
            let active_lanes = lock_analysis_lanes(&state)
                .iter()
                .filter(|lane| lane.worker.busy)
                .count();
            if active_lanes >= 1 {
                break;
            }
            let lane_free = lock_analysis_lanes(&state)
                .get(lane_index)
                .is_some_and(|lane| !lane.worker.busy);
            if !lane_free {
                continue;
            }
            if runtime_is_active {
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
                        || errors.contains_key(&key)
                    {
                        continue;
                    }
                    if candidate.provider == "local" {
                        if local_analysis_ready(&state, &key, &candidate.source_id) {
                            continue;
                        }
                    } else if local_done.contains(&key) {
                        continue;
                    }
                    if let Some(source) =
                        foreground_local_source(&state, &candidate.provider, &candidate.source_id)
                    {
                        picked_local = Some((candidate.clone(), source));
                        break;
                    }
                }
                if let Some((candidate, source)) = picked_local {
                    if !start_local_analysis_lane(&state, lane_index, &candidate, source) {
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
                    if foreground_local_source(&state, &candidate.provider, &candidate.source_id)
                        .is_some()
                    {
                        continue;
                    }
                    picked_metadata = Some(candidate.clone());
                    break;
                }
                if let Some(candidate) = picked_metadata {
                    if !start_metadata_analysis_lane(&state, lane_index, &candidate) {
                        break;
                    }
                    continue;
                }
            }
            // Spec 034: no library-wide background DJ analysis. Residual legacy jobs are
            // surfaced in the activity bar and cleared via the explicit Stop action; only
            // the bounded current + lookahead window above may start heavy analysis.
            break;
        }
    }
}

async fn metadata_loop(state: AppState) {
    let mut workers: Vec<std::sync::mpsc::Sender<MetadataProbeJob>> =
        Vec::with_capacity(METADATA_WORKER_COUNT);
    for index in 0..METADATA_WORKER_COUNT {
        match spawn_metadata_worker(index) {
            Ok(sender) => workers.push(sender),
            Err(error) => eprintln!("{error}"),
        }
    }
    if workers.is_empty() {
        eprintln!("no metadata workers available; tag probing disabled");
        return;
    }
    let mut last_progress: Option<Instant> = None;
    let mut dirty = false;
    loop {
        let manual_paused = state.metadata_paused.load(Ordering::SeqCst);
        let power_state = state.power.refresh_if_due();
        let pause_on_battery = state
            .settings
            .lock()
            .map(|settings| settings.pause_analysis_on_battery)
            .unwrap_or(true);
        let power_paused = power::should_pause_background_analysis(&power_state, pause_on_battery);
        if manual_paused || power_paused {
            if dirty {
                let _ = publish_collection_summary(&state);
                dirty = false;
                last_progress = None;
            }
            let wait = if manual_paused {
                Duration::from_secs(5)
            } else {
                Duration::from_secs(1)
            };
            let _ = tokio::time::timeout(wait, state.metadata_notify.notified()).await;
            continue;
        }
        let jobs = state.collection.claim_metadata_batch(METADATA_BATCH_SIZE);
        if jobs.is_empty() {
            if dirty {
                // Final authoritative snapshot once the whole queue is drained.
                let _ = publish_collection_snapshot(&state);
                dirty = false;
                last_progress = None;
            }
            let wait = if state.collection.has_metadata_work() {
                Duration::from_millis(750)
            } else {
                Duration::from_secs(5)
            };
            let _ = tokio::time::timeout(wait, state.metadata_notify.notified()).await;
            continue;
        }
        let mut updates = Vec::with_capacity(METADATA_BATCH_SIZE);
        let mut release_ids = Vec::new();
        // Only one probe per worker is in flight per wave. If a file hangs, its worker
        // times out, is replaced, and the track receives the filename fallback so the
        // queue never stalls behind a single pathological file.
        for wave in jobs.chunks(workers.len()) {
            let mut replies = Vec::with_capacity(wave.len());
            for (offset, (source_id, source)) in wave.iter().enumerate() {
                let worker_index = offset % workers.len();
                let (reply_sender, reply_receiver) = tokio::sync::oneshot::channel();
                match workers[worker_index].send((source.clone(), reply_sender)) {
                    Ok(()) => replies.push((source_id.clone(), worker_index, reply_receiver)),
                    Err(_) => {
                        eprintln!("metadata worker unavailable for {source_id}");
                        release_ids.push(source_id.clone());
                        if let Ok(replacement) = spawn_metadata_worker(worker_index) {
                            workers[worker_index] = replacement;
                        }
                    }
                }
            }
            for (source_id, worker_index, reply_receiver) in replies {
                match tokio::time::timeout(METADATA_PROBE_TIMEOUT, reply_receiver).await {
                    Ok(Ok(update)) => updates.push((source_id, update)),
                    Ok(Err(error)) => {
                        eprintln!("metadata probe task failed for {source_id}: {error}");
                        release_ids.push(source_id);
                        if let Ok(replacement) = spawn_metadata_worker(worker_index) {
                            workers[worker_index] = replacement;
                        }
                    }
                    Err(_) => {
                        eprintln!(
                            "metadata probe timed out for {source_id}; keeping filename fallback"
                        );
                        updates.push((source_id, collection::MetadataUpdate::default()));
                        if let Ok(replacement) = spawn_metadata_worker(worker_index) {
                            workers[worker_index] = replacement;
                        }
                    }
                }
            }
        }
        if !release_ids.is_empty() {
            state.collection.release_metadata_inflight(&release_ids);
        }
        let updated_ids = state.collection.apply_metadata_batch(updates);
        if !updated_ids.is_empty() {
            dirty = true;
            let _ = publish_collection_metadata_delta(&state, &updated_ids);
            let progress_due =
                last_progress.is_none_or(|at| at.elapsed() >= Duration::from_millis(300));
            if progress_due {
                let _ = publish_collection_summary(&state);
                last_progress = Some(Instant::now());
            }
        }
    }
}

fn refined_record_cue(
    record: &TrackAnalysisData,
    existing: Option<f64>,
    refined: Option<f64>,
) -> Option<f64> {
    let duration = record.duration_secs;
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let value =
        refined.filter(|secs| secs.is_finite() && *secs > 0.0 && *secs <= duration + 1.0e-6)?;
    let existing_valid =
        existing.filter(|secs| secs.is_finite() && *secs > 0.0 && *secs <= duration + 1.0e-6);
    let was_refined = existing_valid.is_none_or(|previous| (previous - value).abs() > 1.0e-6);
    if was_refined {
        // Same pure logic as a fresh analysis pass: curve-refined timestamps are snapped to
        // the downbeat grid when one exists and are otherwise unresolvable.
        if record.downbeats.is_empty() {
            return None;
        }
        let snapped = party_analysis::dsp::snap_to_grid(value, &record.downbeats);
        (snapped.is_finite() && snapped > 0.0 && snapped <= duration + 1.0e-6).then_some(snapped)
    } else {
        // Persisted cue timestamps stay canonical; quantization is checked for confidence.
        Some(value)
    }
}

fn record_cue_confidence(record: &TrackAnalysisData, grid_present: bool, time_secs: f64) -> f64 {
    if !grid_present || record.downbeats.len() < 2 {
        return 0.4;
    }
    let quantized = record.downbeats.iter().any(|downbeat| {
        let downbeat = f64::from(*downbeat);
        downbeat.is_finite()
            && (downbeat - time_secs).abs() <= CUE_QUANTIZATION_TOLERANCE_SECS + 1.0e-9
    });
    if !quantized {
        return 0.4;
    }
    let sanitize = |value: f32| {
        if value.is_finite() {
            f64::from(value).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let grid_confidence = sanitize(record.bpm_confidence);
    let analysis_confidence = sanitize(record.confidence);
    let evidence = if analysis_confidence > 0.0 {
        grid_confidence.min(analysis_confidence)
    } else {
        grid_confidence
    };
    (0.5 + 0.5 * evidence).clamp(0.0, 1.0)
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
    let grid_present = grid.is_some();
    let (refined_intro, refined_outro) = party_analysis::dsp::refine_cue_secs(
        &record.energy_curve,
        record.duration_secs,
        record.intro_cue_secs,
        record.outro_cue_secs,
    );
    let intro_secs = refined_record_cue(record, record.intro_cue_secs, refined_intro);
    let outro_secs = refined_record_cue(record, record.outro_cue_secs, refined_outro);
    let intro_cue = intro_secs.map(|time_secs| CuePoint {
        time_secs,
        confidence: record_cue_confidence(record, grid_present, time_secs),
    });
    let outro_cue = outro_secs.map(|time_secs| CuePoint {
        time_secs,
        confidence: record_cue_confidence(record, grid_present, time_secs),
    });
    TrackAnalysis {
        duration_secs: record.duration_secs,
        grid,
        intro_cue,
        outro_cue,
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
    let incoming = analysis_record_to_track(&record);
    let (_, settings) = auto_dj_settings_for(state);
    AutoDjDirector::intro_cut_secs(&incoming, &settings)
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
    let (profile, mix_mode) = state
        .settings
        .lock()
        .map(|settings| (settings.auto_dj_profile, settings.mix_mode))
        .unwrap_or_default();
    // Smart-only cut limits, outro-aware selection and the minimum-play guard are resolved by
    // the pure Director from the profile; Smooth and Off keep the legacy defaults unchanged.
    let settings = AutoDjSettings {
        profile,
        mix_mode,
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
    let position_secs = state
        .audio
        .status()
        .position_secs
        .filter(|value| value.is_finite() && *value >= 0.0);
    let plan = AutoDjDirector::plan_with_options_at_position(
        &outgoing,
        &incoming,
        &auto_settings,
        override_for_next,
        position_secs,
    );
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
    let position_secs = state
        .audio
        .status()
        .position_secs
        .filter(|value| value.is_finite() && *value >= 0.0);
    compute_auto_dj_plan_at_position(state, playback, snapshot, position_secs)
}

fn compute_auto_dj_plan_at_position(
    state: &AppState,
    playback: &PlaybackView,
    snapshot: &PartySnapshot,
    position_secs: Option<f64>,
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
    let plan = AutoDjDirector::plan_with_options_at_position(
        &outgoing,
        &incoming,
        &auto_settings,
        forced_style,
        position_secs,
    );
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
/// A mix whose start or end has already passed is never attached mid-transition or late.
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
    if outgoing_start_secs > outgoing_end_secs + 1.0e-6 {
        return MixAttachDecision::Wait;
    }
    if position >= outgoing_end_secs - MIX_ATTACH_END_MARGIN_SECS {
        return MixAttachDecision::WindowPassed;
    }
    if position >= outgoing_start_secs - MIX_ATTACH_START_MARGIN_SECS {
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
    #[allow(clippy::large_enum_variant)]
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
                                            next.provider != "local",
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
                    let position = state
                        .audio
                        .status()
                        .position_secs
                        .filter(|value| value.is_finite() && *value >= 0.0);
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
                            let position = position.unwrap_or(0.0);
                            match mix_attach_decision(
                                position,
                                plan.decision.outgoing_start_secs,
                                plan.decision.outgoing_end_secs,
                            ) {
                                MixAttachDecision::Wait => {
                                    // Keep the planned mix stored for the UI until lead time.
                                }
                                MixAttachDecision::WindowPassed => {
                                    // Never attach a passed or mid-transition window: replan from
                                    // the current position (next valid downbeat or safe fade).
                                    match compute_auto_dj_plan_at_position(
                                        &state,
                                        &playback,
                                        &snapshot,
                                        Some(position),
                                    ) {
                                        Some(mut recomputed)
                                            if matches!(
                                                mix_attach_decision(
                                                    position,
                                                    recomputed.decision.outgoing_start_secs,
                                                    recomputed.decision.outgoing_end_secs,
                                                ),
                                                MixAttachDecision::WindowPassed
                                            ) =>
                                        {
                                            recomputed.failed = true;
                                            recomputed.failure_reason =
                                                Some(MIX_WINDOW_PASSED_REASON.to_owned());
                                            store_auto_dj_plan(
                                                &state,
                                                playback.playback_id.as_str(),
                                                recomputed,
                                            );
                                        }
                                        Some(recomputed) => {
                                            store_auto_dj_plan(
                                                &state,
                                                playback.playback_id.as_str(),
                                                recomputed,
                                            );
                                        }
                                        None => {
                                            plan.failed = true;
                                            plan.failure_reason =
                                                Some(MIX_WINDOW_PASSED_REASON.to_owned());
                                            store_auto_dj_plan(
                                                &state,
                                                playback.playback_id.as_str(),
                                                plan,
                                            );
                                        }
                                    }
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
            observe_auto_fill_state(&state, &snapshot);
            if runtime_active(&state) {
                handle_queue_state(&state, &snapshot);
            }
            if should_emit {
                state.emit_event("party://state", &snapshot);
                persist_party_session(&state);
            }
            notify_analysis_candidates_changed(&state, &snapshot);
        }
        let _ = state.power.refresh_if_due();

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

        let metadata_pending = state.collection.has_metadata_work();
        let scan_active = state.collection.has_active_scan();
        let collection_revision = state.collection.revision();
        let scan_collection = !metadata_pending
            && !scan_active
            && state.monitor.lock().ok().is_none_or(|monitor| {
                monitor.last_collection_revision != Some(collection_revision)
                    || monitor
                        .last_collection_scan
                        .is_none_or(|at| at.elapsed() >= Duration::from_secs(60))
            });
        if scan_collection {
            let snapshot = build_collection_snapshot(&state);
            let changed_collection = match state.monitor.lock() {
                Ok(mut monitor) => {
                    monitor.last_collection_scan = Some(std::time::Instant::now());
                    monitor.last_collection_revision = Some(snapshot.revision);
                    if monitor.last_collection.as_ref() != Some(&snapshot) {
                        monitor.last_collection = Some(snapshot.clone());
                        true
                    } else {
                        false
                    }
                }
                Err(_) => false,
            };
            if changed_collection {
                sync_collection_track_metadata(&state, &snapshot);
                state.emit_event("party://collection", &snapshot);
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

/// Dedicated debounce/flush path for rapid history, likes and notification writes (FR-010).
async fn db_flush_loop(state: AppState) {
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Some(db) = state.db.get()
            && let Err(error) = db.flush_pending_if_due()
        {
            eprintln!(
                "database batch flush failed: {}",
                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
            );
        }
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
fn get_collection(state: State<'_, AppState>) -> CollectionSnapshotDto {
    build_collection_snapshot(&state)
}

fn sort_collection_items(items: &mut [CollectionTrackDto], sort: &str) {
    match sort {
        "artist" => items.sort_by(|left, right| {
            left.artist
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&right.artist.as_deref().unwrap_or("").to_lowercase())
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "album" => items.sort_by(|left, right| {
            left.album
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&right.album.as_deref().unwrap_or("").to_lowercase())
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "duration" => items.sort_by(|left, right| {
            left.duration_secs
                .unwrap_or(0.0)
                .partial_cmp(&right.duration_secs.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "bpm" => items.sort_by(|left, right| {
            left.bpm
                .unwrap_or(0.0)
                .partial_cmp(&right.bpm.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "year" => items.sort_by(|left, right| {
            left.year
                .unwrap_or(0)
                .cmp(&right.year.unwrap_or(0))
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "recent" => items.sort_by(|left, right| {
            right
                .added_at_secs
                .unwrap_or(0)
                .cmp(&left.added_at_secs.unwrap_or(0))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        "likes" => items.sort_by(|left, right| {
            right
                .like_count
                .cmp(&left.like_count)
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
        _ => items.sort_by(|left, right| {
            left.title
                .to_lowercase()
                .cmp(&right.title.to_lowercase())
                .then_with(|| left.source_id.cmp(&right.source_id))
        }),
    }
}

fn query_collection_inner(
    state: &AppState,
    query: &CollectionQueryDto,
) -> Result<CollectionPageDto, String> {
    let origin = query.origin.trim().to_ascii_lowercase();
    let origin = if origin.is_empty() {
        "all".to_owned()
    } else {
        origin
    };
    if !matches!(origin.as_str(), "all" | "folder" | "cache") {
        return Err("collection origin must be all, folder or cache".to_owned());
    }
    let sort = query.sort.trim().to_ascii_lowercase();
    let sort = if sort.is_empty() {
        "title".to_owned()
    } else {
        sort
    };
    if !matches!(
        sort.as_str(),
        "title" | "artist" | "album" | "duration" | "bpm" | "year" | "recent" | "likes"
    ) {
        return Err(
            "collection sort must be title, artist, album, duration, bpm, year, recent or likes"
                .to_owned(),
        );
    }
    let limit = query.limit.clamp(1, 500);
    let offset = query.offset;
    let mut normalized = query.clone();
    normalized.origin = origin.clone();
    normalized.sort = sort.clone();
    normalized.limit = limit;
    normalized.offset = offset;
    let revision = state.collection.revision();
    let (items, total) = match origin.as_str() {
        "folder" => state.collection.query_folder(&normalized)?,
        "cache" => {
            let tracks = cached_collection_query(state, &normalized)?;
            let total = tracks.len();
            let start = (offset as usize).min(total);
            let end = (start + limit as usize).min(total);
            (tracks[start..end].to_vec(), total)
        }
        _ => {
            let mut cached = cached_collection_query(state, &normalized)?;
            let cached_count = cached.len();
            let folder_start = (offset as usize).saturating_sub(cached_count);
            let folder_limit = ((limit as usize) + cached_count).min(500);
            let mut folder_query = normalized.clone();
            folder_query.offset = u32::try_from(folder_start).unwrap_or(u32::MAX);
            folder_query.limit = u32::try_from(folder_limit).unwrap_or(limit);
            let (folder_items, folder_total) = state.collection.query_folder(&folder_query)?;
            let total = folder_total + cached_count;
            let mut combined = folder_items;
            combined.append(&mut cached);
            sort_collection_items(&mut combined, &sort);
            let window_start = (offset as usize).saturating_sub(folder_start);
            let end = (window_start + limit as usize).min(combined.len());
            let items = if window_start >= combined.len() {
                Vec::new()
            } else {
                combined[window_start..end].to_vec()
            };
            (items, total)
        }
    };
    let has_more = (offset as usize + items.len()) < total && !items.is_empty();
    let next_offset = if has_more {
        Some(offset.saturating_add(items.len() as u32))
    } else {
        None
    };
    Ok(CollectionPageDto {
        items,
        total,
        revision,
        limit,
        offset,
        has_more,
        next_offset,
    })
}

#[tauri::command]
fn query_collection(
    state: State<'_, AppState>,
    query: CollectionQueryDto,
) -> Result<CollectionPageDto, String> {
    query_collection_inner(&state, &query)
}

#[derive(Clone, Debug, Serialize)]
struct ToggleTrackLikeDto {
    liked: bool,
    like_count: u32,
    host_liked: bool,
    snapshot: PartySnapshot,
}

#[tauri::command]
fn toggle_track_like(
    state: State<'_, AppState>,
    provider: String,
    source_id: String,
) -> Result<ToggleTrackLikeDto, String> {
    let state = state.inner();
    let provider = provider.trim().to_ascii_lowercase();
    let source_id = source_id.trim().to_owned();
    if provider.is_empty()
        || source_id.is_empty()
        || provider.chars().count() > 32
        || source_id.chars().count() > 256
        || source_id.chars().any(char::is_control)
    {
        return Err("invalid track identifier".to_owned());
    }
    let known_track = if provider == "local" {
        state.collection.track_info(&source_id).is_some()
    } else {
        cached_audio_path(state, &provider, &source_id).is_some()
            || state
                .likes
                .lock()
                .map(|likes| likes.contains_key(&track_key(&provider, &source_id)))
                .unwrap_or(false)
            || state
                .history
                .lock()
                .map(|history| {
                    history
                        .iter()
                        .any(|entry| entry.provider == provider && entry.source_id == source_id)
                })
                .unwrap_or(false)
    };
    if !known_track {
        return Err("This track is not available in your library.".to_owned());
    }
    let host = state.host_participant.clone();
    let (host_liked, snapshot, like_count) = {
        let mut party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned.".to_owned())?;
        let host_liked = party
            .toggle_track_like(&host, &provider, &source_id)
            .map_err(|error| error.to_string())?;
        let snapshot = party.snapshot();
        let like_count = party.like_count(&provider, &source_id);
        (host_liked, snapshot, like_count)
    };
    let _ = sync_likes_state(state);
    let history = sync_history_state(state);
    publish_history_if_changed(state, &history);
    state.publish_snapshot(&snapshot);
    Ok(ToggleTrackLikeDto {
        liked: like_count > 0,
        like_count,
        host_liked,
        snapshot,
    })
}

fn enqueue_collection_paths(
    state: &AppState,
    paths: Vec<String>,
) -> (CollectionSnapshotDto, Vec<String>) {
    let mut failures = Vec::new();
    for path in paths {
        let label = path.trim().to_owned();
        match state.collection.register_path_folder(&path) {
            Ok(folder_id) => {
                enqueue_collection_scan(state, CollectionScanRequest::Path { folder_id, path });
            }
            Err(error) => failures.push(format!("{label}: {error}")),
        }
    }
    let snapshot = publish_collection_snapshot(state);
    (snapshot, failures)
}

#[tauri::command]
async fn add_collection_folder(
    state: State<'_, AppState>,
    path: String,
) -> Result<CollectionSnapshotDto, String> {
    let state = state.inner().clone();
    let (snapshot, failures) = enqueue_collection_paths(&state, vec![path]);
    if let Some(error) = failures.into_iter().next() {
        return Err(error);
    }
    Ok(snapshot)
}

#[cfg(target_os = "android")]
fn reconcile_android_collection_permissions(state: &AppState) {
    let mut revoked = 0usize;
    for (folder_id, tree_uri) in state.collection.tree_folders() {
        match android_saf::has_tree_permission(&tree_uri) {
            Ok(false) => {
                if state
                    .collection
                    .set_tree_folder_available(&folder_id, false)
                    .unwrap_or(false)
                {
                    revoked += 1;
                }
            }
            Ok(true) => {}
            Err(error) => eprintln!("SAF permission check failed: {error}"),
        }
    }
    if revoked > 0 {
        state.emit_notice(
            "warning",
            format!(
                "Access to {revoked} music folder{} was revoked. Pick the folder again to re-authorize it.",
                if revoked == 1 { "" } else { "s" }
            ),
        );
    }
}

#[cfg(not(any(desktop, target_os = "android")))]
const FOLDER_PICKER_DESKTOP_ONLY_ERROR: &str =
    "Native folder picker is only available on desktop; enter a path manually.";

#[cfg(desktop)]
fn picked_folder_path_strings(paths: Vec<PathBuf>) -> Result<Vec<String>, String> {
    let paths: Vec<String> = paths
        .into_iter()
        .map(|path| path.to_string_lossy().trim().to_owned())
        .filter(|path| !path.is_empty())
        .collect();
    if paths.is_empty() {
        return Err("That folder can't be read directly. Enter its path manually.".to_owned());
    }
    Ok(paths)
}

#[tauri::command]
async fn pick_collection_folders(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<CollectionSnapshotDto, String> {
    #[cfg(desktop)]
    {
        let state = state.inner().clone();
        let app_handle = app.clone();
        let picked = tauri::async_runtime::spawn_blocking(move || {
            use tauri_plugin_dialog::DialogExt;
            app_handle
                .dialog()
                .file()
                .set_title("Add music folders")
                .blocking_pick_folders()
        })
        .await
        .map_err(|error| format!("folder picker task failed: {error}"))?;
        let Some(folders) = picked else {
            return Ok(build_collection_snapshot(&state));
        };
        let picked_paths = folders
            .into_iter()
            .filter_map(|folder| folder.into_path().ok())
            .collect::<Vec<_>>();
        let paths = picked_folder_path_strings(picked_paths)?;
        let (snapshot, failures) = enqueue_collection_paths(&state, paths);
        if !failures.is_empty() {
            state.emit_notice(
                "error",
                format!("Some folders couldn't be added: {}", failures.join("; ")),
            );
        }
        Ok(snapshot)
    }
    #[cfg(target_os = "android")]
    {
        let _ = app;
        let state = state.inner().clone();
        let picked = tauri::async_runtime::spawn_blocking(android_saf::pick_tree)
            .await
            .map_err(|error| format!("folder picker task failed: {error}"))??;
        let Some(picked) = picked else {
            return Ok(build_collection_snapshot(&state));
        };
        let folder_id = state
            .collection
            .register_tree_folder(&picked.tree_uri, &picked.display_name)?;
        enqueue_collection_scan(
            &state,
            CollectionScanRequest::Tree {
                folder_id,
                tree_uri: picked.tree_uri,
                display_name: picked.display_name,
            },
        );
        return Ok(publish_collection_snapshot(&state));
    }
    #[cfg(not(any(desktop, target_os = "android")))]
    {
        let _ = (&app, &state);
        Err(FOLDER_PICKER_DESKTOP_ONLY_ERROR.to_owned())
    }
}

#[tauri::command]
async fn rescan_collection_folder(
    state: State<'_, AppState>,
    folder_id: String,
) -> Result<CollectionSnapshotDto, String> {
    let state = state.inner().clone();
    let folder_id = folder_id.trim().to_owned();
    let (kind, value, name) = state
        .collection
        .folder_location(&folder_id)
        .ok_or_else(|| "Folder is not in the collection.".to_owned())?;
    // A rescan requested while this folder is already queued or running is a no-op.
    // Otherwise register_* would rewrite the folder state to `queued` while enqueue
    // rejects the duplicate request, leaving the folder orphaned as `Queued`.
    if collection_scan_is_active(&state, &folder_id) {
        return Ok(publish_collection_snapshot(&state));
    }
    if kind == "tree" {
        #[cfg(target_os = "android")]
        {
            let registered = state.collection.register_tree_folder(&value, &name)?;
            enqueue_collection_scan(
                &state,
                CollectionScanRequest::Tree {
                    folder_id: registered,
                    tree_uri: value,
                    display_name: name,
                },
            );
            return Ok(publish_collection_snapshot(&state));
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = (value, name);
            return Err("SAF folders are only available on Android.".to_owned());
        }
    }
    let registered = state.collection.register_path_folder(&value)?;
    enqueue_collection_scan(
        &state,
        CollectionScanRequest::Path {
            folder_id: registered,
            path: value,
        },
    );
    Ok(publish_collection_snapshot(&state))
}

#[tauri::command]
async fn remove_collection_folder(
    state: State<'_, AppState>,
    folder_id: String,
) -> Result<CollectionSnapshotDto, String> {
    let state = state.inner().clone();
    let manager = Arc::clone(&state.collection);
    let folder_id = folder_id.trim().to_owned();
    cancel_collection_scan(&state, &folder_id);
    #[cfg(target_os = "android")]
    let tree_uri = state.collection.folder_tree_uri(&folder_id);
    run_low_priority_task("party-collection-remove", move || {
        manager.remove_folder(&folder_id)
    })
    .await
    .map_err(|error| format!("folder removal task failed: {error}"))??;
    #[cfg(target_os = "android")]
    if let Some(tree_uri) = tree_uri {
        let _ = run_low_priority_task("party-collection-release-tree", move || {
            android_saf::release_tree(&tree_uri)
        })
        .await;
    }
    Ok(publish_collection_snapshot(&state))
}

#[tauri::command]
fn set_tag_reading_paused(state: State<'_, AppState>, paused: bool) -> CollectionSummaryDto {
    state.metadata_paused.store(paused, Ordering::SeqCst);
    if !paused {
        state.metadata_stopped.store(false, Ordering::SeqCst);
    }
    state.metadata_notify.notify_one();
    publish_collection_summary(&state)
}

#[tauri::command]
fn stop_tag_reading(state: State<'_, AppState>) -> CollectionSummaryDto {
    state.metadata_paused.store(true, Ordering::SeqCst);
    state.metadata_stopped.store(true, Ordering::SeqCst);
    state.metadata_notify.notify_one();
    publish_collection_summary(&state)
}

fn cancel_background_analysis_lanes(state: &AppState) {
    let lanes = lock_analysis_lanes(state);
    for lane in lanes.iter() {
        if lane.worker.busy
            && lane.worker.key.is_none()
            && let Some(cancel) = lane.worker.cancel.as_ref()
        {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}

#[tauri::command]
fn stop_collection_background_analysis(
    state: State<'_, AppState>,
) -> Result<CollectionSnapshotDto, String> {
    cancel_background_analysis_lanes(&state);
    state.collection.stop_background_analysis()?;
    state.analysis_notify.notify_one();
    Ok(publish_collection_snapshot(&state))
}

fn collection_models_dir(state: &AppState) -> PathBuf {
    state
        .cache_dir
        .get()
        .and_then(|audio_dir| audio_dir.parent().map(|parent| parent.join("models")))
        .unwrap_or_else(|| std::env::temp_dir().join("party-player-models"))
}

fn storage_paths(state: &AppState) -> db::StoragePaths {
    db::StoragePaths {
        database_path: state
            .db
            .get()
            .map(|db| db.path().to_path_buf())
            .unwrap_or_default(),
        audio_dir: audio_cache_dir(state),
        thumbnail_dir: state
            .thumbnail_dir
            .get()
            .cloned()
            .unwrap_or_else(|| std::env::temp_dir().join("party-player-thumbnails")),
        lyrics_dir: lyrics_cache_dir(state),
        models_dir: collection_models_dir(state),
        analysis_dir: analysis_store_dir(state),
    }
}

#[tauri::command]
fn get_storage_stats(state: State<'_, AppState>) -> Result<db::StorageStats, String> {
    let db = state
        .db
        .get()
        .ok_or_else(|| "Library database is not initialized.".to_owned())?;
    db.flush_pending()?;
    db.storage_stats(&storage_paths(&state))
}

#[tauri::command]
async fn clear_cache(
    state: State<'_, AppState>,
    scope: String,
) -> Result<db::StorageStats, String> {
    let state = state.inner().clone();
    let task_state = state.clone();
    let scope_for_task = scope.clone();
    let stats = run_low_priority_task("party-cache-clear", move || {
        let db = task_state
            .db
            .get()
            .ok_or_else(|| "Library database is not initialized.".to_owned())?;
        let paths = storage_paths(&task_state);
        db.clear_cache(&scope_for_task, &paths)?;
        let scope_lower = scope_for_task.trim().to_ascii_lowercase();
        if matches!(scope_lower.as_str(), "models" | "all_derived") {
            for lane_engine in analysis_lane_engines(&task_state) {
                let mut engine = lock_analysis_engine(&lane_engine);
                engine.reset_models();
            }
        }
        if matches!(
            scope_lower.as_str(),
            "analyses" | "waveforms" | "audio" | "all_derived"
        ) {
            let _ = task_state.collection.reload_from_db();
        }
        db.flush_pending()?;
        db.storage_stats(&paths)
    })
    .await??;
    let scope_lower = scope.trim().to_ascii_lowercase();
    if matches!(scope_lower.as_str(), "analyses" | "all_derived") {
        if let Ok(mut records) = state.analysis_records.lock() {
            records.clear();
        }
        if let Ok(mut done) = state.analysis_local_done.lock() {
            done.clear();
        }
        if let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
            attempted.clear();
        }
        if let Ok(mut errors) = state.analysis_errors.lock() {
            errors.clear();
        }
        if let Ok(mut retry) = state.analysis_retry.lock() {
            retry.clear();
        }
    }
    let history = sync_history_state(&state);
    publish_history_if_changed(&state, &history);
    let _ = publish_collection_snapshot(&state);
    state.analysis_notify.notify_one();
    state.metadata_notify.notify_one();
    Ok(stats)
}

#[derive(Clone, Debug, Serialize)]
struct TransferResultDto {
    ok: bool,
    cancelled: bool,
    path: Option<String>,
    message: Option<String>,
}

fn export_library_to_path(
    state: &AppState,
    path: &Path,
    include_paths: bool,
) -> Result<(), String> {
    let db = state
        .db
        .get()
        .ok_or_else(|| "Library database is not initialized.".to_owned())?;
    db.flush_pending()?;
    let export = db.export_library(include_paths, app_version())?;
    let bytes = serde_json::to_vec_pretty(&export)
        .map_err(|error| format!("encode library export: {error}"))?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| format!("create export directory: {error}"))?;
    }
    let temp = path.with_file_name(format!(
        ".{}-{}.part",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("party-player-library.json"),
        unix_nanos_now()
    ));
    fs::write(&temp, bytes).map_err(|error| format!("write library export: {error}"))?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(format!("save library export: {error}"));
    }
    Ok(())
}

fn reload_in_memory_from_db(state: &AppState) -> Result<(), String> {
    let Some(db) = state.db.get() else {
        return Ok(());
    };
    let history_entries = db.load_history()?;
    if let Ok(mut history) = state.history.lock() {
        *history = history_entries.clone();
    }
    let likes = db.load_likes()?;
    if let Ok(mut mirror) = state.likes.lock() {
        *mirror = likes.clone();
    }
    let _ = with_party(state, |party| {
        party.seed_track_likes(likes);
        Ok(())
    });
    let notification_items = db.load_notifications()?;
    let preferences = state
        .settings
        .lock()
        .map(|settings| settings.notifications)
        .unwrap_or_default();
    if let Ok(mut store) = state.notifications.lock() {
        let mut loaded = NotificationStore::from_items(notification_items);
        loaded.apply_preferences(&preferences);
        *store = loaded;
    }
    if let Ok(mut records) = state.analysis_records.lock() {
        records.clear();
    }
    if let Ok(mut done) = state.analysis_local_done.lock() {
        done.clear();
    }
    if let Ok(mut attempted) = state.analysis_meta_attempted.lock() {
        attempted.clear();
    }
    if let Ok(mut errors) = state.analysis_errors.lock() {
        errors.clear();
    }
    if let Ok(mut retry) = state.analysis_retry.lock() {
        retry.clear();
    }
    state.collection.reload_from_db()?;
    let notifications_state = state
        .notifications
        .lock()
        .map(|store| store.state())
        .unwrap_or_default();
    state.emit_notifications(&notifications_state);
    publish_history_if_changed(state, &history_snapshot_with_cache(state, &history_entries));
    let _ = publish_collection_snapshot(state);
    if let Ok(snapshot) = current_party_snapshot(state) {
        state.publish_snapshot(&snapshot);
    }
    state.metadata_notify.notify_one();
    Ok(())
}

fn import_library_from_path(
    state: &AppState,
    path: &Path,
    mode: &str,
) -> Result<db::ImportSummary, String> {
    let db = state
        .db
        .get()
        .ok_or_else(|| "Library database is not initialized.".to_owned())?;
    let metadata = fs::metadata(path).map_err(|error| format!("read import file: {error}"))?;
    if metadata.len() == 0 || metadata.len() > db::MAX_IMPORT_FILE_BYTES {
        return Err("Library import file is empty or exceeds the 64 MiB limit.".to_owned());
    }
    let text = fs::read_to_string(path).map_err(|error| format!("read import file: {error}"))?;
    let payload: db::LibraryExportV1 = serde_json::from_str(&text)
        .map_err(|error| format!("invalid library export JSON: {error}"))?;
    let summary = db.import_library(&payload, mode)?;
    db.flush_pending()?;
    reload_in_memory_from_db(state)?;
    Ok(summary)
}

#[tauri::command]
async fn export_library_data(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    include_paths: bool,
) -> Result<TransferResultDto, String> {
    #[cfg(desktop)]
    {
        let state = state.inner().clone();
        let app_handle = app.clone();
        let picked = tauri::async_runtime::spawn_blocking(move || {
            use tauri_plugin_dialog::DialogExt;
            app_handle
                .dialog()
                .file()
                .set_title("Export library data")
                .add_filter("JSON", &["json"])
                .set_file_name("party-player-library.json")
                .blocking_save_file()
        })
        .await
        .map_err(|error| format!("export dialog failed: {error}"))?;
        let Some(file_path) = picked else {
            return Ok(TransferResultDto {
                ok: false,
                cancelled: true,
                path: None,
                message: None,
            });
        };
        let path = file_path
            .into_path()
            .map_err(|error| format!("invalid export path: {error}"))?;
        let path_text = path.to_string_lossy().to_string();
        let task_state = state.clone();
        let task_path = path.clone();
        run_low_priority_task("party-library-export", move || {
            export_library_to_path(&task_state, &task_path, include_paths)
        })
        .await??;
        Ok(TransferResultDto {
            ok: true,
            cancelled: false,
            path: Some(path_text),
            message: None,
        })
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, state, include_paths);
        Err("Library export is only available on desktop.".to_owned())
    }
}

#[tauri::command]
async fn import_library_data(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    mode: String,
) -> Result<TransferResultDto, String> {
    #[cfg(desktop)]
    {
        let mode = mode.trim().to_ascii_lowercase();
        if mode != "merge" && mode != "replace" {
            return Err("import mode must be 'merge' or 'replace'".to_owned());
        }
        let state = state.inner().clone();
        let app_handle = app.clone();
        let picked = tauri::async_runtime::spawn_blocking(move || {
            use tauri_plugin_dialog::DialogExt;
            app_handle
                .dialog()
                .file()
                .set_title("Import library data")
                .add_filter("JSON", &["json"])
                .blocking_pick_file()
        })
        .await
        .map_err(|error| format!("import dialog failed: {error}"))?;
        let Some(file_path) = picked else {
            return Ok(TransferResultDto {
                ok: false,
                cancelled: true,
                path: None,
                message: None,
            });
        };
        let path = file_path
            .into_path()
            .map_err(|error| format!("invalid import path: {error}"))?;
        let path_text = path.to_string_lossy().to_string();
        let task_state = state.clone();
        let task_path = path.clone();
        let task_mode = mode.clone();
        let summary = run_low_priority_task("party-library-import", move || {
            import_library_from_path(&task_state, &task_path, &task_mode)
        })
        .await??;
        Ok(TransferResultDto {
            ok: true,
            cancelled: false,
            path: Some(path_text),
            message: Some(format!(
                "Imported {} tracks, {} analyses, {} history entries.",
                summary.tracks, summary.analyses, summary.history
            )),
        })
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, state, mode);
        Err("Library import is only available on desktop.".to_owned())
    }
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
    if provider == "local" {
        // Retrying a track only clears its failed/on-demand state; no manual bulk job is
        // queued. If the track is inside the current analysis window it starts immediately,
        // otherwise it stays On demand until it re-enters the window.
        state.collection.reset_cancelled_foreground(&source_id);
        publish_collection_track_delta(&state, std::slice::from_ref(&source_id));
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

async fn start_new_room_inner(state: &AppState) -> Result<PartySnapshot, String> {
    cancel_prefetch(state);
    cancel_active_download(state);
    clear_loading(state);
    clear_auto_dj_plans(state);
    clear_transition_override(state);
    restore_audio_focus_duck(state);
    state.audio.stop_with_fade(0.4);
    {
        let mut controller = state.controller.lock().await;
        controller.active_playback_id = None;
        controller.handled_playback_id = None;
    }
    if let Ok(mut waveform) = state.waveform.lock() {
        next_waveform_generation(state);
        *waveform = WaveformState::default();
    }
    let snapshot = {
        let mut party = state
            .party
            .lock()
            .map_err(|_| "party state lock is poisoned".to_owned())?;
        party.start_new_room().map_err(|error| error.to_string())?;
        party.snapshot()
    };
    if let Ok(mut monitor) = state.monitor.lock() {
        // A new room starts empty; do not let auto-fill immediately repopulate it.
        monitor.auto_fill_armed = false;
        monitor.was_queue_empty = true;
        monitor.auto_fill_last_id = None;
        monitor.auto_fill_replacement_used = false;
        monitor.auto_fill_suppressed = false;
    }
    if let Ok(guard) = state.guest_server.lock()
        && let Some(handle) = guard.as_ref()
    {
        handle.revoke_all_sessions();
        handle.set_waveform(GuestWaveformView::default());
    }
    persist_party_session(state);
    wake_analysis_after_playback_change(state);
    state.publish_snapshot(&snapshot);
    state.publish_presence();
    let status = playback_status(state);
    state.publish_guest_playback_now(&status);
    Ok(snapshot)
}

#[tauri::command]
async fn start_new_room(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    let state = state.inner().clone();
    start_new_room_inner(&state).await
}

#[tauri::command]
fn pause_playback(state: State<'_, AppState>) -> PlaybackStatusDto {
    state.audio.pause();
    wake_analysis_after_playback_change(state.inner());
    playback_status(&state)
}

#[tauri::command]
fn resume_playback(state: State<'_, AppState>) -> PlaybackStatusDto {
    state.audio.resume();
    state.analysis_notify.notify_one();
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

/// Shared host vote-skip action used by the Master Skip vote button, MPRIS Next and Android Next.
/// Opens the skip motion when needed and casts the host's Yes ballot; never force-skips.
pub(crate) fn host_vote_skip_action(state: &AppState) -> Result<PartySnapshot, String> {
    let elapsed = state.audio.status().position_secs.unwrap_or(0.0);
    let host = state.host_participant.clone();
    with_party(state, |party| {
        party.request_skip_vote(&host, elapsed)?;
        Ok(())
    })
}

fn host_vote_skip_choice(
    state: &AppState,
    choice: SkipVoteChoice,
) -> Result<PartySnapshot, String> {
    let host = state.host_participant.clone();
    with_party(state, |party| {
        party.cast_vote(&host, choice)?;
        Ok(())
    })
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
    let ducked = state
        .audio_duck_saved_volume
        .lock()
        .ok()
        .and_then(|mut saved| {
            let user_volume = saved.as_mut()?;
            let clamped = if volume.is_finite() {
                volume.clamp(0.0, 1.0)
            } else {
                1.0
            };
            *user_volume = clamped;
            Some((clamped * AUDIO_FOCUS_DUCK_FACTOR).clamp(0.0, 1.0))
        });
    match ducked {
        Some(ducked) => state
            .audio
            .set_volume(ducked)
            .map_err(|error| error.to_string())?,
        None => state
            .audio
            .set_volume(volume)
            .map_err(|error| error.to_string())?,
    }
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
            state.publish_guest_playback_now(&status);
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
            state.publish_guest_playback_now(&status);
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
        spawn_waveform_task(
            state,
            incoming_path,
            &next_id,
            duration_hint,
            next.provider != "local",
        );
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
    host_vote_skip_action(&state)
}

fn truncate_proposal_title(value: &str) -> String {
    let clean: String = value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let trimmed = clean.trim();
    let mut chars: Vec<char> = trimmed.chars().collect();
    if chars.is_empty() {
        return "Untitled".to_owned();
    }
    if chars.len() <= MAX_PROPOSAL_TITLE_CHARS {
        return chars.into_iter().collect();
    }
    chars.truncate(MAX_PROPOSAL_TITLE_CHARS - 1);
    let mut title: String = chars.into_iter().collect();
    title.push('…');
    title
}

fn prepare_host_track(
    state: &AppState,
    provider: &str,
    source_id: &str,
    title: String,
    artist: Option<String>,
) -> Result<(String, String, String, Option<String>), String> {
    let provider = provider.trim().to_ascii_lowercase();
    let source_id = source_id.trim().to_owned();
    if provider.is_empty() || source_id.is_empty() {
        return Err("invalid track identifier".to_owned());
    }
    let (title, artist) = if provider == "local" {
        let info = state
            .collection
            .track_info(&source_id)
            .ok_or_else(|| "This track is no longer in your Sounds collection.".to_owned())?;
        if !info.available {
            return Err("This local file is no longer available on disk.".to_owned());
        }
        (
            truncate_proposal_title(&info.title),
            sanitize_artist_metadata(info.artist),
        )
    } else {
        (title, sanitize_artist_metadata(artist))
    };
    Ok((provider, source_id, title, artist))
}

fn record_host_track_state(
    state: &AppState,
    provider: &str,
    source_id: &str,
    artist: Option<&str>,
    cached: bool,
    origin: Option<&str>,
) {
    let provider = provider.trim().to_ascii_lowercase();
    let source_id = source_id.trim();
    if provider.is_empty() || source_id.is_empty() {
        return;
    }
    let Ok(mut party) = state.party.lock() else {
        return;
    };
    if let Some(artist) = sanitize_artist_metadata(artist.map(str::to_owned)) {
        party.set_track_artist(&provider, source_id, &artist);
    }
    party.set_track_availability(&provider, source_id, cached, origin);
}

#[tauri::command]
fn host_add_track(
    state: State<'_, AppState>,
    provider: String,
    source_id: String,
    title: String,
    artist: Option<String>,
) -> Result<PartySnapshot, String> {
    let (provider, source_id, title, artist) =
        prepare_host_track(&state, &provider, &source_id, title, artist)?;
    let cached = provider != "local" && cached_audio_path(&state, &provider, &source_id).is_some();
    let origin = if provider == "local" {
        Some("folder".to_owned())
    } else if cached {
        Some("cache".to_owned())
    } else {
        None
    };
    let host = state.host_participant.clone();
    let provider_for_meta = provider.clone();
    let source_id_for_meta = source_id.clone();
    let artist_for_meta = artist.clone();
    let snapshot = with_party(&state, |party| {
        party.submit_external_proposal_with_artist(
            &host,
            title,
            provider,
            source_id,
            artist.as_deref(),
        )?;
        if let Some(artist) = artist_for_meta.as_deref() {
            party.set_track_artist(&provider_for_meta, &source_id_for_meta, artist);
        }
        party.set_track_availability(
            &provider_for_meta,
            &source_id_for_meta,
            cached,
            origin.as_deref(),
        );
        Ok(())
    })?;
    observe_auto_fill_state(&state, &snapshot);
    handle_queue_state(&state, &snapshot);
    sync_transition_override(&state, &snapshot);
    Ok(snapshot)
}

fn remove_pending_proposal_inner(
    state: &AppState,
    proposal_id: &str,
) -> Result<PartySnapshot, String> {
    let removed_auto_fill = state
        .party
        .lock()
        .ok()
        .and_then(|party| {
            party
                .auto_fill_pending()
                .map(|auto| auto.proposal_id.as_str() == proposal_id.trim())
        })
        .unwrap_or(false);
    let snapshot = with_party(state, |party| {
        party.remove_pending_proposal(&ProposalId::new(proposal_id.to_owned()))?;
        Ok(())
    })?;
    if removed_auto_fill && let Ok(mut monitor) = state.monitor.lock() {
        monitor.auto_fill_suppressed = true;
        monitor.auto_fill_last_id = None;
    }
    observe_auto_fill_state(state, &snapshot);
    if removed_auto_fill {
        update_queue_notification_detail(state, "Auto-filled track removed by the host.");
    }
    handle_queue_state(state, &snapshot);
    sync_transition_override(state, &snapshot);
    state.analysis_notify.notify_one();
    Ok(snapshot)
}

#[tauri::command]
fn remove_pending_proposal(
    state: State<'_, AppState>,
    proposal_id: String,
) -> Result<PartySnapshot, String> {
    remove_pending_proposal_inner(state.inner(), &proposal_id)
}

fn request_auto_fill_inner(state: &AppState) -> Result<PartySnapshot, String> {
    let snapshot = current_party_snapshot(state)?;
    if snapshot.current_playback.is_some() || !snapshot.pending_proposals.is_empty() {
        return Err(
            "The queue is not empty. Wait for it to finish or clear it before adding an automatic track."
                .to_owned(),
        );
    }
    let _ = sync_likes_state(state);
    let _ = sync_history_state(state);
    // Explicit host action ignores the auto-fill toggle and existing suppression.
    let input = build_autofill_input(state, &snapshot, true);
    let Some(choice) = select_auto_fill(&input) else {
        return Err("No eligible track was found to auto-fill the queue.".to_owned());
    };
    let (proposal_id, snapshot) = apply_auto_fill_choice(state, &choice)?;
    record_auto_fill_added(state, proposal_id);
    state.publish_snapshot(&snapshot);
    let generation = state
        .monitor
        .lock()
        .map(|mut monitor| {
            monitor.queue_empty_generation = monitor.queue_empty_generation.wrapping_add(1);
            monitor.queue_empty_generation
        })
        .unwrap_or(0);
    notify_queue_empty_for_transition(
        state,
        generation,
        Some((&choice.title, choice.artist.as_deref())),
    );
    Ok(snapshot)
}

#[tauri::command]
fn request_auto_fill(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    request_auto_fill_inner(state.inner())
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

fn search_music_page_inner(
    discovery: &DiscoveryService,
    query: String,
    cursor: Option<String>,
    limit: Option<usize>,
    artist: Option<String>,
) -> Result<MusicSearchPageDto, DiscoveryError> {
    let limit = limit.unwrap_or(DISCOVERY_DEFAULT_MASTER_LIMIT).clamp(1, 20);
    discovery.search_page_dto(&query, cursor.as_deref(), limit, artist.as_deref())
}

#[tauri::command]
async fn search_music_page(
    state: State<'_, AppState>,
    query: String,
    cursor: Option<String>,
    limit: Option<usize>,
    artist: Option<String>,
) -> Result<MusicSearchPageDto, SearchCommandError> {
    let discovery = Arc::clone(&state.discovery);
    let page = tauri::async_runtime::spawn_blocking(move || {
        search_music_page_inner(&discovery, query, cursor, limit, artist)
    })
    .await
    .map_err(|_| SearchCommandError::new("internal_error", "search task failed"))??;
    Ok(page)
}

fn search_music_suggestions_inner(
    discovery: &DiscoveryService,
    query: String,
) -> Result<Vec<MusicSuggestionDto>, DiscoveryError> {
    discovery.suggestions_structured(&query, DISCOVERY_MAX_SUGGESTIONS)
}

#[tauri::command]
async fn search_music_suggestions(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<MusicSuggestionDto>, SearchCommandError> {
    let discovery = Arc::clone(&state.discovery);
    let suggestions = tauri::async_runtime::spawn_blocking(move || {
        search_music_suggestions_inner(&discovery, query)
    })
    .await
    .map_err(|_| SearchCommandError::new("internal_error", "suggestion task failed"))??;
    Ok(suggestions)
}

fn resolve_music_quality_inner(
    discovery: &DiscoveryService,
    items: Vec<QualityRequestItemDto>,
) -> Result<QualityResolutionDto, DiscoveryError> {
    discovery.resolve_quality_batch_checked(&items)
}

#[tauri::command]
async fn resolve_music_quality(
    state: State<'_, AppState>,
    items: Vec<QualityRequestItemDto>,
) -> Result<QualityResolutionDto, SearchCommandError> {
    let discovery = Arc::clone(&state.discovery);
    let resolution = tauri::async_runtime::spawn_blocking(move || {
        resolve_music_quality_inner(&discovery, items)
    })
    .await
    .map_err(|_| SearchCommandError::new("internal_error", "quality task failed"))??;
    Ok(resolution)
}

fn resolve_music_url_inner(
    innertube: &InnertubeSlot,
    soundcloud: &SoundCloudSlot,
    raw_url: &str,
) -> Result<MusicSearchItemDto, SearchCommandError> {
    let parsed = parse_music_url(raw_url)
        .map_err(|error| SearchCommandError::new("invalid_url", error.to_string()))?;
    let resolved = match parsed {
        ParsedMusicUrl::YouTube { video_id } => {
            let provider = innertube_from_slot(innertube)
                .map_err(|error| SearchCommandError::new("provider_unavailable", error))?;
            provider.url_track_metadata(&video_id).map_err(|error| {
                SearchCommandError::new("resolve_failed", sanitize_url_resolution_error(&error))
            })?
        }
        ParsedMusicUrl::SoundCloud { permalink, .. } => {
            let provider = soundcloud_from_slot(soundcloud)
                .map_err(|error| SearchCommandError::new("provider_unavailable", error))?;
            provider.url_track_metadata(&permalink).map_err(|error| {
                SearchCommandError::new("resolve_failed", sanitize_url_resolution_error(&error))
            })?
        }
    };
    let provider = resolved.provider.trim().to_ascii_lowercase();
    let source_id = resolved.source_id.trim().to_owned();
    if provider.is_empty()
        || source_id.is_empty()
        || provider.len() > 32
        || source_id.len() > 256
        || provider.chars().any(char::is_control)
        || source_id.chars().any(char::is_control)
    {
        return Err(SearchCommandError::new(
            "resolve_failed",
            "The URL resolved to an invalid track identifier.",
        ));
    }
    let title = sanitize_discovery_text(Some(&resolved.title), 300)
        .unwrap_or_else(|| "Untitled".to_owned());
    let artist = sanitize_artist_metadata(resolved.artist.clone());
    let quality = resolved.quality.clone().map(QualityInfoDto::from);
    let source = MusicSearchSourceDto {
        provider: provider.clone(),
        source_id: source_id.clone(),
        cached: false,
        origin: None,
        quality: quality.clone(),
    };
    Ok(MusicSearchItemDto {
        provider,
        source_id,
        title,
        artist,
        duration_secs: resolved.duration_secs.filter(|duration| *duration > 0),
        thumbnail_url: sanitize_discovery_text(resolved.thumbnail_url.as_deref(), 2048),
        cached: false,
        origin: None,
        local: false,
        album: None,
        album_artist: None,
        track_number: None,
        year: None,
        merge_key: String::new(),
        sources: vec![source],
        quality,
    })
}

fn sanitize_url_resolution_error(error: &MediaError) -> String {
    let message = error.to_string();
    let clean = message
        .chars()
        .filter(|character| !character.is_control())
        .take(240)
        .collect::<String>();
    if clean.trim().is_empty() {
        "Could not resolve this music URL.".to_owned()
    } else {
        clean.trim().to_owned()
    }
}

#[tauri::command]
async fn resolve_music_url(
    state: State<'_, AppState>,
    url: String,
) -> Result<MusicSearchItemDto, SearchCommandError> {
    let innertube = Arc::clone(&state.innertube);
    let soundcloud = Arc::clone(&state.soundcloud);
    tauri::async_runtime::spawn_blocking(move || {
        resolve_music_url_inner(&innertube, &soundcloud, &url)
    })
    .await
    .map_err(|_| SearchCommandError::new("internal_error", "URL resolution task failed"))?
}

fn extract_shared_music_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 8192 {
        return None;
    }
    if is_supported_music_url(trimmed) {
        return Some(trimmed.to_owned());
    }
    for token in trimmed.split_whitespace() {
        let candidate = token.trim_matches(|character: char| {
            matches!(
                character,
                '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | ',' | ';' | '.'
            )
        });
        if is_supported_music_url(candidate) {
            return Some(candidate.to_owned());
        }
    }
    None
}

#[cfg(not(target_os = "android"))]
fn take_desktop_shared_url() -> Option<String> {
    static INITIAL_URL: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    let slot = INITIAL_URL.get_or_init(|| {
        let found = std::env::args()
            .skip(1)
            .find_map(|arg| extract_shared_music_url(&arg));
        Mutex::new(found)
    });
    slot.lock().ok().and_then(|mut guard| guard.take())
}

#[tauri::command]
fn take_shared_url() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        return android_share::take_shared_url()
            .as_deref()
            .and_then(extract_shared_music_url);
    }
    #[cfg(not(target_os = "android"))]
    {
        take_desktop_shared_url()
    }
}

#[tauri::command]
fn open_external_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let parsed = parse_music_url(&url).map_err(|error| error.to_string())?;
    let canonical = parsed.canonical_url();
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(canonical, None::<&str>)
        .map_err(|error| error.to_string())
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
    host_vote_skip_choice(&state, choice)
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

fn sanitize_git_branch(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '/') {
                character
            } else {
                '-'
            }
        })
        .take(64)
        .collect();
    let cleaned = cleaned.trim_matches('/').trim_matches('-').to_owned();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn dev_git_branch() -> Option<String> {
    option_env!("PARTY_PLAYER_GIT_BRANCH").and_then(sanitize_git_branch)
}

fn dev_git_commit() -> Option<String> {
    option_env!("PARTY_PLAYER_GIT_COMMIT").and_then(|raw| {
        let commit = raw.trim();
        if (7..=40).contains(&commit.len())
            && commit
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        {
            Some(commit[..7].to_ascii_lowercase())
        } else {
            None
        }
    })
}

pub(crate) fn app_version() -> &'static str {
    option_env!("PARTY_PLAYER_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

#[tauri::command]
fn get_app_info() -> AppInfoDto {
    AppInfoDto {
        name: "Party Player".to_owned(),
        version: app_version().to_owned(),
        target: compile_target().to_owned(),
        git_branch: dev_git_branch(),
        git_commit: dev_git_commit(),
    }
}

#[derive(Clone, Debug, Serialize)]
struct HostIdentityResultDto {
    settings: AppSettings,
    snapshot: PartySnapshot,
}

#[derive(Clone, Debug, Serialize)]
struct PowerStatusDto {
    available: bool,
    on_battery: bool,
    charging: bool,
    low_battery: bool,
    power_saver: bool,
    battery_percent: Option<u8>,
    background_paused: bool,
    reason: Option<String>,
}

fn validate_host_name(raw: &str) -> Result<String, String> {
    if raw.chars().any(char::is_control) {
        return Err("Host name cannot contain control characters.".to_owned());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Host name cannot be empty.".to_owned());
    }
    let max = party_core::MAX_DISPLAY_NAME_CHARS;
    if trimmed.chars().count() > max {
        return Err(format!("Host name must be at most {max} characters."));
    }
    Ok(trimmed.to_owned())
}

/// Legacy Host label validator normalized to the fixed `"Host"` badge label.
fn validate_host_label(_raw: &str) -> Result<String, String> {
    Ok(default_host_label())
}

fn apply_host_identity_to_party(
    state: &AppState,
    host_name: &str,
    _host_label: &str,
) -> Result<(), String> {
    let mut party = state
        .party
        .lock()
        .map_err(|_| "party state lock is poisoned".to_owned())?;
    party
        .set_host_display_name(host_name)
        .map_err(|error| error.to_string())?;
    party
        .set_host_label(default_host_label())
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Applies the persisted Host identity during startup; invalid or conflicting saved names fall
/// back to defaults with a host notice. The Host badge label is always fixed to `"Host"`.
fn configure_host_identity(state: &AppState) {
    let (saved_name, saved_label) = state
        .settings
        .lock()
        .map(|settings| (settings.host_name.clone(), settings.host_label.clone()))
        .unwrap_or_else(|_| ("Host".to_owned(), "Host".to_owned()));
    let mut notice: Option<String> = None;
    let name = match validate_host_name(&saved_name) {
        Ok(value) => value,
        Err(error) => {
            notice = Some(format!("{error} Using \"Host\" instead."));
            "Host".to_owned()
        }
    };
    let label = validate_host_label(&saved_label).unwrap_or_else(|_| default_host_label());
    let applied_name = match apply_host_identity_to_party(state, &name, &label) {
        Ok(()) => name,
        Err(error) => {
            notice = Some(format!(
                "The saved host name was rejected ({error}); using \"Host\" instead."
            ));
            let _ = apply_host_identity_to_party(state, "Host", &label);
            "Host".to_owned()
        }
    };
    let normalized = if let Ok(mut settings) = state.settings.lock() {
        let changed =
            settings.host_name != applied_name || settings.host_label != default_host_label();
        settings.host_name = applied_name;
        settings.host_label = default_host_label();
        changed
    } else {
        false
    };
    if normalized {
        persist_settings(state);
    }
    if let Some(notice) = notice {
        state.emit_notice("warning", notice);
    }
}

fn set_host_identity_inner(
    state: &AppState,
    host_name: String,
    host_label: Option<String>,
) -> Result<HostIdentityResultDto, String> {
    let _ = host_label;
    let host_name = validate_host_name(&host_name)?;
    let host_label = validate_host_label("")?;
    apply_host_identity_to_party(state, &host_name, &host_label)?;
    let settings = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        settings.host_name = host_name;
        settings.host_label = default_host_label();
        settings.clone()
    };
    persist_settings(state);
    let snapshot = state
        .party
        .lock()
        .map_err(|_| "party state lock is poisoned".to_owned())?
        .snapshot();
    state.publish_snapshot(&snapshot);
    state.publish_presence();
    Ok(HostIdentityResultDto { settings, snapshot })
}

#[tauri::command]
fn set_host_identity(
    state: State<'_, AppState>,
    host_name: String,
    host_label: Option<String>,
) -> Result<HostIdentityResultDto, String> {
    set_host_identity_inner(state.inner(), host_name, host_label)
}

#[tauri::command]
fn set_auto_fill_enabled(state: State<'_, AppState>, enabled: bool) -> Result<AppSettings, String> {
    let state = state.inner();
    let updated = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        settings.auto_fill_enabled = enabled;
        settings.clone()
    };
    if !enabled {
        let maybe_snapshot = state.party.lock().ok().and_then(|mut party| {
            if party.auto_fill_pending().is_some() {
                party.remove_auto_fill("disabled");
                return Some(party.snapshot());
            }
            None
        });
        if let Some(snapshot) = maybe_snapshot {
            state.publish_snapshot(&snapshot);
        }
    }
    persist_settings(state);
    state.analysis_notify.notify_one();
    Ok(updated)
}

#[tauri::command]
fn set_pause_analysis_on_battery(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AppSettings, String> {
    let state = state.inner();
    let updated = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        settings.pause_analysis_on_battery = enabled;
        settings.clone()
    };
    persist_settings(state);
    state.analysis_notify.notify_one();
    state.metadata_notify.notify_one();
    Ok(updated)
}

struct HostRelay {
    state: AppState,
}

impl GuestRelayProvider for HostRelay {
    fn report_status(
        &self,
        participant: &str,
        lanes: &[GuestRelayLaneReport],
    ) -> Vec<party_relay::RelayFamily> {
        let display_name = self.state.party.lock().ok().and_then(|party| {
            party
                .snapshot()
                .members
                .into_iter()
                .find(|member| member.participant.as_str() == participant)
                .map(|member| member.display_name)
        });
        let prompts = self
            .state
            .relay
            .report_status(participant, display_name.as_deref(), lanes);
        let snapshot = self.state.relay.snapshot();
        self.state.emit_event("party://relays", &snapshot);
        prompts
    }

    fn next_job(&self, participant: &str) -> Option<party_relay::SignedRelayJob> {
        self.state.relay.next_job(participant)
    }

    fn upload_chunk(
        &self,
        participant: &str,
        meta: &RelayUploadChunkMeta,
        data: &[u8],
    ) -> Result<RelayUploadAck, RelayUploadError> {
        let ack = self
            .state
            .relay
            .accept_upload_chunk(participant, meta, data)?;
        if ack.complete {
            let snapshot = self.state.relay.snapshot();
            self.state.emit_event("party://relays", &snapshot);
        }
        Ok(ack)
    }
}

#[tauri::command]
fn get_relay_state(state: State<'_, AppState>) -> relay::RelayStateDto {
    state.relay.snapshot()
}

#[tauri::command]
fn set_relay_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<relay::RelayStateDto, String> {
    let state = state.inner().clone();
    {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        settings.relay_enabled = enabled;
    }
    persist_settings(&state);
    state.relay.set_enabled(enabled);
    if let Ok(guard) = state.guest_server.lock()
        && let Some(handle) = guard.as_ref()
    {
        handle.set_relay_config(state.relay.guest_config());
    }
    if enabled {
        state.relay.refresh_master_egress();
    }
    let snapshot = state.relay.snapshot();
    state.emit_event("party://relays", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn get_power_status(state: State<'_, AppState>) -> Option<PowerStatusDto> {
    let state = state.inner();
    let power_state = state.power.refresh_if_due();
    let pause_on_battery = state
        .settings
        .lock()
        .map(|settings| settings.pause_analysis_on_battery)
        .unwrap_or(true);
    if !power_state.available {
        return None;
    }
    // Pause-on-battery applies to automatic tag reading only. Playback never pauses tag
    // reading or on-demand current/next DJ analysis; paused playback is never "active".
    let background_paused = power::should_pause_background_analysis(&power_state, pause_on_battery);
    let reason = if background_paused {
        if power_state.power_saver {
            Some("Power saver is active; tag reading is paused.".to_owned())
        } else {
            Some("Running on battery; tag reading is paused.".to_owned())
        }
    } else {
        None
    };
    Some(PowerStatusDto {
        available: power_state.available,
        on_battery: power_state.on_battery,
        charging: power_state.charging,
        low_battery: power_state.low_battery,
        power_saver: power_state.power_saver,
        battery_percent: power_state.battery_percent,
        background_paused,
        reason,
    })
}

fn followed_artist_refresh_due(last_attempt_secs: Option<u64>, now_secs: u64) -> bool {
    match last_attempt_secs {
        None | Some(0) => true,
        Some(last) if now_secs < last => true,
        Some(last) => now_secs.saturating_sub(last) >= FOLLOWED_ARTIST_REFRESH_INTERVAL_SECS,
    }
}

fn sanitize_followed_artist(
    name: &str,
    provider: Option<&str>,
) -> Result<(String, Option<String>), String> {
    let clean = name.trim();
    if clean.is_empty() || clean.chars().any(char::is_control) {
        return Err("Enter an artist name.".to_owned());
    }
    let clean = sanitize_artist_metadata(Some(clean.to_owned()))
        .ok_or_else(|| "Enter a valid artist name.".to_owned())?;
    let provider = provider
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            let lower = value.to_ascii_lowercase();
            match lower.as_str() {
                "youtube" | "soundcloud" | "local" => lower,
                _ => "youtube".to_owned(),
            }
        });
    Ok((clean, provider))
}

fn followed_artists_snapshot(state: &AppState) -> Vec<FollowedArtist> {
    state
        .settings
        .lock()
        .map(|settings| settings.followed_artists.clone())
        .unwrap_or_default()
}

async fn refresh_followed_artists_entries(
    state: &AppState,
    targets: Option<Vec<String>>,
    only_due: bool,
) -> Result<Vec<FollowedArtist>, String> {
    static FOLLOWED_REFRESH_COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = unix_secs_now();
    let selected: Vec<FollowedArtist> = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        let mut selected = Vec::new();
        for artist in &mut settings.followed_artists {
            let matches = if let Some(targets) = targets.as_ref() {
                targets
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&artist.name))
            } else if only_due {
                followed_artist_refresh_due(artist.last_attempt_secs, now)
            } else {
                true
            };
            if matches {
                artist.refresh_generation = FOLLOWED_REFRESH_COUNTER
                    .fetch_add(1, Ordering::Relaxed)
                    .wrapping_add(1);
                selected.push(artist.clone());
            }
        }
        selected
    };
    if selected.is_empty() {
        return Ok(followed_artists_snapshot(state));
    }
    let mut changed = false;
    for artist in selected {
        let discovery = Arc::clone(&state.discovery);
        let query = artist.name.clone();
        let artist_filter = artist.name.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            discovery.search_page_dto(
                &query,
                None,
                FOLLOWED_ARTIST_TRACK_LIMIT,
                Some(&artist_filter),
            )
        })
        .await;
        let (tracks, error) = match result {
            Ok(Ok(page)) => (Some(page.results), None),
            Ok(Err(error)) => (None, Some(format!("{error:?}"))),
            Err(error) => (None, Some(format!("artist refresh task failed: {error}"))),
        };
        if let Ok(mut settings) = state.settings.lock()
            && let Some(entry) = settings.followed_artists.iter_mut().find(|entry| {
                entry.name.eq_ignore_ascii_case(&artist.name)
                    && entry.refresh_generation == artist.refresh_generation
            })
        {
            entry.last_attempt_secs = Some(now);
            if let Some(tracks) = tracks {
                entry.tracks = tracks;
                entry.last_refreshed_secs = Some(now);
                entry.last_error = None;
            } else {
                entry.last_error = error;
            }
            changed = true;
        }
    }
    if changed {
        persist_settings(state);
    }
    let list = followed_artists_snapshot(state);
    state.emit_event("party://followed-artists", &list);
    Ok(list)
}

#[tauri::command]
fn get_followed_artists(state: State<'_, AppState>) -> Result<Vec<FollowedArtist>, String> {
    Ok(followed_artists_snapshot(state.inner()))
}

#[tauri::command]
async fn set_followed_artist(
    state: State<'_, AppState>,
    name: String,
    provider: Option<String>,
    followed: bool,
) -> Result<Vec<FollowedArtist>, String> {
    let state = state.inner().clone();
    let (name, provider) = sanitize_followed_artist(&name, provider.as_deref())?;
    let changed = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        if followed {
            if let Some(entry) = settings
                .followed_artists
                .iter_mut()
                .find(|entry| entry.name.eq_ignore_ascii_case(&name))
            {
                if provider.is_some() {
                    entry.provider = provider;
                }
                false
            } else {
                settings.followed_artists.push(FollowedArtist {
                    name: name.clone(),
                    provider,
                    followed_at_secs: unix_secs_now(),
                    last_refreshed_secs: None,
                    last_attempt_secs: None,
                    last_error: None,
                    tracks: Vec::new(),
                    refresh_generation: 0,
                });
                true
            }
        } else {
            let before = settings.followed_artists.len();
            settings
                .followed_artists
                .retain(|entry| !entry.name.eq_ignore_ascii_case(&name));
            settings.followed_artists.len() != before
        }
    };
    if followed {
        // Persist before the network refresh so a slow/failed refresh or app exit cannot
        // drop a newly followed artist.
        persist_settings(&state);
        return refresh_followed_artists_entries(&state, Some(vec![name]), false).await;
    }
    if changed {
        persist_settings(&state);
    }
    let list = followed_artists_snapshot(&state);
    state.emit_event("party://followed-artists", &list);
    Ok(list)
}

#[tauri::command]
async fn refresh_followed_artists(
    state: State<'_, AppState>,
) -> Result<Vec<FollowedArtist>, String> {
    let state = state.inner().clone();
    refresh_followed_artists_entries(&state, None, false).await
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> AppSettings {
    state
        .settings
        .lock()
        .map(|settings| {
            let mut settings = settings.clone();
            settings.host_label = default_host_label();
            settings.search_duration_filter_minutes =
                clamp_search_duration_filter_minutes(settings.search_duration_filter_minutes);
            settings
        })
        .unwrap_or_default()
}

async fn refresh_followed_artists_due(state: AppState) {
    let has_due = state
        .settings
        .lock()
        .map(|settings| {
            let now = unix_secs_now();
            settings
                .followed_artists
                .iter()
                .any(|artist| followed_artist_refresh_due(artist.last_attempt_secs, now))
        })
        .unwrap_or(false);
    if !has_due {
        return;
    }
    let _ = refresh_followed_artists_entries(&state, None, true).await;
}

fn write_text_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("settings.json");
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_file_name(format!(
        ".{file_name}.{}.{}.{}.tmp",
        std::process::id(),
        unix_nanos_now(),
        counter
    ));
    let write_result = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        });
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

fn persist_settings(state: &AppState) {
    let Some(path) = state.settings_path.get() else {
        return;
    };
    // Hold the settings lock across serialization and write so concurrent callers cannot
    // overwrite a newer snapshot with a stale one.
    let Ok(mut settings) = state.settings.lock() else {
        return;
    };
    settings.host_label = default_host_label();
    if let Ok(text) = serde_json::to_string_pretty(&*settings)
        && let Err(error) = write_text_atomic(path, &text)
    {
        eprintln!(
            "settings persist failed: {}",
            truncate_error_detail(&error.to_string(), ERROR_DETAIL_MAX_CHARS)
        );
    }
}

fn support_channel_configured() -> bool {
    static CONFIGURED: OnceLock<bool> = OnceLock::new();
    *CONFIGURED.get_or_init(support::configured_channel_present)
}

/// True while a track is loaded, playing, paused, preparing, seeking or transitioning.
fn support_playback_active(state: &AppState) -> bool {
    let audio_paused = state.audio.status().paused;
    let loaded_track = current_party_snapshot(state)
        .ok()
        .is_some_and(|snapshot| snapshot.current_playback.is_some());
    playback_is_active(state) || audio_paused || loaded_track
}

fn support_party_running(state: &AppState) -> bool {
    if runtime_active(state) {
        return true;
    }
    state
        .guest_server
        .lock()
        .map(|guard| guard.is_some())
        .unwrap_or(false)
}

fn support_prompt_dto(
    settings: &support::SupportPromptSettings,
    now_unix: u64,
    rng_unit: f64,
    has_configured_channel: bool,
    playback_active: bool,
    party_running: bool,
) -> support::SupportPromptStateDto {
    support::evaluate_support_prompt(&support::SupportPromptInputs {
        now_unix,
        rng_unit,
        settings,
        has_configured_channel,
        playback_active,
        party_running,
    })
}

fn support_prompt_state_at(
    state: &AppState,
    now_unix: u64,
    rng_unit: f64,
    has_configured_channel: bool,
) -> support::SupportPromptStateDto {
    let playback_active = support_playback_active(state);
    let party_running = support_party_running(state);
    let (settings, first_seen_changed) = {
        let mut guard = state
            .settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let changed = guard.support_prompts.first_seen_unix.is_none();
        if changed {
            guard.support_prompts.first_seen_unix = Some(now_unix);
        }
        (guard.support_prompts.clone(), changed)
    };
    if first_seen_changed {
        persist_settings(state);
    }
    support_prompt_dto(
        &settings,
        now_unix,
        rng_unit,
        has_configured_channel,
        playback_active,
        party_running,
    )
}

fn record_support_prompt_shown_at(
    state: &AppState,
    now_unix: u64,
    rng_unit: f64,
    has_configured_channel: bool,
) -> Result<support::SupportPromptStateDto, String> {
    let playback_active = support_playback_active(state);
    let party_running = support_party_running(state);
    let settings = {
        let mut guard = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        if guard.support_prompts.first_seen_unix.is_none() {
            guard.support_prompts.first_seen_unix = Some(now_unix);
        }
        support::record_impression(&mut guard.support_prompts, now_unix, rng_unit);
        guard.support_prompts.clone()
    };
    persist_settings(state);
    Ok(support_prompt_dto(
        &settings,
        now_unix,
        rng_unit,
        has_configured_channel,
        playback_active,
        party_running,
    ))
}

fn snooze_support_prompt_at(
    state: &AppState,
    now_unix: u64,
    rng_unit: f64,
    days: Option<u32>,
    has_configured_channel: bool,
) -> Result<support::SupportPromptStateDto, String> {
    let days = days.unwrap_or(support::DEFAULT_SNOOZE_DAYS);
    let playback_active = support_playback_active(state);
    let party_running = support_party_running(state);
    let settings = {
        let mut guard = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        if guard.support_prompts.first_seen_unix.is_none() {
            guard.support_prompts.first_seen_unix = Some(now_unix);
        }
        support::snooze_prompt(&mut guard.support_prompts, now_unix, days)?;
        guard.support_prompts.clone()
    };
    persist_settings(state);
    Ok(support_prompt_dto(
        &settings,
        now_unix,
        rng_unit,
        has_configured_channel,
        playback_active,
        party_running,
    ))
}

fn set_support_prompt_opt_out_at(
    state: &AppState,
    now_unix: u64,
    rng_unit: f64,
    opt_out: bool,
    has_configured_channel: bool,
) -> Result<support::SupportPromptStateDto, String> {
    let playback_active = support_playback_active(state);
    let party_running = support_party_running(state);
    let settings = {
        let mut guard = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        support::set_opt_out(&mut guard.support_prompts, opt_out, now_unix);
        guard.support_prompts.clone()
    };
    persist_settings(state);
    Ok(support_prompt_dto(
        &settings,
        now_unix,
        rng_unit,
        has_configured_channel,
        playback_active,
        party_running,
    ))
}

#[tauri::command]
fn get_support_prompt_state(state: State<'_, AppState>) -> support::SupportPromptStateDto {
    let state = state.inner();
    support_prompt_state_at(
        state,
        unix_secs_now(),
        support::random_unit(),
        support_channel_configured(),
    )
}

#[tauri::command]
fn record_support_prompt_shown(
    state: State<'_, AppState>,
) -> Result<support::SupportPromptStateDto, String> {
    let state = state.inner();
    record_support_prompt_shown_at(
        state,
        unix_secs_now(),
        support::random_unit(),
        support_channel_configured(),
    )
}

#[tauri::command]
fn snooze_support_prompt(
    state: State<'_, AppState>,
    days: Option<u32>,
) -> Result<support::SupportPromptStateDto, String> {
    let state = state.inner();
    snooze_support_prompt_at(
        state,
        unix_secs_now(),
        support::random_unit(),
        days,
        support_channel_configured(),
    )
}

#[tauri::command]
fn set_support_prompt_opt_out(
    state: State<'_, AppState>,
    opt_out: bool,
) -> Result<support::SupportPromptStateDto, String> {
    let state = state.inner();
    set_support_prompt_opt_out_at(
        state,
        unix_secs_now(),
        support::random_unit(),
        opt_out,
        support_channel_configured(),
    )
}

#[tauri::command]
fn set_mix_mode(state: State<'_, AppState>, mode: String) -> Result<AppSettings, String> {
    let parsed = match mode.trim().to_ascii_lowercase().as_str() {
        "balanced" => party_core::AutoDjMixMode::Balanced,
        "bold" => party_core::AutoDjMixMode::Bold,
        _ => return Err("invalid mix mode".to_owned()),
    };
    let updated = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        settings.mix_mode = parsed;
        settings.clone()
    };
    clear_auto_dj_plans(&state);
    persist_settings(&state);
    Ok(updated)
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
fn get_notifications(state: State<'_, AppState>) -> NotificationState {
    state
        .notifications
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .state()
}

#[tauri::command]
fn mark_notification_read(state: State<'_, AppState>, id: String) -> NotificationState {
    let state_dto = {
        let mut store = state
            .notifications
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let changed = store.mark_read(&id);
        if changed {
            persist_notifications_for_state(&state, &store.items);
        }
        store.state()
    };
    state.emit_notifications(&state_dto);
    state_dto
}

#[tauri::command]
fn mark_all_notifications_read(state: State<'_, AppState>) -> NotificationState {
    let state_dto = {
        let mut store = state
            .notifications
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let changed = store.mark_all_read();
        if changed {
            persist_notifications_for_state(&state, &store.items);
        }
        store.state()
    };
    state.emit_notifications(&state_dto);
    state_dto
}

#[tauri::command]
fn clear_notifications(state: State<'_, AppState>) -> NotificationState {
    let state_dto = {
        let mut store = state
            .notifications
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let changed = store.clear();
        if changed {
            persist_notifications_for_state(&state, &store.items);
        }
        store.state()
    };
    state.emit_notifications(&state_dto);
    state_dto
}

#[tauri::command]
fn set_notification_preferences(
    state: State<'_, AppState>,
    preferences: NotificationPreferences,
) -> Result<AppSettings, String> {
    let updated = {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "settings lock is poisoned".to_owned())?;
        settings.notifications = preferences;
        settings.clone()
    };
    persist_settings(&state);
    let state_dto = {
        let mut store = state
            .notifications
            .lock()
            .map_err(|_| "notifications lock is poisoned".to_owned())?;
        store.apply_preferences(&preferences);
        persist_notifications_for_state(&state, &store.items);
        store.state()
    };
    state.emit_notifications(&state_dto);
    Ok(updated)
}

#[tauri::command]
fn rotate_invite_token(
    state: State<'_, AppState>,
) -> Result<party_server::GuestInviteView, String> {
    let invite = {
        let guard = state
            .guest_server
            .lock()
            .map_err(|_| "guest server lock is poisoned".to_owned())?;
        let handle = guard
            .as_ref()
            .ok_or_else(|| "Start the party to rotate the invite token.".to_owned())?;
        handle
            .rotate_invite_token()
            .map_err(|error| format!("failed to rotate invite token: {error}"))?
    };
    state.publish_runtime();
    state.emit_event("party://invite", &invite);
    Ok(invite)
}

#[tauri::command]
fn revoke_guest_sessions(state: State<'_, AppState>) -> Result<(), String> {
    let guard = state
        .guest_server
        .lock()
        .map_err(|_| "guest server lock is poisoned".to_owned())?;
    if let Some(handle) = guard.as_ref() {
        handle.revoke_all_sessions();
    }
    Ok(())
}

#[tauri::command]
fn reset_preferred_port(state: State<'_, AppState>) -> Result<(), String> {
    let reset_running_server = {
        let guard = state
            .guest_server
            .lock()
            .map_err(|_| "guest server lock is poisoned".to_owned())?;
        if let Some(handle) = guard.as_ref() {
            handle
                .reset_preferred_port()
                .map_err(|error| format!("failed to reset preferred port: {error}"))?;
            true
        } else {
            false
        }
    };
    if reset_running_server {
        state.publish_runtime();
    }
    Ok(())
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

#[cfg(target_os = "linux")]
fn linux_runtime_memory_defaults<F>(lookup: F) -> Vec<(&'static str, &'static str)>
where
    F: Fn(&str) -> Option<std::ffi::OsString>,
{
    let mut defaults = Vec::new();
    if lookup("WEBKIT_DISABLE_DMABUF_RENDERER").is_none_or(|value| value.is_empty()) {
        defaults.push(("WEBKIT_DISABLE_DMABUF_RENDERER", "1"));
    }
    if lookup("MALLOC_ARENA_MAX").is_none_or(|value| value.is_empty()) {
        defaults.push(("MALLOC_ARENA_MAX", "2"));
    }
    defaults
}

#[cfg(target_os = "linux")]
fn configure_linux_runtime_memory() {
    let defaults = linux_runtime_memory_defaults(|key| std::env::var_os(key));
    if defaults.is_empty() {
        return;
    }
    use std::os::unix::process::CommandExt;
    let Ok(executable) = std::env::current_exe() else {
        eprintln!("Linux runtime memory defaults skipped: current executable unavailable");
        return;
    };
    let mut command = std::process::Command::new(executable);
    for (key, value) in &defaults {
        command.env(key, value);
    }
    command.args(std::env::args_os().skip(1));
    // `exec` replaces the current process so the main allocator and WebKit children both
    // start with the defaults, while avoiding `unsafe` environment mutation in-process.
    let error = command.exec();
    eprintln!("Linux runtime memory re-exec failed: {error}");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    {
        configure_linux_runtime_memory();
        // GTK 3 derives the Wayland app_id from the program name; keep it identical to the
        // desktop entry filename/StartupWMClass written by register_linux_desktop_integration.
        glib::set_prgname(Some(LINUX_DESKTOP_APP_ID));
        register_linux_desktop_integration();
    }
    let builder = tauri::Builder::default()
        .plugin(android_media::plugin())
        .plugin(android_network::plugin())
        .plugin(android_power::plugin())
        .plugin(android_saf::plugin())
        .plugin(android_share::plugin())
        .plugin(android_update::plugin())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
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
                            android_media::MediaAction::Next
                            | android_media::MediaAction::SkipVote => {
                                if let Err(error) = host_vote_skip_action(&state) {
                                    let lower = error.to_ascii_lowercase();
                                    if !lower.contains("already")
                                        && !lower.contains("closed")
                                        && !lower.contains("no track")
                                        && !lower.contains("no skip motion")
                                    {
                                        eprintln!("android media vote-skip failed: {error}");
                                    }
                                }
                            }
                            android_media::MediaAction::SkipVoteKeep => {
                                if let Err(error) =
                                    host_vote_skip_choice(&state, SkipVoteChoice::No)
                                {
                                    let lower = error.to_ascii_lowercase();
                                    if !lower.contains("already")
                                        && !lower.contains("no skip motion")
                                        && !lower.contains("no track")
                                    {
                                        eprintln!("android media keep vote failed: {error}");
                                    }
                                }
                            }
                            android_media::MediaAction::Duck => apply_audio_focus_duck(&state),
                            android_media::MediaAction::Unduck => restore_audio_focus_duck(&state),
                            android_media::MediaAction::Stop => {
                                cancel_active_download(&state);
                                clear_loading(&state);
                                restore_audio_focus_duck(&state);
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

                let network_state = state.clone();
                android_network::set_state_handler(move |network| {
                    let state = network_state.clone();
                    let generation = state
                        .network_reconcile_generation
                        .fetch_add(1, Ordering::SeqCst)
                        .wrapping_add(1);
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        if state.network_reconcile_generation.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        reconcile_android_network(&state, network).await;
                    });
                });
                android_network::start_listener();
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
            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| cache_root.clone());
            let app_data_ready = match fs::create_dir_all(&app_data_dir) {
                Ok(()) => true,
                Err(error) => {
                    eprintln!(
                        "history data dir unavailable: {}",
                        truncate_error_detail(&error.to_string(), ERROR_DETAIL_MAX_CHARS)
                    );
                    false
                }
            };
            let legacy_settings_path = cache_root.join("settings.json");
            let settings_path = if app_data_ready {
                app_data_dir.join("settings.json")
            } else {
                legacy_settings_path.clone()
            };
            let mut migrated_from_legacy = false;
            let mut settings_file_unreadable = false;
            let mut settings_text = None;
            match fs::read_to_string(&settings_path) {
                Ok(text) => settings_text = Some(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if settings_path != legacy_settings_path {
                        match fs::read_to_string(&legacy_settings_path) {
                            Ok(text) => {
                                settings_text = Some(text);
                                migrated_from_legacy = true;
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(error) => {
                                eprintln!("legacy settings read failed: {error}");
                                settings_file_unreadable = true;
                            }
                        }
                    }
                }
                Err(error) => {
                    eprintln!("settings read failed: {error}");
                    settings_file_unreadable = true;
                }
            }
            let loaded_settings = settings_text.and_then(|text| match serde_json::from_str::<AppSettings>(&text) {
                Ok(loaded) => Some(loaded),
                Err(error) => {
                    eprintln!("settings parse failed: {error}");
                    migrated_from_legacy = false;
                    settings_file_unreadable = true;
                    None
                }
            });
            let migrate_settings = migrated_from_legacy && loaded_settings.is_some();
            if let Some(loaded) = loaded_settings {
                if let Ok(mut settings) = state.settings.lock() {
                    *settings = loaded.clone();
                    settings.host_label = default_host_label();
                }
                configure_analysis_reccobeats(&state, loaded.reccobeats_enabled);
            }
            let _ = state.settings_path.set(settings_path.clone());
            if migrate_settings {
                persist_settings(&state);
                if settings_path.exists() {
                    let _ = fs::remove_file(&legacy_settings_path);
                }
            }
            let support_first_seen_initialized = state
                .settings
                .lock()
                .map(|mut settings| {
                    if settings.support_prompts.first_seen_unix.is_none() {
                        settings.support_prompts.first_seen_unix = Some(unix_secs_now());
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if support_first_seen_initialized && !settings_file_unreadable {
                persist_settings(&state);
            }
            let _ = state.cache_dir.set(cache_dir.clone());
            let _ = state.discovery_cache_dir.set(cache_root.join("discovery"));
            let _ = state.thumbnail_dir.set(thumbnail_dir);
            update::configure_state_dir(&app_data_dir);
            update::reconcile_on_startup();
            let analysis_store_dir = app_data_dir.join("analysis");
            if let Err(error) = fs::create_dir_all(&analysis_store_dir) {
                eprintln!(
                    "analysis store dir unavailable: {}",
                    truncate_error_detail(&error.to_string(), ERROR_DETAIL_MAX_CHARS)
                );
            }
            let _ = state.analysis_store_dir.set(analysis_store_dir.clone());

            // Open the canonical SQLite database, recover/quarantine if corrupt, and import
            // legacy JSON/sidecar data once before hydrating the in-memory mirrors.
            let db_path = app_data_dir.join(db::DB_FILE_NAME);
            let maybe_db = match PartyDb::open_quarantine(&db_path) {
                Ok(outcome) => {
                    if let Some(notice) = outcome.notice.clone() {
                        eprintln!("library database notice: {notice}");
                        state.emit_notice("warning", notice);
                    }
                    let db = outcome.db;
                    match db.import_legacy_files(&db::LegacyImportPaths {
                        app_data_dir: app_data_dir.clone(),
                        analysis_dir: Some(analysis_store_dir.clone()),
                        cache_audio_dir: Some(cache_dir.clone()),
                    }) {
                        Ok(true) => eprintln!("imported legacy library data into SQLite"),
                        Ok(false) => {}
                        Err(error) => {
                            eprintln!(
                                "legacy library import failed: {}",
                                truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
                            );
                        }
                    }
                    let _ = state.db.set(Arc::clone(&db));
                    Some(db)
                }
                Err(error) => {
                    eprintln!(
                        "library database unavailable: {}",
                        truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
                    );
                    state.emit_notice(
                        "error",
                        "The library database could not be opened. Legacy storage is used for this session.",
                    );
                    None
                }
            };
            // Resume the previous room and Up next before seeding likes, configuring the host
            // identity and opening the guest server so persisted guest sessions rebind cleanly.
            restore_party_session(&state);

            let history_path = app_data_dir.join("history.json");
            let loaded_history = match maybe_db.as_ref() {
                Some(db) => db
                    .load_history()
                    .unwrap_or_else(|_| load_history_file(&history_path)),
                None => load_history_file(&history_path),
            };
            if let Ok(mut history) = state.history.lock() {
                *history = loaded_history;
            }
            let _ = state.history_path.set(history_path);

            let notifications_path = app_data_dir.join("notifications.json");
            let loaded_notifications = match maybe_db.as_ref() {
                Some(db) => db
                    .load_notifications()
                    .unwrap_or_else(|_| load_notifications_file(&notifications_path)),
                None => load_notifications_file(&notifications_path),
            };
            let notification_preferences = state
                .settings
                .lock()
                .map(|settings| settings.notifications)
                .unwrap_or_default();
            let notifications_changed = if let Ok(mut store) = state.notifications.lock() {
                let mut loaded = NotificationStore::from_items(loaded_notifications);
                let changed = loaded.apply_preferences(&notification_preferences);
                *store = loaded;
                changed
            } else {
                false
            };
            let _ = state.notifications_path.set(notifications_path);
            if notifications_changed && let Ok(store) = state.notifications.lock() {
                persist_notifications_for_state(&state, &store.items);
            }
            #[cfg(target_os = "android")]
            state
                .tunnel
                .set_storage_dir(&app_data_dir.join("opentunnel"));
            let _ = state
                .guest_state_path
                .set(app_data_dir.join("guest-server-state.json"));

            let likes_path = app_data_dir.join("likes.json");
            let loaded_likes = match maybe_db.as_ref() {
                Some(db) => db
                    .load_likes()
                    .unwrap_or_else(|_| load_likes_file(&likes_path)),
                None => load_likes_file(&likes_path),
            };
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

            if let Some(db) = maybe_db {
                configure_analysis_engines(&state, &models_dir);
                if let Err(error) = state.collection.configure_with_db(
                    Arc::clone(&db),
                    analysis_store_dir.clone(),
                    Some(app_data_dir.join("collection.json")),
                ) {
                    eprintln!(
                        "collection database initialization failed: {}",
                        truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
                    );
                }
            } else if let Err(error) =
                state
                    .collection
                    .configure(app_data_dir.join("collection.json"), analysis_store_dir)
            {
                eprintln!(
                    "collection initialization failed: {}",
                    truncate_error_detail(&error, ERROR_DETAIL_MAX_CHARS)
                );
            }
            configure_host_identity(&state);
            #[cfg(target_os = "android")]
            reconcile_android_collection_permissions(&state);

            // Apply any persisted analysis sidecars/DB rows for cached queue candidates.
            let _ = preload_cached_analyses(&state);

            // Warm Beat This!/PANNs models only when playback/power conditions allow; warmup is
            // otherwise deferred to the first foreground analysis.
            spawn_model_warmup(state.clone());

            if let Err(error) = start_party_sync(&state) {
                eprintln!("party auto-start failed: {error}");
                state.emit_notice(
                    "error",
                    "Couldn't open the guest invite automatically. Use Start party to try again.",
                );
            }
            enqueue_resumed_collection_scans(&state);
            state.analysis_notify.notify_one();
            tauri::async_runtime::spawn(monitor_loop(state.clone()));
            tauri::async_runtime::spawn(controller_loop(state.clone()));
            tauri::async_runtime::spawn(analysis_loop(state.clone()));
            tauri::async_runtime::spawn(metadata_loop(state.clone()));
            tauri::async_runtime::spawn(refresh_followed_artists_due(state.clone()));
            tauri::async_runtime::spawn(provider_probe_loop(state.clone()));
            tauri::async_runtime::spawn(prefetch_loop(state.clone()));
            tauri::async_runtime::spawn(db_flush_loop(state));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            get_history,
            get_collection,
            query_collection,
            add_collection_folder,
            pick_collection_folders,
            rescan_collection_folder,
            remove_collection_folder,
            set_tag_reading_paused,
            stop_tag_reading,
            stop_collection_background_analysis,
            toggle_current_like,
            toggle_track_like,
            get_storage_stats,
            clear_cache,
            export_library_data,
            import_library_data,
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
            start_new_room,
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
            resolve_music_quality,
            resolve_music_url,
            take_shared_url,
            open_external_url,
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
            get_support_prompt_state,
            record_support_prompt_shown,
            snooze_support_prompt,
            set_support_prompt_opt_out,
            set_host_identity,
            set_auto_fill_enabled,
            request_auto_fill,
            get_followed_artists,
            set_followed_artist,
            refresh_followed_artists,
            set_pause_analysis_on_battery,
            get_power_status,
            get_relay_state,
            set_relay_enabled,
            set_auto_dj_profile,
            set_mix_mode,
            set_reccobeats_enabled,
            set_search_duration_filter,
            get_notifications,
            mark_notification_read,
            mark_all_notifications_read,
            clear_notifications,
            set_notification_preferences,
            rotate_invite_token,
            revoke_guest_sessions,
            reset_preferred_port,
            update::check_for_update,
            update::install_self_update,
            update::download_and_install_android_update,
            update::open_update_url,
            update::get_update_state,
            update::mark_update_install_started,
            update::take_update_installed_notification,
            update::set_update_banner_dismissed,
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

    #[cfg(desktop)]
    #[test]
    fn picked_folder_path_strings_filters_blank_paths_and_requires_a_folder() {
        let empty = picked_folder_path_strings(Vec::new());
        assert_eq!(
            empty,
            Err("That folder can't be read directly. Enter its path manually.".to_owned())
        );
        let paths = picked_folder_path_strings(vec![
            PathBuf::from("/tmp/Music"),
            PathBuf::from("  "),
            PathBuf::from("/tmp/More Music"),
        ])
        .expect("picked folders");
        assert_eq!(paths, vec!["/tmp/Music", "/tmp/More Music"]);
    }

    #[test]
    fn cached_audio_path_in_matches_cached_audio_files() {
        let dir = temp_dir("search-cache-metadata");
        let collection = CollectionManager::new();
        fs::write(dir.join("dQw4w9WgXcQ.webm"), b"audio").expect("youtube cache");
        assert_eq!(
            cached_audio_path_in(&dir, &collection, "youtube", "dQw4w9WgXcQ"),
            Some(dir.join("dQw4w9WgXcQ.webm"))
        );
        assert!(cached_audio_path_in(&dir, &collection, "youtube", "AAAAAAAAAAA").is_none());
        fs::write(dir.join("soundcloud-123.mp3"), b"audio").expect("soundcloud cache");
        assert_eq!(
            cached_audio_path_in(&dir, &collection, "soundcloud", "123"),
            Some(dir.join("soundcloud-123.mp3"))
        );
        let _ = fs::remove_dir_all(&dir);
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
    fn cached_sidecar_duration_validates_file_size_and_overrides_metadata_hint() {
        let dir = temp_dir("cached-sidecar-duration");
        let audio = dir.join("soundcloud-1.mp3");
        fs::write(&audio, b"abc").expect("write audio");
        assert_eq!(cached_sidecar_duration(&audio), None);

        let mut data = TrackAnalysisData {
            file_size: 3,
            duration_secs: 29.7,
            energy_curve: vec![0.5, 0.5],
            ..Default::default()
        };
        fs::write(
            party_analysis::sidecar_path(&audio),
            serde_json::to_string(&data).expect("serialize analysis"),
        )
        .expect("write analysis");
        assert_eq!(cached_sidecar_duration(&audio), Some(29.7));
        let waveform = waveform_from_analysis_energy_curve(&audio, 16, Some(172.0))
            .expect("fallback waveform");
        assert!((waveform.duration_secs - 29.7).abs() < 1e-6);

        // A sidecar from a previous file size must be ignored.
        data.file_size = 4;
        fs::write(
            party_analysis::sidecar_path(&audio),
            serde_json::to_string(&data).expect("serialize analysis"),
        )
        .expect("write analysis");
        assert_eq!(cached_sidecar_duration(&audio), None);

        let waveform_sidecar = WaveformSidecar {
            version: WAVEFORM_SIDECAR_VERSION,
            file_size: 3,
            duration_secs: 12.5,
            peaks: vec![0.5; 16],
        };
        fs::write(
            waveform_sidecar_path(&audio),
            serde_json::to_string(&waveform_sidecar).expect("serialize waveform"),
        )
        .expect("write waveform");
        assert_eq!(cached_sidecar_duration(&audio), Some(12.5));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn waveform_sidecar_v3_is_written_validated_and_regenerated() {
        let dir = temp_dir("sidecar");
        let audio = dir.join("tone.webm");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/party-audio/tests/fixtures/opus_stereo_tone.webm");
        fs::copy(&fixture, &audio).expect("copy fixture");

        let first = load_or_compute_waveform(&audio, None, None, true).expect("compute waveform");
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
            load_or_compute_waveform(&audio, None, None, true).expect("recompute stale waveform");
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
            load_or_compute_waveform(&audio, None, None, true).expect("recompute zeroed waveform");
        assert_eq!(third.peaks, first.peaks);
        assert!(valid_waveform_peaks(&third.peaks));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn waveform_for_user_local_files_does_not_write_sidecars() {
        let dir = temp_dir("local-waveform");
        let audio = dir.join("user-track.webm");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/party-audio/tests/fixtures/opus_stereo_tone.webm");
        fs::copy(&fixture, &audio).expect("copy fixture");

        let waveform =
            load_or_compute_waveform(&audio, None, None, false).expect("compute waveform");
        assert!(valid_waveform_peaks(&waveform.peaks));
        assert!(!waveform_sidecar_path(&audio).exists());
        for legacy in legacy_waveform_sidecar_paths(&audio) {
            assert!(!legacy.exists());
        }
        let entries = fs::read_dir(&dir)
            .expect("read temp dir")
            .flatten()
            .map(|entry| entry.file_name())
            .collect::<Vec<_>>();
        assert_eq!(entries, vec![std::ffi::OsString::from("user-track.webm")]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_collection_track_resolves_playback_and_stays_opaque() {
        let state = AppState::new();
        let dir = temp_dir("local-collection");
        let _ = state.cache_dir.set(dir.join("cache"));
        let folder = dir.join("Music");
        fs::create_dir_all(&folder).expect("create folder");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_file = folder.join("Demo Artist - Tone.webm");
        fs::copy(&fixture, &audio_file).expect("copy fixture");
        state
            .collection
            .configure(dir.join("collection.json"), dir.join("analysis"))
            .expect("configure collection");
        state
            .collection
            .add_folder(folder.to_str().expect("folder path"))
            .expect("add folder");
        let snapshot = build_collection_snapshot(&state);
        assert_eq!(snapshot.folders.len(), 1);
        assert_eq!(snapshot.tracks.len(), 1);
        let track = snapshot.tracks[0].clone();
        assert_eq!(track.provider, "local");
        assert_eq!(track.title, "Tone");
        assert_eq!(track.artist.as_deref(), Some("Demo Artist"));
        assert!(
            track
                .source_id
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        );
        let folder_text = fs::canonicalize(&folder)
            .expect("canonical folder path")
            .to_string_lossy()
            .to_string();
        let serialized_track = serde_json::to_string(&track).expect("serialize track");
        assert!(!serialized_track.contains(&folder_text));

        let cached = cached_audio_path(&state, "local", &track.source_id).expect("local path");
        assert_eq!(
            cached,
            fs::canonicalize(&audio_file).expect("canonical audio path")
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let resolved =
            match resolve_audio_path(&state, "local", &track.source_id, &cancel, None, false) {
                Ok(resolved) => resolved,
                Err(_) => panic!("local resolution failed"),
            };
        assert_eq!(resolved.0, cached);
        assert!(matches!(
            prepare_audio_download(&state, "local", &track.source_id),
            Ok(PreparedAudio::Complete { .. })
        ));

        {
            let mut party = state.party.lock().expect("party");
            let host = state.host_participant.clone();
            party
                .submit_external_proposal_with_artist(
                    &host,
                    &track.title,
                    "local",
                    &track.source_id,
                    track.artist.as_deref(),
                )
                .expect("local proposal");
            let snapshot_json = serde_json::to_string(&party.snapshot()).expect("snapshot json");
            assert!(!snapshot_json.contains(&folder_text));
            assert!(snapshot_json.contains(&track.source_id));
        }

        let (provider, source_id, title, artist) = prepare_host_track(
            &state,
            "LOCAL",
            &format!("  {}  ", track.source_id),
            "Ignored client title".to_owned(),
            None,
        )
        .expect("canonical local proposal metadata");
        assert_eq!(provider, "local");
        assert_eq!(source_id, track.source_id);
        assert_eq!(title, "Tone");
        assert_eq!(artist.as_deref(), Some("Demo Artist"));
        assert!(
            prepare_host_track(
                &state,
                "local",
                "00000000000000000000000000000000",
                "Missing".to_owned(),
                None,
            )
            .is_err()
        );

        let folder_id = snapshot.folders[0].id.clone();
        state.collection.remove_folder(&folder_id).expect("remove");
        assert!(cached_audio_path(&state, "local", &track.source_id).is_none());
        assert!(
            prepare_host_track(
                &state,
                "local",
                &track.source_id,
                "Removed".to_owned(),
                None
            )
            .is_err()
        );
        assert!(audio_file.is_file());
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

    fn grid_times(step: f64, duration: f64) -> Vec<f32> {
        let mut values = Vec::new();
        let mut time = 0.0;
        while time <= duration + 1.0e-6 {
            values.push(time as f32);
            time += step;
        }
        values
    }

    fn secrets_like_record(outro_cue_secs: Option<f64>) -> TrackAnalysisData {
        TrackAnalysisData {
            duration_secs: 219.0,
            bpm: Some(120.0),
            bpm_confidence: 0.9,
            beats: grid_times(0.5, 219.0),
            downbeats: grid_times(2.0, 219.0),
            intro_cue_secs: None,
            outro_cue_secs,
            energy: Some(0.35),
            intro_energy: Some(0.3),
            outro_energy: Some(0.35),
            low_band_energy: 0.2,
            confidence: 0.85,
            source: "local".to_owned(),
            ..TrackAnalysisData::default()
        }
    }

    fn insomnia_like_record() -> TrackAnalysisData {
        TrackAnalysisData {
            duration_secs: 191.0,
            bpm: Some(128.0),
            bpm_confidence: 0.9,
            beats: grid_times(60.0 / 128.0, 191.0),
            downbeats: grid_times(240.0 / 128.0, 191.0),
            energy: Some(0.3),
            intro_energy: Some(0.2),
            outro_energy: Some(0.3),
            low_band_energy: 0.2,
            confidence: 0.85,
            source: "local".to_owned(),
            ..TrackAnalysisData::default()
        }
    }

    fn energy_curve_with_quiet_edges(
        duration_secs: f64,
        intro_secs: f64,
        outro_secs: f64,
    ) -> Vec<f32> {
        let len = (duration_secs * 2.0).round() as usize;
        let intro_len = (intro_secs * 2.0).round() as usize;
        let outro_len = (outro_secs * 2.0).round() as usize;
        (0..len)
            .map(|index| {
                if index < intro_len || index >= len.saturating_sub(outro_len) {
                    0.04
                } else {
                    0.82
                }
            })
            .collect()
    }

    fn setup_auto_dj_pair(
        tag: &str,
        current_record: TrackAnalysisData,
        next_record: TrackAnalysisData,
    ) -> (AppState, PartySnapshot, PlaybackView, PathBuf) {
        let state = AppState::new();
        let dir = temp_dir(tag);
        state.cache_dir.set(dir.clone()).expect("cache dir once");
        fs::write(dir.join("aaaaaaaaaaa.webm"), b"a").expect("outgoing cache");
        fs::write(dir.join("bbbbbbbbbbb.webm"), b"b").expect("incoming cache");
        let (snapshot, playback) = test_snapshot_with_next(&state, "aaaaaaaaaaa", "bbbbbbbbbbb");
        {
            let mut records = state.analysis_records.lock().expect("records");
            records.insert(track_key("youtube", "aaaaaaaaaaa"), current_record);
            records.insert(track_key("youtube", "bbbbbbbbbbb"), next_record);
        }
        (state, snapshot, playback, dir)
    }

    #[test]
    fn analysis_record_to_track_propagates_and_refines_outro_cues() {
        let persisted = secrets_like_record(Some(148.0));
        let track = analysis_record_to_track(&persisted);
        let outro = track.outro_cue.expect("persisted outro cue");
        assert_eq!(outro.time_secs, 148.0);
        assert!(outro.confidence >= 0.8);
        assert!(track.intro_cue.is_none());

        let mut legacy = secrets_like_record(None);
        legacy.energy_curve = energy_curve_with_quiet_edges(219.0, 20.0, 69.0);
        let legacy_track = analysis_record_to_track(&legacy);
        let intro = legacy_track.intro_cue.expect("refined intro cue");
        assert!((intro.time_secs - 20.0).abs() < 1.0e-6);
        assert!(intro.confidence >= 0.8);
        let outro = legacy_track.outro_cue.expect("refined outro cue");
        assert!((outro.time_secs - 150.0).abs() < 1.0e-6);
        assert!(outro.confidence >= 0.8);

        let plain = secrets_like_record(None);
        let plain_track = analysis_record_to_track(&plain);
        assert!(plain_track.intro_cue.is_none());
        assert!(plain_track.outro_cue.is_none());

        let mut low = secrets_like_record(Some(148.0));
        low.confidence = 0.3;
        let low_track = analysis_record_to_track(&low);
        assert!(
            low_track.outro_cue.expect("low cue").confidence
                < party_core::autodj::DEFAULT_MIN_OUTRO_CUE_CONFIDENCE
        );
    }

    #[test]
    fn smart_outro_cue_plan_uses_echo_out_at_cue_for_secrets_like_pair() {
        let (state, snapshot, playback, dir) = setup_auto_dj_pair(
            "smart-secrets-cue",
            secrets_like_record(Some(148.0)),
            insomnia_like_record(),
        );
        let plan = compute_auto_dj_plan(&state, &playback, &snapshot).expect("smart plan");
        assert_eq!(plan.decision.style, TransitionStyle::EchoOut);
        assert!((plan.decision.outgoing_start_secs - 148.0).abs() < 1e-9);
        assert!((plan.decision.outgoing_end_secs - 149.0).abs() < 1e-9);
        assert!((plan.decision.incoming_play_at_secs - 148.0).abs() < 1e-9);
        assert!(plan.decision.outgoing_start_secs < 159.0);
        assert!(
            plan.decision
                .reasons
                .iter()
                .any(|reason| reason.contains("outro cue target 148.00s"))
        );
        assert!(matches!(
            plan.decision.effects.as_slice(),
            [party_core::TransitionEffect::EchoOut { .. }]
        ));

        let future = compute_auto_dj_plan_at_position(&state, &playback, &snapshot, Some(147.0))
            .expect("future plan");
        assert!((future.decision.outgoing_start_secs - 148.0).abs() < 1e-9);
        assert!(future.decision.outgoing_start_secs > 147.0);

        let past_tolerance =
            compute_auto_dj_plan_at_position(&state, &playback, &snapshot, Some(150.0))
                .expect("past-tolerance plan");
        assert!(past_tolerance.decision.outgoing_start_secs > 150.0);
        assert!(past_tolerance.decision.outgoing_start_secs >= 219.0 - 60.0 - 1e-9);

        state.settings.lock().expect("settings").auto_dj_profile = AutoDjProfile::Smooth;
        let smooth = compute_auto_dj_plan(&state, &playback, &snapshot).expect("smooth plan");
        assert!(smooth.decision.outgoing_start_secs > 159.0);
        assert_eq!(smooth.decision.incoming_start_secs, 0.0);
        assert!(smooth.decision.effects.is_empty());
        state.settings.lock().expect("settings").auto_dj_profile = AutoDjProfile::Off;
        assert!(compute_auto_dj_plan(&state, &playback, &snapshot).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_energy_curve_refines_cues_for_smart_auto_dj_plan() {
        let mut record = secrets_like_record(None);
        record.energy_curve = energy_curve_with_quiet_edges(219.0, 20.0, 69.0);
        let (state, snapshot, playback, dir) =
            setup_auto_dj_pair("legacy-energy-cue", record, insomnia_like_record());
        let plan = compute_auto_dj_plan(&state, &playback, &snapshot).expect("legacy plan");
        assert_eq!(plan.decision.style, TransitionStyle::EchoOut);
        assert!((plan.decision.outgoing_start_secs - 150.0).abs() < 1e-9);
        assert!(
            plan.decision
                .reasons
                .iter()
                .any(|reason| reason.contains("outro cue target 150.00s"))
        );
        let stored = state
            .analysis_records
            .lock()
            .expect("records")
            .get(&track_key("youtube", "aaaaaaaaaaa"))
            .cloned()
            .expect("stored record");
        assert_eq!(stored.intro_cue_secs, None);
        assert_eq!(stored.outro_cue_secs, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn smart_outro_cue_fallback_and_min_play_guard() {
        let (state, snapshot, playback, dir) = setup_auto_dj_pair(
            "smart-outro-fallback",
            secrets_like_record(None),
            insomnia_like_record(),
        );
        let missing = compute_auto_dj_plan(&state, &playback, &snapshot).expect("missing plan");
        assert!(missing.decision.outgoing_start_secs > 159.0);
        assert!(
            missing
                .decision
                .reasons
                .iter()
                .any(|reason| reason.contains("outro cue ignored"))
        );

        let mut low = secrets_like_record(Some(148.0));
        low.confidence = 0.3;
        let mut nonquantized = secrets_like_record(Some(148.3));
        nonquantized.outro_cue_secs = Some(148.3);
        let mut guarded_out = secrets_like_record(Some(88.0));
        guarded_out.duration_secs = 160.0;
        guarded_out.beats = grid_times(0.5, 160.0);
        guarded_out.downbeats = grid_times(2.0, 160.0);
        {
            let mut records = state.analysis_records.lock().expect("records");
            records.insert(track_key("youtube", "aaaaaaaaaaa"), low);
        }
        let low_plan = compute_auto_dj_plan(&state, &playback, &snapshot).expect("low plan");
        assert!(low_plan.decision.outgoing_start_secs > 159.0);
        assert!(
            low_plan
                .decision
                .reasons
                .iter()
                .any(|reason| reason.contains("outro cue ignored"))
        );

        {
            let mut records = state.analysis_records.lock().expect("records");
            records.insert(track_key("youtube", "aaaaaaaaaaa"), nonquantized);
        }
        let nonquantized_plan =
            compute_auto_dj_plan(&state, &playback, &snapshot).expect("nonquantized plan");
        assert!(nonquantized_plan.decision.outgoing_start_secs > 159.0);
        assert!(
            nonquantized_plan
                .decision
                .reasons
                .iter()
                .any(|reason| reason.contains("outro cue ignored"))
        );

        {
            let mut records = state.analysis_records.lock().expect("records");
            records.insert(track_key("youtube", "aaaaaaaaaaa"), guarded_out);
        }
        let guarded = compute_auto_dj_plan(&state, &playback, &snapshot).expect("guarded plan");
        assert_eq!(guarded.decision.style, TransitionStyle::EchoOut);
        assert!(
            guarded.decision.outgoing_start_secs
                >= party_core::autodj::smart_min_played_duration(160.0) - 1e-9
        );
        assert!((guarded.decision.outgoing_start_secs - 90.0).abs() < 1e-9);
        assert!(
            guarded
                .decision
                .reasons
                .iter()
                .any(|reason| reason.contains("min-play guard 90.00s"))
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn smart_intro_cut_secs_matches_director_and_refined_cues() {
        let state = AppState::new();
        let dir = temp_dir("smart-intro-cut");
        state.cache_dir.set(dir.clone()).expect("cache dir once");
        fs::write(dir.join("aaaaaaaaaaa.webm"), b"a").expect("outgoing cache");
        fs::write(dir.join("bbbbbbbbbbb.webm"), b"b").expect("incoming cache");
        let (snapshot, playback) = test_snapshot_with_next(&state, "aaaaaaaaaaa", "bbbbbbbbbbb");
        let mut incoming_playback = playback.clone();
        incoming_playback.provider = "youtube".to_owned();
        incoming_playback.source_id = "bbbbbbbbbbb".to_owned();
        let mut outgoing = secrets_like_record(Some(148.0));
        outgoing.outro_cue_secs = None;
        let mut incoming = insomnia_like_record();
        // 30 s is quantized to the 1.875 s downbeat grid at 128 BPM and below min(60 s, 40%).
        incoming.intro_cue_secs = Some(30.0);
        {
            let mut records = state.analysis_records.lock().expect("records");
            records.insert(track_key("youtube", "aaaaaaaaaaa"), outgoing.clone());
            records.insert(track_key("youtube", "bbbbbbbbbbb"), incoming.clone());
        }
        assert_eq!(smart_intro_cut_secs(&state, &incoming_playback), 30.0);
        let plan = compute_auto_dj_plan(&state, &playback, &snapshot).expect("plan");
        assert_eq!(plan.decision.incoming_start_secs, 30.0);

        incoming.intro_cue_secs = Some(70.0);
        {
            let mut records = state.analysis_records.lock().expect("records");
            records.insert(track_key("youtube", "bbbbbbbbbbb"), incoming);
        }
        assert_eq!(smart_intro_cut_secs(&state, &incoming_playback), 0.0);
        let plan = compute_auto_dj_plan(&state, &playback, &snapshot).expect("plan");
        assert_eq!(plan.decision.incoming_start_secs, 0.0);

        let mut refined = insomnia_like_record();
        refined.intro_cue_secs = None;
        let mut curve = vec![0.04_f32; (191.0 * 2.0) as usize];
        for sample in curve.iter_mut().skip(24) {
            *sample = 0.82;
        }
        refined.energy_curve = curve;
        let expected = analysis_record_to_track(&refined)
            .intro_cue
            .expect("refined intro cue")
            .time_secs;
        assert!(expected > 0.0 && expected <= 60.0);
        {
            let mut records = state.analysis_records.lock().expect("records");
            records.insert(track_key("youtube", "bbbbbbbbbbb"), refined);
        }
        assert_eq!(smart_intro_cut_secs(&state, &incoming_playback), expected);
        let plan = compute_auto_dj_plan(&state, &playback, &snapshot).expect("plan");
        assert_eq!(plan.decision.incoming_start_secs, expected);

        state.settings.lock().expect("settings").auto_dj_profile = AutoDjProfile::Smooth;
        assert_eq!(smart_intro_cut_secs(&state, &incoming_playback), 0.0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_dj_settings_enable_intro_cut_only_for_smart() {
        let state = AppState::new();
        let (profile, settings) = auto_dj_settings_for(&state);
        assert_eq!(profile, AutoDjProfile::Smart);
        assert_eq!(settings.profile, AutoDjProfile::Smart);
        assert!(settings.intro_cut_enabled);
        assert_eq!(
            settings.max_early_cut_secs,
            party_core::autodj::DEFAULT_MAX_EARLY_CUT_SECS
        );
        for profile in [AutoDjProfile::Smooth, AutoDjProfile::Off] {
            state.settings.lock().expect("settings").auto_dj_profile = profile;
            let (resolved_profile, settings) = auto_dj_settings_for(&state);
            assert_eq!(resolved_profile, profile);
            assert_eq!(settings.profile, profile);
            assert!(!settings.intro_cut_enabled);
        }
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
            preferred_port: Some(43123),
            preferred_port_fallback: false,
            server_instance_id: "server-instance-1".to_owned(),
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
        assert!(!try_begin_analysis_lane(
            &state,
            1,
            Some(track_key("youtube", "c")),
            ANALYSIS_JOB_TIMEOUT,
            Arc::clone(&second),
        ));
        // Finishing a stale token must not release an active lane slot.
        assert!(!finish_analysis_lane(&state, 0, &second));
        // A job whose key is no longer current/pending gets cooperatively cancelled.
        let _ = check_analysis_lanes(&state, &HashSet::new(), std::time::Instant::now());
        assert!(first.load(Ordering::SeqCst));
        cancel_active_analysis(&state);
        assert!(first.load(Ordering::SeqCst));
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
    fn analysis_candidate_window_follows_exact_queue_order() {
        let state = AppState::new();
        let host = state.host_participant.clone();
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
                artist: None,
                cached: false,
                origin: None,
                auto_filled: false,
            };
        let snapshot = {
            let mut party = state.party.lock().expect("party");
            party
                .submit_external_proposal(&host, "Current", "youtube", "currentid")
                .expect("current proposal");
            party.auto_advance().expect("advance").expect("turn");
            let mut snapshot = party.snapshot();
            snapshot.current_round = Some(party_core::Round {
                number: 2,
                eligible_order: vec![host.clone()],
            });
            // Mirrors provider snapshot order: rounds ascending, pending playback order
            // within each round. submitted_seq is intentionally not the queue order.
            snapshot.pending_proposals = vec![
                make_proposal("Active A", "activea", 2, 10),
                make_proposal("Future First", "futurefirst", 3, 2),
                make_proposal("Future Second", "futuresecond", 3, 20),
                make_proposal("Later", "later", 4, 30),
            ];
            snapshot
        };
        let order: Vec<String> = analysis_candidate_order(&snapshot)
            .into_iter()
            .map(|candidate| track_key(&candidate.provider, &candidate.source_id))
            .collect();
        // Bounded window: current playback + the exact next two queued tracks only.
        assert_eq!(
            order,
            vec![
                "youtube:currentid",
                "youtube:activea",
                "youtube:futurefirst"
            ]
        );

        // When the active round has no pending proposal, the first two future-round
        // tracks still win over newer submissions later in the queue.
        let mut next_round_only = snapshot.clone();
        next_round_only.current_round = Some(party_core::Round {
            number: 2,
            eligible_order: vec![host.clone()],
        });
        next_round_only.pending_proposals = vec![
            make_proposal("Future First", "futurefirst", 3, 2),
            make_proposal("Future Second", "futuresecond", 3, 20),
            make_proposal("Later", "later", 4, 30),
        ];
        let next_round_order: Vec<String> = analysis_candidate_order(&next_round_only)
            .into_iter()
            .map(|candidate| track_key(&candidate.provider, &candidate.source_id))
            .collect();
        assert_eq!(
            next_round_order,
            vec![
                "youtube:currentid",
                "youtube:futurefirst",
                "youtube:futuresecond"
            ]
        );

        let mut queued_only = snapshot.clone();
        queued_only.current_playback = None;
        let queued_order: Vec<String> = analysis_candidate_order(&queued_only)
            .into_iter()
            .map(|candidate| track_key(&candidate.provider, &candidate.source_id))
            .collect();
        assert_eq!(queued_order, vec!["youtube:activea", "youtube:futurefirst"]);
    }

    #[test]
    fn metadata_worker_pool_processes_probe_jobs_and_replies() {
        let sender = spawn_metadata_worker(0).expect("spawn metadata worker");
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        sender
            .send((
                LocalSource::Path(PathBuf::from(
                    "/nonexistent/party-player-metadata-worker-test.mp3",
                )),
                reply_tx,
            ))
            .expect("send probe job");
        let update = reply_rx.blocking_recv().expect("worker reply");
        assert_eq!(update.title, None);
        assert_eq!(update.artist, None);
    }

    #[test]
    fn collection_scan_activity_detects_queued_and_running_folders() {
        let state = AppState::new();
        assert!(!collection_scan_is_active(&state, "folder-a"));
        {
            let mut queue = state
                .collection_scan_queue
                .state
                .lock()
                .expect("scan queue");
            queue.queued_keys.insert("folder-a".to_owned());
        }
        assert!(collection_scan_is_active(&state, "folder-a"));
        assert!(!collection_scan_is_active(&state, "folder-b"));
        {
            let mut queue = state
                .collection_scan_queue
                .state
                .lock()
                .expect("scan queue");
            queue.queued_keys.remove("folder-a");
            queue.running = Some(("folder-b".to_owned(), Arc::new(AtomicBool::new(false))));
        }
        assert!(!collection_scan_is_active(&state, "folder-a"));
        assert!(collection_scan_is_active(&state, "folder-b"));
    }

    #[test]
    fn wake_analysis_clears_background_cooldown() {
        let state = AppState::new();
        state
            .monitor
            .lock()
            .expect("monitor")
            .background_cooldown_until = Some(std::time::Instant::now() + Duration::from_secs(30));
        wake_analysis_after_playback_change(&state);
        assert!(
            state
                .monitor
                .lock()
                .expect("monitor")
                .background_cooldown_until
                .is_none()
        );
    }

    #[test]
    fn active_playback_predicate_ignores_paused_loaded_tracks() {
        assert!(active_playback_state(
            true, false, false, false, false, false
        ));
        assert!(!active_playback_state(
            true, true, false, false, false, false
        ));
        assert!(!active_playback_state(
            false, false, false, false, false, false
        ));
        assert!(!active_playback_state(
            false, true, false, false, false, false
        ));
        assert!(active_playback_state(
            false, false, true, false, false, false
        ));
        assert!(active_playback_state(
            false, true, true, false, false, false
        ));
        assert!(active_playback_state(true, true, false, true, false, false));
        assert!(active_playback_state(true, true, false, false, true, false));
        assert!(active_playback_state(true, true, false, false, false, true));
    }

    #[test]
    fn preload_restores_persisted_local_analysis_for_up_next() {
        let dir = temp_dir("local-analysis-preload");
        let folder = dir.join("Music");
        fs::create_dir_all(&folder).expect("music dir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_file = folder.join("Artist - Tone.webm");
        fs::copy(&fixture, &audio_file).expect("copy fixture");
        let store_dir = dir.join("analysis");

        let first = AppState::new();
        first
            .collection
            .configure(dir.join("collection.json"), store_dir.clone())
            .expect("configure collection");
        first
            .collection
            .add_folder(folder.to_str().expect("folder"))
            .expect("add folder");
        let source_id = first.collection.snapshot().tracks[0].source_id.clone();
        let file_size = fs::metadata(&audio_file).expect("metadata").len();
        let data = TrackAnalysisData {
            file_size,
            duration_secs: 120.0,
            bpm: Some(123.0),
            bpm_confidence: 0.9,
            source: "local".to_owned(),
            confidence: 0.8,
            ..TrackAnalysisData::default()
        };
        first
            .collection
            .finish_job(&source_id, Ok(data.clone()))
            .expect("finish local job");
        fs::write(
            store_dir.join(format!("local-{source_id}.analysis.v1")),
            serde_json::to_string(&data).expect("serialize analysis"),
        )
        .expect("write local sidecar");

        // Simulate an app restart: only the persisted collection index and sidecar survive,
        // while the in-memory analysis record map starts empty.
        let state = AppState::new();
        state.cache_dir.set(dir.join("cache")).expect("cache dir");
        state
            .analysis_store_dir
            .set(store_dir.clone())
            .expect("analysis store dir");
        state
            .collection
            .configure(dir.join("collection.json"), store_dir)
            .expect("reopen collection");
        let host = state.host_participant.clone();
        {
            let mut party = state.party.lock().expect("party");
            party
                .submit_external_proposal(&host, "Tone", "local", &source_id)
                .expect("queue local track");
        }
        let key = track_key("local", &source_id);
        let snapshot = current_party_snapshot(&state).expect("snapshot");
        let before = build_track_insights(&state, &snapshot)
            .into_iter()
            .find(|insight| insight.key == key)
            .expect("local insight before preload");
        assert_eq!(before.analysis_state, "pending");
        assert_eq!(before.cache_state, "cached");

        assert!(preload_cached_analyses(&state));
        let snapshot = current_party_snapshot(&state).expect("snapshot");
        let after = build_track_insights(&state, &snapshot)
            .into_iter()
            .find(|insight| insight.key == key)
            .expect("local insight after preload");
        assert_eq!(after.analysis_state, "done");
        assert_eq!(after.bpm, Some(123.0));
        assert_eq!(after.analysis_source, "local");
        assert_eq!(
            snapshot.pending_proposals[0].bpm,
            Some(123.0),
            "persisted analysis features must be restored for queue ordering/Auto-DJ"
        );
        assert_eq!(
            state
                .analysis_records
                .lock()
                .expect("records")
                .get(&key)
                .and_then(|record| record.bpm),
            Some(123.0)
        );
        let _ = fs::remove_dir_all(&dir);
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
        // At/after the mix start the window is mid-transition and must not attach late.
        assert_eq!(
            mix_attach_decision(59.96, 60.0, 62.0),
            MixAttachDecision::WindowPassed
        );
        assert_eq!(
            mix_attach_decision(61.0, 60.0, 62.0),
            MixAttachDecision::WindowPassed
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
                effective_mix_mode: party_core::AutoDjMixMode::Balanced,
                mode_source: party_core::MixModeSource::Default,
                recipe: None,
                score_components: Vec::new(),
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
        spawn_waveform_task(&state, &audio, &playback_id, Some(1.0), true);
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
            origin: (index % 2 == 0).then(|| "cache".to_owned()),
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
                "origin",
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
        assert_eq!(loaded[0].origin, None);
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
            source: "local".to_owned(),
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
    fn analysis_store_ignores_dsp_fallback_and_replaces_incomplete_mirror() {
        let state = AppState::new();
        let dir = temp_dir("analysis-mirror-fallback");
        state
            .analysis_store_dir
            .set(dir.clone())
            .expect("analysis store dir");
        let path = analysis_store_sidecar_path(&dir, "youtube", "abc");
        let dsp = TrackAnalysisData {
            file_size: 123,
            duration_secs: 42.0,
            source: "dsp".to_owned(),
            ..TrackAnalysisData::default()
        };
        fs::write(&path, serde_json::to_string(&dsp).expect("serialize dsp")).expect("write dsp");
        assert!(
            AnalysisEngine::read_valid_sidecar_file(&path, 123).is_some(),
            "raw sidecar is schema-valid"
        );
        ensure_analysis_store_mirror(&state, "youtube", "abc", &dsp);
        assert_eq!(
            read_valid_analysis_sidecar(&state, &dir.join("missing.webm"), 123, "youtube", "abc"),
            None
        );
        let completed = TrackAnalysisData {
            file_size: 123,
            duration_secs: 42.0,
            bpm: Some(126.0),
            source: "local".to_owned(),
            ..TrackAnalysisData::default()
        };
        ensure_analysis_store_mirror(&state, "youtube", "abc", &completed);
        let parsed =
            read_valid_analysis_sidecar(&state, &dir.join("missing.webm"), 123, "youtube", "abc")
                .expect("completed local mirror is readable");
        assert_eq!(parsed.source, "local");
        assert_eq!(parsed.bpm, Some(126.0));
        ensure_analysis_store_mirror(&state, "youtube", "def", &dsp);
        assert!(!analysis_store_sidecar_path(&dir, "youtube", "def").exists());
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
        let cancelled_key = track_key("youtube", "obsolete");
        state
            .analysis_records
            .lock()
            .expect("records")
            .insert(cancelled_key.clone(), TrackAnalysisData::default());
        finish_local_analysis(
            &state,
            "youtube",
            "obsolete",
            &cancelled_key,
            Ok::<Result<TrackAnalysisData, String>, String>(Err(
                party_analysis::ANALYSIS_CANCELLED_ERROR.to_owned(),
            )),
        );
        assert!(
            !state
                .analysis_local_done
                .lock()
                .expect("done")
                .contains(&cancelled_key),
            "cancelled jobs must remain retryable"
        );
        assert_eq!(
            state
                .analysis_errors
                .lock()
                .expect("errors")
                .get(&cancelled_key),
            None
        );
        assert!(
            !state
                .analysis_records
                .lock()
                .expect("records")
                .contains_key(&cancelled_key),
            "partial DSP records must not survive cancellation"
        );
        assert!(
            !analysis_store_sidecar_path(&dir, "youtube", "obsolete").exists(),
            "cancelled jobs must not persist a mirror sidecar"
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
        assert_eq!(
            legacy.notifications,
            NotificationPreferences::default(),
            "legacy settings must keep all notification categories enabled and unmuted"
        );
        assert!(!legacy.notifications.master_muted);
        assert!(legacy.notifications.guest_presence);
        assert!(legacy.notifications.skip_votes);
        assert!(legacy.notifications.likes);
        let mut custom_settings = AppSettings::default();
        custom_settings.notifications.master_muted = true;
        custom_settings.notifications.likes = false;
        let roundtrip: AppSettings = serde_json::from_str(
            &serde_json::to_string(&custom_settings).expect("serialize settings"),
        )
        .expect("settings roundtrip");
        assert_eq!(roundtrip.notifications, custom_settings.notifications);
        assert_eq!(clamp_search_duration_filter_minutes(0), 1);
        assert_eq!(clamp_search_duration_filter_minutes(8), 8);
        assert_eq!(clamp_search_duration_filter_minutes(999), 240);

        let search = Arc::clone(&state.discovery);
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

    fn notification_event(
        id: u64,
        timestamp_secs: u64,
        kind: DomainEventKind,
        participant: &str,
        display_name: &str,
    ) -> DomainEvent {
        let mut event = DomainEvent::new(timestamp_secs, kind)
            .with_actor(participant, Some(display_name.to_owned()));
        event.id = id;
        event
    }

    #[test]
    fn notification_store_coalesces_grouped_events_within_window() {
        let preferences = NotificationPreferences::default();
        let mut store = NotificationStore::default();
        let first = store.record_event(
            &notification_event(1, 100, DomainEventKind::GuestJoinRequested, "p-1", "Alice"),
            &preferences,
        );
        assert_eq!(first.state.items.len(), 1);
        assert_eq!(first.state.unread_count, 1);
        let entry = &first.state.items[0];
        assert_eq!(entry.event_id, 1);
        assert_eq!(entry.category, "guest_presence");
        assert_eq!(entry.kind, "guest_join_requested");
        assert_eq!(entry.group_key, "join:p-1");
        assert_eq!(entry.title, "Join request");
        assert_eq!(entry.detail, "Alice wants to join");
        assert_eq!(entry.tone, "info");
        assert_eq!(entry.timestamp_secs, 100);
        assert_eq!(entry.count, 1);
        assert!(!entry.read);
        assert!(!entry.muted);
        let toast = first.toast.as_ref().expect("toast for first event");
        assert_eq!(toast.id, entry.id);
        assert_eq!(toast.category, "guest_presence");

        let second = store.record_event(
            &notification_event(2, 110, DomainEventKind::GuestJoinApproved, "p-1", "Alice"),
            &preferences,
        );
        assert_eq!(second.state.items.len(), 1);
        assert_eq!(second.state.unread_count, 1);
        let coalesced = &second.state.items[0];
        assert_eq!(coalesced.id, entry.id);
        assert_eq!(coalesced.event_id, 2);
        assert_eq!(coalesced.kind, "guest_join_approved");
        assert_eq!(coalesced.title, "Guest joined");
        assert_eq!(coalesced.detail, "Alice joined the party");
        assert_eq!(coalesced.tone, "success");
        assert_eq!(coalesced.timestamp_secs, 110);
        assert_eq!(coalesced.count, 2);
        assert!(!coalesced.read);

        // Marking a grouped entry read and then coalescing a new event marks it unread again.
        assert!(store.mark_read(&entry.id));
        assert_eq!(store.state().unread_count, 0);
        assert!(!store.mark_read(&entry.id));
        let third = store.record_event(
            &notification_event(3, 130, DomainEventKind::GuestOffline, "p-1", "Alice"),
            &preferences,
        );
        // Presence events use a different group key than join events; the read join entry stays
        // read while the new presence entry is unread.
        assert_eq!(third.state.items.len(), 2);
        assert_eq!(third.state.unread_count, 1);

        // A like within 60 seconds coalesces even past the generic 30 second window.
        let like_one = store.record_event(
            &notification_event(
                10,
                200,
                DomainEventKind::TrackLiked {
                    provider: "youtube".to_owned(),
                    source_id: "vid-1".to_owned(),
                    like_count: 1,
                },
                "p-2",
                "Bob",
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
            &preferences,
        );
        assert_eq!(like_one.state.items[0].group_key, "like:youtube:vid-1");
        let like_two = store.record_event(
            &notification_event(
                11,
                250,
                DomainEventKind::TrackUnliked {
                    provider: "youtube".to_owned(),
                    source_id: "vid-1".to_owned(),
                    like_count: 0,
                },
                "p-2",
                "Bob",
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
            &preferences,
        );
        let like_entry = &like_two.state.items[0];
        assert_eq!(like_entry.group_key, "like:youtube:vid-1");
        assert_eq!(like_entry.count, 2);
        assert_eq!(like_entry.kind, "track_unliked");
        assert_eq!(like_entry.title, "Track unliked");

        // A consecutive like group on the same track still coalesces beyond 60 seconds at head.
        let like_three = store.record_event(
            &notification_event(
                12,
                400,
                DomainEventKind::TrackLiked {
                    provider: "youtube".to_owned(),
                    source_id: "vid-1".to_owned(),
                    like_count: 1,
                },
                "p-3",
                "Carol",
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
            &preferences,
        );
        assert_eq!(like_three.state.items[0].count, 3);

        // Once another notification is on top and the 60 second window has passed, likes split.
        let unrelated = store.record_event(
            &notification_event(13, 600, DomainEventKind::GuestQuit, "p-9", "Dave"),
            &preferences,
        );
        assert_eq!(unrelated.state.items[0].group_key, "presence:p-9");
        let like_four = store.record_event(
            &notification_event(
                14,
                601,
                DomainEventKind::TrackLiked {
                    provider: "youtube".to_owned(),
                    source_id: "vid-1".to_owned(),
                    like_count: 2,
                },
                "p-4",
                "Erin",
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
            &preferences,
        );
        let like_entries: Vec<_> = like_four
            .state
            .items
            .iter()
            .filter(|entry| entry.group_key == "like:youtube:vid-1")
            .collect();
        assert_eq!(like_entries.len(), 2);
        assert_eq!(like_entries[0].count, 1);
        assert_eq!(like_entries[1].count, 3);

        // Like coalescing uses the 60 second window when the older like group is not at head.
        let like_five = store.record_event(
            &notification_event(
                15,
                630,
                DomainEventKind::TrackUnliked {
                    provider: "youtube".to_owned(),
                    source_id: "vid-1".to_owned(),
                    like_count: 1,
                },
                "p-4",
                "Erin",
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
            &preferences,
        );
        let head = &like_five.state.items[0];
        assert_eq!(head.group_key, "like:youtube:vid-1");
        assert_eq!(head.count, 2);
    }

    #[test]
    fn notification_store_applies_preferences_mute_and_toast_rules() {
        let muted = NotificationPreferences {
            master_muted: true,
            ..NotificationPreferences::default()
        };
        let mut store = NotificationStore::default();
        let update = store.record_event(
            &notification_event(1, 100, DomainEventKind::GuestJoinRequested, "p-1", "Alice"),
            &muted,
        );
        assert!(update.toast.is_none());
        assert_eq!(update.state.items.len(), 1);
        assert!(update.state.items[0].muted);
        assert_eq!(update.state.unread_count, 1);

        let category_muted = NotificationPreferences {
            likes: false,
            ..NotificationPreferences::default()
        };
        let skipped_category = store.record_event(
            &notification_event(
                2,
                101,
                DomainEventKind::TrackLiked {
                    provider: "youtube".to_owned(),
                    source_id: "vid-2".to_owned(),
                    like_count: 1,
                },
                "p-2",
                "Bob",
            )
            .with_track("youtube", "vid-2", Some("Other".to_owned())),
            &category_muted,
        );
        assert!(skipped_category.toast.is_none());
        assert!(skipped_category.state.items[0].muted);
        assert_eq!(skipped_category.state.items.len(), 2);

        let enabled = store.record_event(
            &notification_event(
                3,
                102,
                DomainEventKind::SkipVoteOpened {
                    playback_id: "pb-1".to_owned(),
                    eligible_voters: 2,
                },
                "p-2",
                "Bob",
            ),
            &category_muted,
        );
        let toast = enabled.toast.expect("enabled skip vote toast");
        assert_eq!(toast.category, "skip_votes");
        assert!(!enabled.state.items[0].muted);

        // Changing preferences rewrites the muted labels of existing history entries.
        let all_muted = NotificationPreferences {
            master_muted: true,
            ..NotificationPreferences::default()
        };
        assert!(store.apply_preferences(&all_muted));
        assert!(store.state().items.iter().all(|entry| entry.muted));
        assert!(!store.apply_preferences(&all_muted));
        assert!(store.apply_preferences(&NotificationPreferences::default()));
        assert!(store.state().items.iter().all(|entry| !entry.muted));
    }

    #[test]
    fn notification_store_bounds_history_and_keeps_unread_accounting_consistent() {
        let preferences = NotificationPreferences::default();
        let mut store = NotificationStore::default();
        for index in 0..105u64 {
            let event = notification_event(
                index + 1,
                1_000 + index,
                DomainEventKind::GuestJoinRequested,
                &format!("guest-{index}"),
                &format!("Guest {index}"),
            );
            store.record_event(&event, &preferences);
        }
        let state = store.state();
        assert_eq!(state.items.len(), MAX_NOTIFICATION_ENTRIES);
        assert_eq!(state.unread_count, MAX_NOTIFICATION_ENTRIES);
        assert!(
            !state
                .items
                .iter()
                .any(|entry| entry.group_key == "join:guest-0")
        );
        assert!(
            state
                .items
                .iter()
                .any(|entry| entry.group_key == "join:guest-104")
        );

        let newest_id = state.items[0].id.clone();
        assert!(store.mark_read(&newest_id));
        assert_eq!(store.state().unread_count, MAX_NOTIFICATION_ENTRIES - 1);
        assert!(store.mark_all_read());
        assert_eq!(store.state().unread_count, 0);

        // Coalescing a read entry makes it unread again without duplicating the entry.
        let coalesced = store.record_event(
            &notification_event(
                500,
                1_104,
                DomainEventKind::GuestJoinApproved,
                "guest-104",
                "Guest 104",
            ),
            &preferences,
        );
        assert_eq!(coalesced.state.items.len(), MAX_NOTIFICATION_ENTRIES);
        assert_eq!(coalesced.state.unread_count, 1);
        assert_eq!(coalesced.state.items[0].count, 2);

        // Dropping the oldest unread entry when the bound is exceeded decrements unread count.
        store.mark_all_read();
        assert_eq!(store.state().unread_count, 0);
        store.items.last_mut().expect("oldest entry").read = false;
        assert_eq!(store.state().unread_count, 1);
        for index in 0..MAX_NOTIFICATION_ENTRIES as u64 {
            let event = notification_event(
                1_000 + index,
                2_000 + index,
                DomainEventKind::GuestQuit,
                &format!("overflow-{index}"),
                &format!("Overflow {index}"),
            );
            store.record_event(&event, &preferences);
        }
        let overflowed = store.state();
        assert_eq!(overflowed.items.len(), MAX_NOTIFICATION_ENTRIES);
        assert_eq!(overflowed.unread_count, MAX_NOTIFICATION_ENTRIES);
        assert!(
            !overflowed
                .items
                .iter()
                .any(|entry| entry.group_key == "join:guest-104")
        );
        assert!(store.clear());
        assert!(store.state().items.is_empty());
        assert_eq!(store.state().unread_count, 0);
        assert!(!store.clear());
    }

    #[test]
    fn notification_history_persists_reloads_and_tolerates_corrupt_files() {
        let dir = temp_dir("notifications-file");
        let path = dir.join("nested").join("notifications.json");
        assert!(load_notifications_file(&path).is_empty());
        let preferences = NotificationPreferences::default();
        let mut store = NotificationStore::default();
        store.record_event(
            &notification_event(1, 100, DomainEventKind::GuestJoinRequested, "p-1", "Alice"),
            &preferences,
        );
        store.record_event(
            &notification_event(
                2,
                200,
                DomainEventKind::TrackLiked {
                    provider: "youtube".to_owned(),
                    source_id: "vid-1".to_owned(),
                    like_count: 1,
                },
                "p-2",
                "Bob",
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
            &preferences,
        );
        let expected = store.items.clone();
        save_notifications_file(&path, &expected).expect("save notifications");
        assert_eq!(load_notifications_file(&path), expected);
        let leftovers: Vec<_> = fs::read_dir(path.parent().expect("parent"))
            .expect("read notifications dir")
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".part"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );

        let restarted = NotificationStore::from_items(load_notifications_file(&path));
        assert_eq!(restarted.state().items, expected);
        assert_eq!(restarted.state().unread_count, 2);

        fs::write(&path, b"{broken").expect("write corrupt notifications");
        assert!(load_notifications_file(&path).is_empty());

        let oversized: Vec<NotificationEntry> = (0..150)
            .map(|index| NotificationEntry {
                id: format!("id-{index}"),
                event_id: index as u64,
                category: "guest_presence".to_owned(),
                kind: "guest_join_requested".to_owned(),
                group_key: format!("join:{index}"),
                title: "Join request".to_owned(),
                detail: format!("Guest {index} wants to join"),
                tone: "info".to_owned(),
                timestamp_secs: index as u64,
                read: index % 2 == 0,
                count: 1,
                muted: false,
            })
            .collect();
        save_notifications_file(&path, &oversized).expect("save oversized notifications");
        assert_eq!(
            load_notifications_file(&path).len(),
            MAX_NOTIFICATION_ENTRIES
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notification_pipeline_subscribes_to_party_event_bus_and_keeps_data_master_only() {
        let state = AppState::new();
        let dir = temp_dir("notifications-bus");
        let path = dir.join("notifications.json");
        state
            .notifications_path
            .set(path.clone())
            .expect("notifications path");
        let bus = {
            let party = state.party.lock().expect("party");
            party.event_bus()
        };
        let published = bus.publish(
            DomainEvent::new(1_700_000_000, DomainEventKind::GuestJoinRequested)
                .with_actor("p-42", Some("Alice".to_owned())),
        );
        assert!(published.id > 0);
        let notifications = state.notifications.lock().expect("notifications").state();
        assert_eq!(notifications.items.len(), 1);
        assert_eq!(notifications.unread_count, 1);
        assert_eq!(notifications.items[0].event_id, published.id);
        assert_eq!(notifications.items[0].kind, "guest_join_requested");
        assert!(path.exists(), "event subscriber should persist history");
        let persisted = load_notifications_file(&path);
        assert_eq!(persisted, notifications.items);

        let serialized = serde_json::to_value(&notifications).expect("serialize notifications");
        let item = &serialized["items"][0];
        for field in [
            "id",
            "event_id",
            "category",
            "kind",
            "group_key",
            "title",
            "detail",
            "tone",
            "timestamp_secs",
            "read",
            "count",
            "muted",
        ] {
            assert!(item.get(field).is_some(), "missing field {field}");
        }
        assert_eq!(serialized["unread_count"], 1);
        assert_eq!(item["category"], "guest_presence");
        assert_eq!(item["tone"], "info");

        let toast = NotificationToast {
            id: "toast-1".to_owned(),
            category: "likes".to_owned(),
            title: "Track liked".to_owned(),
            detail: "Alice liked Song".to_owned(),
            tone: "success".to_owned(),
        };
        let toast_json = serde_json::to_value(&toast).expect("serialize toast");
        assert_eq!(
            toast_json.as_object().expect("toast object").len(),
            5,
            "toast DTO must only expose id, category, title, detail and tone"
        );

        let snapshot = state.party.lock().expect("party").snapshot();
        let snapshot_json = serde_json::to_string(&snapshot).expect("serialize snapshot");
        assert!(!snapshot_json.contains("Join request"));
        assert!(!snapshot_json.contains("notifications"));
        let sync_view = party_server::GuestSyncView {
            server_instance_id: "server-instance-1".to_owned(),
            snapshot: snapshot.clone(),
            playback: party_server::GuestPlaybackView::default(),
            waveform: None,
            presence: Vec::new(),
            invite: party_server::GuestInviteView {
                lan_invite_url: "http://127.0.0.1:43123/join#token".to_owned(),
                public_invite_url: None,
                lan_qr_svg: "<svg/>".to_owned(),
                public_qr_svg: None,
            },
            relay: party_server::GuestRelayConfig::default(),
        };
        let sync_json = serde_json::to_string(&sync_view).expect("serialize sync view");
        assert!(!sync_json.contains("Join request"));
        assert!(!sync_json.contains("notification"));
        let runtime = runtime_status(&state).expect("runtime status");
        assert!(!runtime.preferred_port_fallback);
        assert_eq!(runtime.preferred_port, None);
        let runtime_json = serde_json::to_string(&runtime).expect("serialize runtime");
        assert!(!runtime_json.contains("Join request"));
        assert!(!runtime_json.contains("notifications"));
        assert!(runtime_json.contains("preferred_port_fallback"));
        assert!(runtime_json.contains("preferred_port"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn guest_server_config_uses_preferred_port_and_app_state_path() {
        let state = AppState::new();
        let config = guest_server_config(&state);
        assert_eq!(config.preferred_port, Some(43123));
        assert_eq!(config.state_path, None);

        let dir = temp_dir("guest-server-config");
        let path = dir.join("guest-server-state.json");
        state
            .guest_state_path
            .set(path.clone())
            .expect("guest state path");
        let configured = guest_server_config(&state);
        assert_eq!(configured.preferred_port, Some(43123));
        assert_eq!(configured.state_path, Some(path));

        let legacy: GuestServerConfig = serde_json::from_str(
            r#"{"bind_addr":"0.0.0.0","port":0,"enable_mdns":true,"advertised_host":null}"#,
        )
        .expect("legacy guest server config deserializes");
        assert_eq!(legacy.preferred_port, None);
        assert_eq!(legacy.state_path, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn runtime_status_dto_serializes_preferred_port_fallback_fields() {
        let dto = RuntimeStatusDto {
            active: true,
            guest_running: true,
            info: None,
            tunnel: TunnelStatus {
                active: false,
                public_url: None,
                provider: "test",
                error: None,
            },
            public_invite_url: None,
            public_qr_svg: None,
            error: None,
            preferred_port_fallback: true,
            preferred_port: Some(43123),
        };
        let value = serde_json::to_value(&dto).expect("serialize runtime status");
        assert_eq!(value["preferred_port_fallback"], true);
        assert_eq!(value["preferred_port"], 43123);
    }

    #[test]
    fn runtime_status_reflects_rotated_invite_token() {
        let party = Arc::new(Mutex::new(PartyService::new("Rotate Test")));
        let handle = GuestServer::start(
            party,
            GuestServerConfig {
                bind_addr: std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                port: 0,
                enable_mdns: false,
                advertised_host: Some("127.0.0.1".to_owned()),
                preferred_port: None,
                state_path: None,
            },
        )
        .expect("start guest server");
        let original = handle.info().invite_url.clone();
        let rotated = handle.rotate_invite_token().expect("rotate invite token");
        assert_ne!(rotated.lan_invite_url, original);
        let state = AppState::new();
        *state.guest_server.lock().expect("guest server") = Some(handle);
        let runtime = runtime_status(&state).expect("runtime status");
        let info = runtime.info.expect("guest server info");
        assert_eq!(info.invite_url, rotated.lan_invite_url);
        assert_eq!(info.qr_svg, rotated.lan_qr_svg);
        assert_eq!(info.preferred_port, None);
        assert!(!runtime.preferred_port_fallback);
        state
            .guest_server
            .lock()
            .expect("guest server")
            .take()
            .expect("handle")
            .shutdown();
    }

    fn seed_persisted_party(state: &AppState) -> party_core::ParticipantId {
        let host = state.host_participant.clone();
        let mut party = state.party.lock().expect("party");
        party.set_join_policy(party_core::JoinPolicy::ApprovalRequired);
        let alice = party.request_join("Alice").expect("alice request");
        party
            .approve_join(&alice.participant)
            .expect("approve alice");
        let _waiting = party.request_join("Waiting").expect("pending join");
        party
            .submit_external_proposal(&host, "Resume Track", "youtube", "resume-vid")
            .expect("current proposal");
        party
            .submit_external_proposal(&alice.participant, "Alice Next", "youtube", "alice-vid")
            .expect("queued proposal");
        party.set_track_artist("youtube", "resume-vid", "Resume Artist");
        party.set_track_availability("youtube", "resume-vid", true, Some("cache"));
        party.start_next_round().expect("round");
        party.next_turn().expect("turn").expect("playing");
        alice.participant
    }

    #[test]
    fn party_session_persists_and_restores_room_and_up_next_through_sqlite() {
        let dir = temp_dir("party-session-db");
        let db = PartyDb::open_quarantine(&dir.join(db::DB_FILE_NAME))
            .expect("open db")
            .db;
        let state = AppState::new();
        assert!(state.db.set(Arc::clone(&db)).is_ok());
        let alice = seed_persisted_party(&state);

        persist_party_session(&state);
        let raw = db
            .get_meta(PARTY_SESSION_META_KEY)
            .expect("read meta")
            .expect("persisted session");
        assert!(raw.contains("Resume Track"));
        assert!(raw.contains("Alice Next"));

        let restored = AppState::new();
        assert!(restored.db.set(Arc::clone(&db)).is_ok());
        restore_party_session(&restored);
        let snapshot = current_party_snapshot(&restored).expect("snapshot");
        assert_eq!(snapshot.party_name, "Party Player");
        assert_eq!(
            snapshot.join_policy,
            party_core::JoinPolicy::ApprovalRequired
        );
        let member_names: Vec<&str> = snapshot
            .members
            .iter()
            .map(|member| member.display_name.as_str())
            .collect();
        assert_eq!(member_names, vec!["Host", "Alice"]);
        assert_eq!(snapshot.pending_joins.len(), 1);
        assert_eq!(snapshot.pending_joins[0].display_name, "Waiting");
        let current = snapshot.current_playback.expect("current playback");
        assert_eq!(current.title, "Resume Track");
        assert_eq!(current.artist.as_deref(), Some("Resume Artist"));
        assert_eq!(snapshot.pending_proposals.len(), 1);
        assert_eq!(snapshot.pending_proposals[0].title, "Alice Next");
        assert_eq!(snapshot.pending_proposals[0].participant, alice);
        assert!(!snapshot.pending_proposals[0].auto_filled);

        // Corrupt payloads fall back to a clean host room instead of crashing.
        db.set_meta(PARTY_SESSION_META_KEY, "{not-json")
            .expect("write corrupt");
        let broken = AppState::new();
        assert!(broken.db.set(Arc::clone(&db)).is_ok());
        restore_party_session(&broken);
        let clean = current_party_snapshot(&broken).expect("clean snapshot");
        assert_eq!(clean.members.len(), 1);
        assert!(clean.members[0].is_host);
        assert!(clean.pending_joins.is_empty());
        assert!(clean.pending_proposals.is_empty());
        assert!(clean.current_playback.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_new_room_clears_party_persists_and_revokes_guest_sessions() {
        let dir = temp_dir("new-room-reset");
        let db = PartyDb::open_quarantine(&dir.join(db::DB_FILE_NAME))
            .expect("open db")
            .db;
        let state = AppState::new();
        assert!(state.db.set(Arc::clone(&db)).is_ok());
        let _alice = seed_persisted_party(&state);

        let handle = GuestServer::start(
            Arc::clone(&state.party),
            GuestServerConfig {
                bind_addr: std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                port: 0,
                enable_mdns: false,
                advertised_host: Some("127.0.0.1".to_owned()),
                preferred_port: None,
                state_path: Some(dir.join("guest-server-state.json")),
            },
        )
        .expect("guest server");
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(10)))
            .build()
            .into();
        let token = handle
            .info()
            .invite_url
            .split_once('#')
            .expect("invite token")
            .1
            .to_owned();
        let session_response = agent
            .post(&format!("{}/api/session", handle.info().local_url))
            .header("Content-Type", "application/json")
            .send(format!(r#"{{"token":"{token}"}}"#))
            .expect("create session");
        assert_eq!(session_response.status().as_u16(), 200);
        let cookie = session_response
            .headers()
            .get("set-cookie")
            .and_then(|value| value.to_str().ok())
            .expect("cookie")
            .split(';')
            .next()
            .expect("cookie pair")
            .to_owned();
        let status_before = agent
            .get(&format!("{}/api/state", handle.info().local_url))
            .header("Cookie", &cookie)
            .call()
            .expect("state before")
            .status()
            .as_u16();
        assert_eq!(status_before, 200);
        let local_url = handle.info().local_url.clone();
        *state.guest_server.lock().expect("guest server") = Some(handle);
        state.monitor.lock().expect("monitor").auto_fill_armed = true;

        let snapshot =
            tauri::async_runtime::block_on(start_new_room_inner(&state)).expect("start new room");
        assert_eq!(snapshot.members.len(), 1);
        assert!(snapshot.members[0].is_host);
        assert!(snapshot.pending_joins.is_empty());
        assert!(snapshot.pending_proposals.is_empty());
        assert!(snapshot.current_playback.is_none());
        assert!(snapshot.skip.is_none());
        {
            let monitor = state.monitor.lock().expect("monitor");
            assert!(!monitor.auto_fill_armed);
            assert!(monitor.was_queue_empty);
        }

        let status_after = agent
            .get(&format!("{local_url}/api/state"))
            .header("Cookie", &cookie)
            .call()
            .expect("state after")
            .status()
            .as_u16();
        assert_eq!(status_after, 401, "new room revokes guest sessions");

        let raw = db
            .get_meta(PARTY_SESSION_META_KEY)
            .expect("read meta")
            .expect("persisted reset");
        let _: party_node::PersistedPartySession =
            serde_json::from_str(&raw).expect("persisted json");
        assert!(!raw.contains("Alice"));
        let restarted = AppState::new();
        assert!(restarted.db.set(Arc::clone(&db)).is_ok());
        restore_party_session(&restarted);
        let restored = current_party_snapshot(&restarted).expect("snapshot");
        assert_eq!(restored.members.len(), 1);
        assert!(restored.pending_proposals.is_empty());
        assert!(restored.current_playback.is_none());
        // Run normal queue housekeeping: an empty new room must stay empty.
        handle_queue_state(&state, &snapshot);
        assert!(
            current_party_snapshot(&state)
                .expect("snapshot")
                .pending_proposals
                .is_empty()
        );

        state
            .guest_server
            .lock()
            .expect("guest server")
            .take()
            .expect("handle")
            .shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deliberate_party_stop_revokes_sessions_while_transient_shutdown_preserves_them() {
        fn start_loopback_server(state_path: &Path) -> GuestServerHandle {
            let party = Arc::new(Mutex::new(PartyService::new("Room Reliability Test")));
            GuestServer::start(
                party,
                GuestServerConfig {
                    bind_addr: std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                    port: 0,
                    enable_mdns: false,
                    advertised_host: Some("127.0.0.1".to_owned()),
                    preferred_port: None,
                    state_path: Some(state_path.to_path_buf()),
                },
            )
            .expect("start guest server")
        }

        fn test_agent() -> ureq::Agent {
            party_media::shared_http_agent(party_media::HttpProfile::Control).clone()
        }

        fn create_session(agent: &ureq::Agent, handle: &GuestServerHandle) -> String {
            let token = handle
                .info()
                .invite_url
                .split_once('#')
                .expect("invite token fragment")
                .1
                .to_owned();
            let response = agent
                .post(&format!("{}/api/session", handle.info().local_url))
                .header("Content-Type", "application/json")
                .send(format!(r#"{{"token":"{token}"}}"#))
                .expect("POST /api/session");
            assert_eq!(response.status(), 200);
            let set_cookie = response
                .headers()
                .get("set-cookie")
                .and_then(|value| value.to_str().ok())
                .expect("Set-Cookie header")
                .to_owned();
            set_cookie
                .split(';')
                .next()
                .expect("cookie pair")
                .trim()
                .to_owned()
        }

        fn state_status(agent: &ureq::Agent, handle: &GuestServerHandle, cookie: &str) -> u16 {
            agent
                .get(&format!("{}/api/state", handle.info().local_url))
                .header("Cookie", cookie)
                .call()
                .expect("GET /api/state")
                .status()
                .as_u16()
        }

        let dir = temp_dir("guest-stop-vs-restart");
        let state_path = dir.join("guest-server-state.json");
        let agent = test_agent();

        let handle = start_loopback_server(&state_path);
        let cookie = create_session(&agent, &handle);
        assert_eq!(state_status(&agent, &handle, &cookie), 200);

        // App exit is a transient shutdown: sessions and state survive a restart.
        let transient_state = AppState::new();
        *transient_state.guest_server.lock().expect("guest server") = Some(handle);
        cleanup_on_exit(&transient_state);
        assert!(
            transient_state
                .guest_server
                .lock()
                .expect("guest server")
                .is_none()
        );
        assert!(state_path.exists());
        let restarted = start_loopback_server(&state_path);
        assert_eq!(
            state_status(&agent, &restarted, &cookie),
            200,
            "transient shutdown must preserve persisted guest sessions"
        );

        // Deliberately stopping the party revokes persisted sessions and closes guests with 4001.
        let deliberate_state = AppState::new();
        *deliberate_state.guest_server.lock().expect("guest server") = Some(restarted);
        tauri::async_runtime::block_on(stop_party_inner(&deliberate_state)).expect("stop party");
        assert!(
            deliberate_state
                .guest_server
                .lock()
                .expect("guest server")
                .is_none()
        );
        let after_stop = start_loopback_server(&state_path);
        assert_eq!(
            state_status(&agent, &after_stop, &cookie),
            401,
            "deliberate party stop must revoke persisted guest sessions"
        );
        after_stop.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_git_branch_limits_length_and_characters() {
        assert_eq!(
            sanitize_git_branch(" feature/019-roadmap ").as_deref(),
            Some("feature/019-roadmap")
        );
        assert_eq!(sanitize_git_branch("/"), None);
        assert_eq!(
            sanitize_git_branch("bad branch name"),
            Some("bad-branch-name".to_owned())
        );
        let long = "a".repeat(120);
        assert_eq!(
            sanitize_git_branch(&long).map(|branch| branch.len()),
            Some(64)
        );
    }

    use std::sync::atomic::AtomicUsize;

    type TestSearchFn =
        Box<dyn Fn(&str, Option<&str>, usize) -> Result<SearchPage, String> + Send + Sync>;
    type TestSuggestionFn =
        Box<dyn Fn(&str) -> Result<Vec<ProviderSuggestionItem>, String> + Send + Sync>;
    type TestQualityFn = Box<dyn Fn(&str) -> Result<QualityInfo, String> + Send + Sync>;

    #[derive(Default)]
    struct TestBackend {
        search_fn: Option<TestSearchFn>,
        suggestion_fn: Option<TestSuggestionFn>,
        quality_fn: Option<TestQualityFn>,
    }

    impl TestBackend {
        fn new() -> Self {
            Self::default()
        }

        fn search(
            mut self,
            f: impl Fn(&str, Option<&str>, usize) -> Result<SearchPage, String> + Send + Sync + 'static,
        ) -> Self {
            self.search_fn = Some(Box::new(f));
            self
        }

        fn suggestions(
            mut self,
            f: impl Fn(&str) -> Result<Vec<ProviderSuggestionItem>, String> + Send + Sync + 'static,
        ) -> Self {
            self.suggestion_fn = Some(Box::new(f));
            self
        }

        fn quality(
            mut self,
            f: impl Fn(&str) -> Result<QualityInfo, String> + Send + Sync + 'static,
        ) -> Self {
            self.quality_fn = Some(Box::new(f));
            self
        }

        fn install(self, state: &AppState, provider: &str) {
            state.discovery.set_test_backend(provider, Arc::new(self));
        }
    }

    impl DiscoveryBackend for TestBackend {
        fn search_page(
            &self,
            query: &str,
            cursor: Option<&str>,
            limit: usize,
        ) -> Result<SearchPage, String> {
            match &self.search_fn {
                Some(f) => f(query, cursor, limit),
                None => Ok(SearchPage {
                    results: Vec::new(),
                    next_cursor: None,
                }),
            }
        }

        fn suggestions(&self, query: &str) -> Result<Vec<ProviderSuggestionItem>, String> {
            match &self.suggestion_fn {
                Some(f) => f(query),
                None => Ok(Vec::new()),
            }
        }

        fn quality_summary(&self, source_id: &str) -> Result<QualityInfo, String> {
            match &self.quality_fn {
                Some(f) => f(source_id),
                None => Err("unsupported".to_owned()),
            }
        }
    }

    fn discovery_test_state(tag: &str) -> (AppState, PathBuf) {
        let dir = temp_dir(&format!("discovery-{tag}"));
        let state = AppState::new();
        let audio = dir.join("audio");
        fs::create_dir_all(&audio).expect("create audio cache dir");
        state.cache_dir.set(audio).expect("cache dir once");
        state
            .discovery_cache_dir
            .set(dir.join("discovery"))
            .expect("discovery dir once");
        {
            let mut health = lock_provider_health(&state);
            health.soundcloud.available = false;
        }
        (state, dir)
    }

    fn enable_test_provider(state: &AppState, provider: &str) {
        let mut health = lock_provider_health(state);
        match provider {
            "youtube" => health.youtube.recover(),
            "soundcloud" => health.soundcloud.recover(),
            _ => {}
        }
    }

    fn set_discovery_test_clock(state: &AppState, now: Arc<AtomicU64>) {
        let now = Arc::clone(&now);
        state
            .discovery
            .set_clock(Arc::new(move || now.load(Ordering::SeqCst)));
    }

    fn sample_search_result(
        provider: &str,
        source_id: &str,
        title: &str,
        artist: Option<&str>,
        duration: Option<u64>,
    ) -> SearchResult {
        SearchResult {
            provider: provider.to_owned(),
            source_id: source_id.to_owned(),
            title: title.to_owned(),
            author: artist.map(str::to_owned),
            artist: artist.map(str::to_owned),
            duration_secs: duration,
            url: None,
            thumbnail_url: None,
            album: None,
            album_artist: None,
            track_number: None,
            year: None,
            quality_hint: None,
        }
    }

    #[test]
    fn shared_music_url_extraction_accepts_only_provider_tracks() {
        assert_eq!(
            extract_shared_music_url("https://www.youtube.com/watch?v=A2VpR8HahKc"),
            Some("https://www.youtube.com/watch?v=A2VpR8HahKc".to_owned())
        );
        assert_eq!(
            extract_shared_music_url("Listen: https://youtu.be/A2VpR8HahKc, enjoy!"),
            Some("https://youtu.be/A2VpR8HahKc".to_owned())
        );
        assert_eq!(
            extract_shared_music_url("https://soundcloud.com/artist-one/modern-track?utm=1"),
            Some("https://soundcloud.com/artist-one/modern-track?utm=1".to_owned())
        );
        assert_eq!(
            extract_shared_music_url("https://example.com/watch?v=A2VpR8HahKc"),
            None
        );
        assert_eq!(extract_shared_music_url("nothing to share"), None);
    }

    fn high_test_quality(bits: u32) -> QualityInfo {
        QualityInfo {
            tier: party_media::QualityTier::High,
            codec: Some("opus".to_owned()),
            container: Some("webm".to_owned()),
            bitrate_kbps: Some(bits),
            sample_rate_hz: None,
            bit_depth: None,
            channels: None,
            protocol: None,
        }
    }

    #[test]
    fn discovery_search_paginates_beyond_120_without_duplicates() {
        let (state, dir) = discovery_test_state("pagination");
        let results: Arc<Vec<SearchResult>> = Arc::new(
            (0..150)
                .map(|index| {
                    sample_search_result(
                        "youtube",
                        &format!("vid{index:04}"),
                        &format!("Track {index:04}"),
                        None,
                        Some(180),
                    )
                })
                .collect(),
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let backend_results = Arc::clone(&results);
        let backend_calls = Arc::clone(&calls);
        TestBackend::new()
            .search(move |_query, cursor, limit| {
                backend_calls.fetch_add(1, Ordering::SeqCst);
                let offset = cursor
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(0);
                let end = offset.saturating_add(limit).min(backend_results.len());
                let page_results = backend_results[offset.min(end)..end].to_vec();
                let next_cursor = (end < backend_results.len()).then(|| end.to_string());
                Ok(SearchPage {
                    results: page_results,
                    next_cursor,
                })
            })
            .install(&state, "youtube");

        let mut cursor: Option<String> = None;
        let mut seen_sources = HashSet::new();
        let mut total = 0_usize;
        let mut pages = 0_usize;
        loop {
            let page = search_music_page_inner(
                &state.discovery,
                "track".to_owned(),
                cursor.clone(),
                Some(20),
                None,
            )
            .expect("search page");
            pages += 1;
            assert!(pages < 20, "pagination must terminate");
            for item in &page.results {
                assert!(
                    seen_sources.insert(item.source_id.clone()),
                    "duplicate row across pages: {}",
                    item.source_id
                );
            }
            total += page.results.len();
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(total, 150);
        assert!(total > 120);
        assert_eq!(pages, 8);
        assert!(calls.load(Ordering::SeqCst) <= 12);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_merge_prefers_cached_primary_and_retains_best_quality() {
        let (state, dir) = discovery_test_state("merge");
        enable_test_provider(&state, "soundcloud");
        let audio = state.cache_dir.get().expect("audio dir").clone();
        fs::write(audio.join("dQw4w9WgXcQ.webm"), b"cached").expect("write cached audio");

        TestBackend::new()
            .search(|_query, _cursor, _limit| {
                Ok(SearchPage {
                    results: vec![sample_search_result(
                        "youtube",
                        "dQw4w9WgXcQ",
                        "Deja Vu (Official Video)",
                        Some("Artist - Topic"),
                        Some(200),
                    )],
                    next_cursor: None,
                })
            })
            .install(&state, "youtube");
        TestBackend::new()
            .search(|_query, _cursor, _limit| {
                let mut result =
                    sample_search_result("soundcloud", "99", "Déjà Vu", Some("Artist"), Some(201));
                result.quality_hint = Some(high_test_quality(160));
                Ok(SearchPage {
                    results: vec![result],
                    next_cursor: None,
                })
            })
            .install(&state, "soundcloud");

        let page =
            search_music_page_inner(&state.discovery, "deja vu".to_owned(), None, Some(5), None)
                .expect("search");
        assert_eq!(page.results.len(), 1);
        let item = &page.results[0];
        assert_eq!(item.provider, "youtube");
        assert_eq!(item.source_id, "dQw4w9WgXcQ");
        assert!(item.cached);
        assert_eq!(item.origin.as_deref(), Some("cache"));
        assert!(!item.local);
        assert_eq!(item.sources.len(), 2);
        assert_eq!(
            item.sources
                .iter()
                .find(|source| source.provider == "soundcloud")
                .and_then(|source| source.quality.as_ref())
                .and_then(|quality| quality.bitrate_kbps),
            Some(160)
        );
        assert_eq!(
            item.quality
                .as_ref()
                .and_then(|quality| quality.bitrate_kbps),
            Some(160)
        );
        assert!(!item.merge_key.is_empty());
        assert!(item.album.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_cursor_errors_repeated_cursor_and_ttl_recover() {
        let (state, dir) = discovery_test_state("cursor");
        let now = Arc::new(AtomicU64::new(1_000));
        set_discovery_test_clock(&state, Arc::clone(&now));
        let calls = Arc::new(AtomicUsize::new(0));
        let backend_calls = Arc::clone(&calls);
        TestBackend::new()
            .search(move |query, cursor, _limit| {
                let call = backend_calls.fetch_add(1, Ordering::SeqCst) + 1;
                if query == "loop" {
                    return Ok(SearchPage {
                        results: vec![sample_search_result(
                            "youtube",
                            &format!("loop{call}"),
                            &format!("Loop Track {call}"),
                            None,
                            Some(120),
                        )],
                        next_cursor: Some("same".to_owned()),
                    });
                }
                if cursor.is_some() {
                    return Ok(SearchPage {
                        results: vec![sample_search_result(
                            "youtube",
                            &format!("page{call}"),
                            "Page Result",
                            Some("Artist"),
                            Some(120),
                        )],
                        next_cursor: Some("same".to_owned()),
                    });
                }
                Ok(SearchPage {
                    results: vec![sample_search_result(
                        "youtube",
                        &format!("first{call}"),
                        "First Result",
                        Some("Artist"),
                        Some(120),
                    )],
                    next_cursor: Some(format!("next-{call}")),
                })
            })
            .install(&state, "youtube");

        // Repeated provider cursor is detected and does not loop forever.
        let first_page =
            search_music_page_inner(&state.discovery, "loop".to_owned(), None, Some(1), None)
                .expect("loop first page");
        let loop_cursor = first_page.next_cursor.clone().expect("loop cursor");
        let calls_before = calls.load(Ordering::SeqCst);
        let second_page = search_music_page_inner(
            &state.discovery,
            "loop".to_owned(),
            Some(loop_cursor),
            Some(1),
            None,
        )
        .expect("loop second page");
        assert_eq!(second_page.results.len(), 1);
        assert!(second_page.next_cursor.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), calls_before + 1);

        // Malformed, mismatched, evicted and expired cursors are structured errors.
        let page =
            search_music_page_inner(&state.discovery, "alpha".to_owned(), None, Some(1), None)
                .expect("alpha page");
        let alpha_cursor = page.next_cursor.expect("alpha cursor");

        let malformed = search_music_page_inner(
            &state.discovery,
            "alpha".to_owned(),
            Some("%%%not-base64%%%".to_owned()),
            Some(1),
            None,
        )
        .expect_err("malformed cursor");
        assert_eq!(malformed.code, "invalid_cursor");

        let mismatched = search_music_page_inner(
            &state.discovery,
            "beta".to_owned(),
            Some(alpha_cursor.clone()),
            Some(1),
            None,
        )
        .expect_err("query mismatch cursor");
        assert_eq!(mismatched.code, "cursor_expired");

        let artist_mismatch = search_music_page_inner(
            &state.discovery,
            "alpha".to_owned(),
            Some(alpha_cursor.clone()),
            Some(1),
            Some("Artist".to_owned()),
        )
        .expect_err("artist mismatch cursor");
        assert_eq!(artist_mismatch.code, "cursor_expired");

        state.discovery.clear_search_cache_for_tests();
        let evicted = search_music_page_inner(
            &state.discovery,
            "alpha".to_owned(),
            Some(alpha_cursor),
            Some(1),
            None,
        )
        .expect_err("evicted cursor");
        assert_eq!(evicted.code, "cursor_expired");

        let page =
            search_music_page_inner(&state.discovery, "alpha".to_owned(), None, Some(1), None)
                .expect("alpha page before ttl");
        let ttl_cursor = page.next_cursor.expect("ttl cursor");
        now.store(
            1_000 + DISCOVERY_SEARCH_CACHE_TTL_SECS + 1,
            Ordering::SeqCst,
        );
        let expired = search_music_page_inner(
            &state.discovery,
            "alpha".to_owned(),
            Some(ttl_cursor),
            Some(1),
            None,
        )
        .expect_err("ttl cursor");
        assert_eq!(expired.code, "cursor_expired");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_search_cache_evicts_lru_state() {
        let (state, dir) = discovery_test_state("lru");
        let calls = Arc::new(AtomicUsize::new(0));
        let backend_calls = Arc::clone(&calls);
        TestBackend::new()
            .search(move |query, _cursor, _limit| {
                let call = backend_calls.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(SearchPage {
                    results: vec![sample_search_result(
                        "youtube",
                        &format!("vid{call}"),
                        &format!("Result {query}"),
                        Some("Artist"),
                        Some(120),
                    )],
                    next_cursor: Some("more".to_owned()),
                })
            })
            .install(&state, "youtube");
        let first_page =
            search_music_page_inner(&state.discovery, "q0".to_owned(), None, Some(1), None)
                .expect("first query");
        let first_cursor = first_page.next_cursor.expect("first cursor");
        for index in 1..DISCOVERY_SEARCH_CACHE_MAX_STATES {
            let _ =
                search_music_page_inner(&state.discovery, format!("q{index}"), None, Some(1), None)
                    .expect("query state");
        }
        // Inserting one more state beyond the 64-state LRU budget evicts the oldest state.
        let _ = search_music_page_inner(
            &state.discovery,
            format!("q{}", DISCOVERY_SEARCH_CACHE_MAX_STATES),
            None,
            Some(1),
            None,
        )
        .expect("extra query");
        let error = search_music_page_inner(
            &state.discovery,
            "q0".to_owned(),
            Some(first_cursor),
            Some(1),
            None,
        )
        .expect_err("evicted lru cursor");
        assert_eq!(error.code, "cursor_expired");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            DISCOVERY_SEARCH_CACHE_MAX_STATES + 1
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_inflight_coalesces_identical_concurrent_requests() {
        let (state, dir) = discovery_test_state("inflight");
        let calls = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
        let started_tx = Mutex::new(Some(started_tx));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let backend_calls = Arc::clone(&calls);
        let backend_gate = Arc::clone(&gate);
        TestBackend::new()
            .search(move |_query, _cursor, _limit| {
                backend_calls.fetch_add(1, Ordering::SeqCst);
                if let Some(sender) = lock_unpoison(&started_tx).take() {
                    let _ = sender.send(());
                }
                let (released, ready) = &*backend_gate;
                let mut flag = lock_unpoison(released);
                while !*flag {
                    flag = ready
                        .wait(flag)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
                drop(flag);
                Ok(SearchPage {
                    results: vec![sample_search_result(
                        "youtube",
                        "vid100",
                        "Coalesced Song",
                        Some("Artist"),
                        Some(100),
                    )],
                    next_cursor: None,
                })
            })
            .install(&state, "youtube");

        let first_state = state.clone();
        let first = std::thread::spawn(move || {
            search_music_page_inner(
                &first_state.discovery,
                "coalesce".to_owned(),
                None,
                Some(5),
                None,
            )
        });
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("provider started");
        let second_state = state.clone();
        let second = std::thread::spawn(move || {
            search_music_page_inner(
                &second_state.discovery,
                "coalesce".to_owned(),
                None,
                Some(5),
                None,
            )
        });
        std::thread::sleep(Duration::from_millis(250));
        {
            let (released, ready) = &*gate;
            *lock_unpoison(released) = true;
            ready.notify_all();
        }
        let first_page = first.join().expect("first thread").expect("first result");
        let second_page = second
            .join()
            .expect("second thread")
            .expect("second result");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(first_page.results.len(), 1);
        assert_eq!(second_page.results.len(), 1);
        assert_eq!(
            first_page.results[0].source_id,
            second_page.results[0].source_id
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_structured_suggestions_use_cache_and_artist_metadata() {
        let (state, dir) = discovery_test_state("suggestions");
        let mut history_entry = sample_history_entry(1);
        history_entry.artist = Some("Daft Punk".to_owned());
        history_entry.provider = "soundcloud".to_owned();
        history_entry.cached = true;
        history_entry.origin = Some("cache".to_owned());
        *state.history.lock().expect("history") = vec![history_entry];
        let calls = Arc::new(AtomicUsize::new(0));
        let backend_calls = Arc::clone(&calls);
        TestBackend::new()
            .suggestions(move |_query| {
                backend_calls.fetch_add(1, Ordering::SeqCst);
                Ok(vec![
                    ProviderSuggestionItem {
                        text: "Daft Punk".to_owned(),
                        is_artist: true,
                    },
                    ProviderSuggestionItem {
                        text: "daft punk live".to_owned(),
                        is_artist: false,
                    },
                ])
            })
            .install(&state, "youtube");

        let suggestions = state
            .discovery
            .suggestions_structured("daft", 8)
            .expect("suggestions");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let artist = suggestions
            .iter()
            .find(|item| item.kind == "artist" && item.text == "Daft Punk")
            .expect("artist suggestion");
        assert!(artist.cached);
        assert!(!artist.local);
        assert_eq!(artist.provider.as_deref(), Some("soundcloud"));
        assert!(artist.icon_url.is_none());
        assert!(
            suggestions
                .iter()
                .any(|item| item.kind == "query" && item.text == "daft punk live")
        );
        assert!(suggestions.len() <= 8);

        let cached = state
            .discovery
            .suggestions_structured("daft", 8)
            .expect("cached suggestions");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "second call hits cache");
        assert!(!cached.is_empty());

        let artist_cache_path = dir.join("discovery").join("artist-cache.json");
        let cache_text = fs::read_to_string(&artist_cache_path).expect("artist cache file");
        assert!(!cache_text.contains("http"));
        let cache_json: serde_json::Value =
            serde_json::from_str(&cache_text).expect("artist cache json");
        assert_eq!(cache_json["version"].as_u64(), Some(1));
        assert!(
            cache_json["entries"]
                .as_array()
                .expect("entries")
                .iter()
                .any(|entry| entry["key"] == "daft punk")
        );

        let resolved = state
            .discovery
            .resolve_artist_metadata("Daft Punk")
            .expect("resolve artist");
        assert!(!resolved.negative);
        assert!(resolved.providers.contains(&"soundcloud".to_owned()));
        let negative = state
            .discovery
            .resolve_artist_metadata("Unknown Artist")
            .expect("negative artist");
        assert!(negative.negative);
        assert!(negative.providers.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_suggestions_merge_local_history_and_youtube_providers() {
        let (state, dir) = discovery_test_state("suggestions-merge-providers");
        let mut history_entry = sample_history_entry(1);
        history_entry.artist = Some("ODGPROD".to_owned());
        history_entry.provider = "soundcloud".to_owned();
        history_entry.cached = true;
        history_entry.origin = Some("cache".to_owned());
        *state.history.lock().expect("history") = vec![history_entry];
        lock_unpoison(&state.discovery.recent_authors).insert(
            normalize_artist_key("ODGPROD"),
            RecentAuthorInfo {
                display_name: "ODGPROD".to_owned(),
                provider: "local".to_owned(),
                cached: false,
                local: true,
            },
        );
        TestBackend::new()
            .suggestions(|_query| {
                Ok(vec![ProviderSuggestionItem {
                    text: "ODGPROD - Topic".to_owned(),
                    is_artist: true,
                }])
            })
            .install(&state, "youtube");

        let suggestions = state
            .discovery
            .suggestions_structured("odg", 8)
            .expect("suggestions");
        let artists: Vec<_> = suggestions
            .iter()
            .filter(|item| item.kind == "artist")
            .collect();
        assert_eq!(artists.len(), 1);
        let artist = artists[0];
        assert_eq!(artist.text, "ODGPROD");
        assert_eq!(artist.artist.as_deref(), Some("ODGPROD"));
        assert_eq!(artist.provider.as_deref(), Some("soundcloud"));
        assert_eq!(
            artist.providers,
            vec![
                "soundcloud".to_owned(),
                "local".to_owned(),
                "youtube".to_owned()
            ]
        );
        assert!(artist.cached);
        assert!(artist.local);
        assert!(artist.icon_url.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_suggestions_reserve_room_for_youtube_before_local_fill() {
        let (state, dir) = discovery_test_state("suggestions-reserve-youtube");
        let history: Vec<_> = (0..8)
            .map(|index| {
                let mut entry = sample_history_entry(index + 1);
                entry.artist = Some(format!("Alpha {index}"));
                entry.provider = "soundcloud".to_owned();
                entry
            })
            .collect();
        *state.history.lock().expect("history") = history;
        TestBackend::new()
            .suggestions(|_query| {
                Ok(vec![
                    ProviderSuggestionItem {
                        text: "Alpha YouTube".to_owned(),
                        is_artist: true,
                    },
                    ProviderSuggestionItem {
                        text: "alpha live".to_owned(),
                        is_artist: false,
                    },
                ])
            })
            .install(&state, "youtube");

        let suggestions = state
            .discovery
            .suggestions_structured("alpha", 8)
            .expect("suggestions");
        assert_eq!(suggestions.len(), 8);
        let youtube_artist = suggestions
            .iter()
            .find(|item| item.kind == "artist" && item.text == "Alpha YouTube")
            .expect("YouTube artist suggestion");
        assert_eq!(youtube_artist.provider.as_deref(), Some("youtube"));
        assert!(youtube_artist.providers.contains(&"youtube".to_owned()));
        assert!(
            suggestions
                .iter()
                .any(|item| item.kind == "query" && item.text == "alpha live")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_suggestions_youtube_query_merges_known_artist_provider() {
        let (state, dir) = discovery_test_state("suggestions-youtube-query-merge");
        let mut history_entry = sample_history_entry(1);
        history_entry.artist = Some("ODGPROD".to_owned());
        history_entry.provider = "soundcloud".to_owned();
        history_entry.cached = true;
        *state.history.lock().expect("history") = vec![history_entry];
        TestBackend::new()
            .suggestions(|_query| {
                Ok(vec![ProviderSuggestionItem {
                    text: "odgprod".to_owned(),
                    is_artist: false,
                }])
            })
            .install(&state, "youtube");

        let suggestions = state
            .discovery
            .suggestions_structured("odg", 8)
            .expect("suggestions");
        assert_eq!(suggestions.len(), 1);
        let artist = &suggestions[0];
        assert_eq!(artist.kind, "artist");
        assert_eq!(artist.text, "ODGPROD");
        assert_eq!(artist.provider.as_deref(), Some("soundcloud"));
        assert_eq!(
            artist.providers,
            vec!["soundcloud".to_owned(), "youtube".to_owned()]
        );
        assert!(artist.cached);
        assert!(suggestions.iter().all(|item| item.kind != "query"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_suggestions_youtube_query_merges_pending_history_artist() {
        let (state, dir) = discovery_test_state("suggestions-youtube-query-pending-merge");
        let mut history = Vec::new();
        for index in 0..3 {
            let mut entry = sample_history_entry(index + 1);
            entry.artist = Some(format!("Other {index}"));
            entry.provider = "soundcloud".to_owned();
            history.push(entry);
        }
        let mut odg = sample_history_entry(10);
        odg.artist = Some("ODGPROD".to_owned());
        odg.provider = "soundcloud".to_owned();
        odg.cached = true;
        history.push(odg);
        *state.history.lock().expect("history") = history;
        lock_unpoison(&state.discovery.recent_authors).insert(
            normalize_artist_key("ODGPROD"),
            RecentAuthorInfo {
                display_name: "ODGPROD".to_owned(),
                provider: "local".to_owned(),
                cached: false,
                local: true,
            },
        );
        TestBackend::new()
            .suggestions(|_query| {
                Ok(vec![ProviderSuggestionItem {
                    text: "ODGPROD".to_owned(),
                    is_artist: false,
                }])
            })
            .install(&state, "youtube");

        let suggestions = state
            .discovery
            .suggestions_structured("o", 8)
            .expect("suggestions");
        let artist = suggestions
            .iter()
            .find(|item| item.kind == "artist" && item.text == "ODGPROD")
            .expect("ODGPROD artist suggestion");
        assert_eq!(artist.provider.as_deref(), Some("soundcloud"));
        assert_eq!(
            artist.providers,
            vec![
                "soundcloud".to_owned(),
                "youtube".to_owned(),
                "local".to_owned()
            ]
        );
        assert!(artist.cached);
        assert!(artist.local);
        assert!(suggestions.iter().all(|item| item.kind != "query"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_quality_batch_validates_caches_negatives_and_bounds_concurrency() {
        let (state, dir) = discovery_test_state("quality");
        let now = Arc::new(AtomicU64::new(5_000));
        set_discovery_test_clock(&state, Arc::clone(&now));
        let quality_calls = Arc::new(AtomicUsize::new(0));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let backend_calls = Arc::clone(&quality_calls);
        let backend_in_flight = Arc::clone(&in_flight);
        let backend_max = Arc::clone(&max_in_flight);
        TestBackend::new()
            .quality(move |source_id| {
                backend_calls.fetch_add(1, Ordering::SeqCst);
                let current = backend_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                backend_max.fetch_max(current, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(40));
                backend_in_flight.fetch_sub(1, Ordering::SeqCst);
                if source_id.starts_with("bad") {
                    return Err("upstream secret https://signed.example/stream".to_owned());
                }
                Ok(high_test_quality(160))
            })
            .install(&state, "youtube");

        let too_many: Vec<QualityRequestItemDto> = (0..DISCOVERY_QUALITY_BATCH_MAX + 1)
            .map(|index| QualityRequestItemDto {
                provider: "youtube".to_owned(),
                source_id: format!("vid{index}"),
            })
            .collect();
        let error =
            resolve_music_quality_inner(&state.discovery, too_many).expect_err("too many items");
        assert_eq!(error.code, "invalid_quality_batch");
        let bad_provider = resolve_music_quality_inner(
            &state.discovery,
            vec![QualityRequestItemDto {
                provider: "invidious".to_owned(),
                source_id: "vid1".to_owned(),
            }],
        )
        .expect_err("provider allowlist");
        assert_eq!(bad_provider.code, "invalid_quality_batch");
        let bad_source = resolve_music_quality_inner(
            &state.discovery,
            vec![QualityRequestItemDto {
                provider: "youtube".to_owned(),
                source_id: "../secret".to_owned(),
            }],
        )
        .expect_err("source id validation");
        assert_eq!(bad_source.code, "invalid_quality_batch");

        let items: Vec<QualityRequestItemDto> = (0..5)
            .map(|index| QualityRequestItemDto {
                provider: "youtube".to_owned(),
                source_id: format!("vid{index}"),
            })
            .collect();
        let resolution =
            resolve_music_quality_inner(&state.discovery, items.clone()).expect("resolution");
        assert_eq!(resolution.results.len(), 5);
        for result in &resolution.results {
            assert_eq!(result.status, QualityResolutionStatus::Resolved);
            let quality = result.quality.as_ref().expect("quality");
            assert_eq!(quality.tier, "high");
            assert_eq!(quality.bitrate_kbps, Some(160));
            assert_eq!(quality.codec.as_deref(), Some("opus"));
        }
        assert_eq!(quality_calls.load(Ordering::SeqCst), 5);
        assert!(max_in_flight.load(Ordering::SeqCst) <= DISCOVERY_PROVIDER_CONCURRENCY);
        assert!(max_in_flight.load(Ordering::SeqCst) >= 1);

        let second = resolve_music_quality_inner(&state.discovery, items.clone())
            .expect("cached resolution");
        assert_eq!(second.results.len(), 5);
        assert_eq!(
            quality_calls.load(Ordering::SeqCst),
            5,
            "second batch hits positive cache"
        );
        let serialized = serde_json::to_string(&second).expect("serialize resolution");
        assert!(!serialized.contains("http"));
        assert!(!serialized.contains("signed"));
        let cache_path = dir.join("discovery").join("quality-cache.json");
        let cache_text = fs::read_to_string(&cache_path).expect("quality cache file");
        assert!(!cache_text.contains("http"));
        assert!(!cache_text.contains("signed"));
        let cache_json: serde_json::Value =
            serde_json::from_str(&cache_text).expect("quality cache json");
        assert_eq!(cache_json["version"].as_u64(), Some(1));
        assert_eq!(cache_json["entries"].as_array().expect("entries").len(), 5);

        // Persistent positive cache is reused by a fresh service instance.
        let restarted = AppState::new();
        let audio = dir.join("audio");
        fs::create_dir_all(&audio).expect("audio dir");
        restarted.cache_dir.set(audio).expect("cache dir once");
        restarted
            .discovery_cache_dir
            .set(dir.join("discovery"))
            .expect("discovery dir once");
        {
            let mut health = lock_provider_health(&restarted);
            health.soundcloud.available = false;
        }
        let restarted_clock = Arc::new(AtomicU64::new(5_000));
        set_discovery_test_clock(&restarted, restarted_clock);
        let restarted_calls = Arc::new(AtomicUsize::new(0));
        let backend_restarted_calls = Arc::clone(&restarted_calls);
        TestBackend::new()
            .quality(move |_| {
                backend_restarted_calls.fetch_add(1, Ordering::SeqCst);
                Ok(high_test_quality(160))
            })
            .install(&restarted, "youtube");
        let from_disk = resolve_music_quality_inner(
            &restarted.discovery,
            vec![QualityRequestItemDto {
                provider: "youtube".to_owned(),
                source_id: "vid0".to_owned(),
            }],
        )
        .expect("disk cache resolution");
        assert_eq!(
            from_disk.results[0].status,
            QualityResolutionStatus::Resolved
        );
        assert_eq!(
            restarted_calls.load(Ordering::SeqCst),
            0,
            "disk cache avoids provider call"
        );

        // Negative results are cached briefly and refreshed after the negative TTL expires.
        let negative_items = vec![QualityRequestItemDto {
            provider: "youtube".to_owned(),
            source_id: "bad1".to_owned(),
        }];
        let negative = resolve_music_quality_inner(&state.discovery, negative_items.clone())
            .expect("negative resolution");
        assert_eq!(
            negative.results[0].status,
            QualityResolutionStatus::Unavailable
        );
        assert!(negative.results[0].quality.is_none());
        let negative_json = serde_json::to_string(&negative).expect("negative json");
        assert!(!negative_json.contains("signed"));
        let calls_after_negative = quality_calls.load(Ordering::SeqCst);
        let cached_negative = resolve_music_quality_inner(&state.discovery, negative_items.clone())
            .expect("cached negative");
        assert_eq!(
            cached_negative.results[0].status,
            QualityResolutionStatus::Unavailable
        );
        assert_eq!(
            quality_calls.load(Ordering::SeqCst),
            calls_after_negative,
            "negative cache avoids provider call"
        );
        now.store(
            5_000 + DISCOVERY_QUALITY_NEGATIVE_TTL_SECS + 1,
            Ordering::SeqCst,
        );
        let refreshed = resolve_music_quality_inner(&state.discovery, negative_items)
            .expect("negative refresh");
        assert_eq!(
            refreshed.results[0].status,
            QualityResolutionStatus::Unavailable
        );
        assert_eq!(
            quality_calls.load(Ordering::SeqCst),
            calls_after_negative + 1,
            "negative TTL expiry retries provider"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_dto_contract_accepts_legacy_author_alias() {
        let dto = MusicSearchItemDto {
            provider: "youtube".to_owned(),
            source_id: "vid123".to_owned(),
            title: "Song".to_owned(),
            artist: Some("Artist".to_owned()),
            duration_secs: Some(200),
            thumbnail_url: Some("/api/thumbnail/youtube/vid123".to_owned()),
            cached: true,
            origin: Some("cache".to_owned()),
            local: false,
            album: Some("Album".to_owned()),
            album_artist: Some("Artist".to_owned()),
            track_number: Some(2),
            year: Some(2024),
            merge_key: "abc123".to_owned(),
            sources: vec![MusicSearchSourceDto {
                provider: "youtube".to_owned(),
                source_id: "vid123".to_owned(),
                cached: true,
                origin: Some("cache".to_owned()),
                quality: Some(QualityInfoDto {
                    tier: "high".to_owned(),
                    codec: Some("opus".to_owned()),
                    container: Some("webm".to_owned()),
                    bitrate_kbps: Some(160),
                    sample_rate_hz: None,
                    bit_depth: None,
                    channels: None,
                    protocol: None,
                }),
            }],
            quality: Some(QualityInfoDto {
                tier: "high".to_owned(),
                codec: Some("opus".to_owned()),
                container: Some("webm".to_owned()),
                bitrate_kbps: Some(160),
                sample_rate_hz: None,
                bit_depth: None,
                channels: None,
                protocol: None,
            }),
        };
        let value = serde_json::to_value(&dto).expect("serialize dto");
        let object = value.as_object().expect("dto object");
        for field in [
            "provider",
            "source_id",
            "title",
            "artist",
            "duration_secs",
            "thumbnail_url",
            "cached",
            "origin",
            "local",
            "album",
            "album_artist",
            "track_number",
            "year",
            "merge_key",
            "sources",
            "quality",
        ] {
            assert!(object.contains_key(field), "missing field {field}");
        }
        assert!(!object.contains_key("author"));
        assert_eq!(object["quality"]["tier"], "high");
        let source = &object["sources"][0];
        for field in ["provider", "source_id", "cached", "origin", "quality"] {
            assert!(source.get(field).is_some(), "missing source field {field}");
        }

        let legacy = serde_json::json!({
            "provider": "youtube",
            "source_id": "vid123",
            "title": "Legacy",
            "author": "Legacy Artist",
            "duration_secs": 123,
            "thumbnail_url": null,
            "cached": false
        });
        let parsed: MusicSearchItemDto =
            serde_json::from_value(legacy).expect("deserialize legacy dto");
        assert_eq!(parsed.artist.as_deref(), Some("Legacy Artist"));
        assert!(!parsed.local);
        assert_eq!(parsed.merge_key, "");
        assert!(parsed.sources.is_empty());
        assert!(parsed.quality.is_none());
    }

    #[test]
    fn discovery_service_shared_between_master_and_guest_surfaces() {
        let (state, dir) = discovery_test_state("shared");
        let search_calls = Arc::new(AtomicUsize::new(0));
        let search_backend_calls = Arc::clone(&search_calls);
        let quality_calls = Arc::new(AtomicUsize::new(0));
        let quality_backend_calls = Arc::clone(&quality_calls);
        TestBackend::new()
            .search(move |_query, _cursor, _limit| {
                search_backend_calls.fetch_add(1, Ordering::SeqCst);
                Ok(SearchPage {
                    results: vec![sample_search_result(
                        "youtube",
                        "vid100",
                        "Shared Song",
                        Some("Shared Artist"),
                        Some(180),
                    )],
                    next_cursor: None,
                })
            })
            .quality(move |_source_id| {
                quality_backend_calls.fetch_add(1, Ordering::SeqCst);
                Ok(high_test_quality(160))
            })
            .install(&state, "youtube");

        let guest_page =
            GuestSearchProvider::search_page(state.discovery.as_ref(), "shared", None, 8)
                .expect("guest search");
        assert_eq!(guest_page.results.len(), 1);
        let guest_item = &guest_page.results[0];
        assert_eq!(guest_item.artist.as_deref(), Some("Shared Artist"));
        assert!(!guest_item.local);
        assert!(!guest_item.merge_key.is_empty());
        assert_eq!(guest_item.sources.len(), 1);
        assert_eq!(search_calls.load(Ordering::SeqCst), 1);

        let master_page =
            search_music_page_inner(&state.discovery, "shared".to_owned(), None, Some(8), None)
                .expect("master search");
        assert_eq!(master_page.results.len(), 1);
        assert_eq!(
            search_calls.load(Ordering::SeqCst),
            1,
            "master and guest share search cache"
        );
        assert!(master_page.artist_filter.is_none());
        assert!(master_page.duration_filter.is_some());

        let filtered = search_music_page_inner(
            &state.discovery,
            "shared".to_owned(),
            None,
            Some(8),
            Some("Other Artist".to_owned()),
        )
        .expect("artist filtered search");
        assert!(filtered.results.is_empty());
        assert_eq!(filtered.artist_filter.as_deref(), Some("Other Artist"));
        assert_eq!(search_calls.load(Ordering::SeqCst), 2);

        let guest_quality = GuestSearchProvider::quality_batch(
            state.discovery.as_ref(),
            &[GuestQualityItem {
                provider: "youtube".to_owned(),
                source_id: "vid100".to_owned(),
            }],
        )
        .expect("guest quality");
        assert_eq!(guest_quality.len(), 1);
        assert_eq!(guest_quality[0].status, "resolved");
        assert_eq!(
            guest_quality[0]
                .quality
                .as_ref()
                .and_then(|quality| quality.bitrate_kbps),
            Some(160)
        );
        let master_quality = resolve_music_quality_inner(
            &state.discovery,
            vec![QualityRequestItemDto {
                provider: "youtube".to_owned(),
                source_id: "vid100".to_owned(),
            }],
        )
        .expect("master quality");
        assert_eq!(
            master_quality.results[0].status,
            QualityResolutionStatus::Resolved
        );
        assert_eq!(
            quality_calls.load(Ordering::SeqCst),
            1,
            "master and guest share quality cache"
        );

        let audio = state.cache_dir.get().expect("audio dir").clone();
        fs::write(audio.join("vid100.webm"), b"cached").expect("write cached audio");
        let badges =
            GuestSearchProvider::track_badges(state.discovery.as_ref(), "youtube", "vid100")
                .expect("track badges");
        assert!(badges.cached);
        assert_eq!(badges.origin.as_deref(), Some("cache"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_artist_filter_binds_cursor_and_includes_local_collection_rows() {
        let (state, dir) = discovery_test_state("artist");
        #[allow(clippy::type_complexity)]
        let recorded_queries: Arc<Mutex<Vec<(String, Option<String>)>>> =
            Arc::new(Mutex::new(Vec::new()));
        let backend_queries = Arc::clone(&recorded_queries);
        TestBackend::new()
            .search(move |query, cursor, _limit| {
                lock_unpoison(&backend_queries).push((query.to_owned(), cursor.map(str::to_owned)));
                if query == "daft punk" {
                    return Ok(SearchPage {
                        results: Vec::new(),
                        next_cursor: None,
                    });
                }
                if cursor.is_some() {
                    return Ok(SearchPage {
                        results: Vec::new(),
                        next_cursor: None,
                    });
                }
                Ok(SearchPage {
                    results: vec![
                        sample_search_result(
                            "youtube",
                            "vid201",
                            "Matching Song",
                            Some("Artist A"),
                            Some(180),
                        ),
                        sample_search_result(
                            "youtube",
                            "vid202",
                            "Matching Song",
                            Some("Artist B"),
                            Some(180),
                        ),
                    ],
                    next_cursor: Some("next-page".to_owned()),
                })
            })
            .install(&state, "youtube");

        let filtered = search_music_page_inner(
            &state.discovery,
            "matching".to_owned(),
            None,
            Some(1),
            Some("Artist A".to_owned()),
        )
        .expect("filtered search");
        assert_eq!(filtered.results.len(), 1);
        assert_eq!(filtered.results[0].artist.as_deref(), Some("Artist A"));
        assert_eq!(
            recorded_queries.lock().expect("queries")[0].0,
            "Artist A matching"
        );
        let cursor = filtered.next_cursor.expect("filtered cursor");
        let unfiltered = search_music_page_inner(
            &state.discovery,
            "matching".to_owned(),
            Some(cursor),
            Some(1),
            None,
        )
        .expect_err("cursor bound to artist filter");
        assert_eq!(unfiltered.code, "cursor_expired");

        let same_as_filter = search_music_page_inner(
            &state.discovery,
            "Artist A".to_owned(),
            None,
            Some(5),
            Some("Artist A".to_owned()),
        )
        .expect("artist query");
        assert_eq!(same_as_filter.results.len(), 1);
        assert_eq!(
            recorded_queries
                .lock()
                .expect("queries")
                .last()
                .expect("last")
                .0,
            "Artist A"
        );

        let folder = dir.join("music");
        fs::create_dir_all(&folder).expect("music folder");
        fs::write(folder.join("Daft Punk - Around The World.flac"), b"audio")
            .expect("write local audio");
        state
            .collection
            .configure(dir.join("collection.json"), dir.join("analysis"))
            .expect("configure collection");
        state
            .collection
            .add_folder(folder.to_str().expect("folder path"))
            .expect("add folder");
        let local_page = search_music_page_inner(
            &state.discovery,
            "daft punk".to_owned(),
            None,
            Some(5),
            None,
        )
        .expect("local search");
        let local = local_page
            .results
            .iter()
            .find(|item| item.provider == "local")
            .expect("local row");
        assert!(local.local);
        assert_eq!(local.origin.as_deref(), Some("folder"));
        assert!(!local.cached);
        assert_eq!(local.title, "Around The World");
        assert_eq!(local.artist.as_deref(), Some("Daft Punk"));
        assert_eq!(
            local.quality.as_ref().map(|quality| quality.tier.as_str()),
            Some("lossless")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_track_metadata_records_host_verified_artist_and_availability() {
        let (state, dir) = discovery_test_state("host-metadata");
        record_host_track_state(
            &state,
            "youtube",
            "vidMeta",
            Some("Host Artist"),
            true,
            Some("cache"),
        );
        {
            let party = state.party.lock().expect("party");
            let metadata = party
                .track_metadata("youtube", "vidMeta")
                .expect("stored metadata");
            assert_eq!(metadata.artist.as_deref(), Some("Host Artist"));
            assert!(metadata.cached);
            assert_eq!(metadata.origin.as_deref(), Some("cache"));
        }
        record_host_track_state(
            &state,
            "local",
            "localmeta",
            Some("Local Artist"),
            false,
            Some("folder"),
        );
        {
            let party = state.party.lock().expect("party");
            let metadata = party
                .track_metadata("local", "localmeta")
                .expect("local metadata");
            assert_eq!(metadata.artist.as_deref(), Some("Local Artist"));
            assert!(!metadata.cached);
            assert_eq!(metadata.origin.as_deref(), Some("folder"));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_metadata_caches_are_bounded_and_tolerate_corrupt_files() {
        let mut quality_cache = PersistentQualityCache::new();
        assert_eq!(quality_cache.entries.len(), 0);
        for index in 0..DISCOVERY_QUALITY_CACHE_MAX + 1 {
            quality_cache.insert(
                "local",
                &format!("id{index}"),
                &QualityOutcome::Resolved(high_test_quality(160)),
                index as u64,
            );
        }
        assert_eq!(quality_cache.entries.len(), DISCOVERY_QUALITY_CACHE_MAX);
        assert!(!quality_cache.entries.contains_key("local:id0"));

        let mut artist_cache = PersistentArtistCache::new();
        for index in 0..DISCOVERY_ARTIST_CACHE_MAX + 1 {
            artist_cache.upsert(
                ArtistMetadataRecord {
                    key: format!("artist {index}"),
                    display_name: format!("Artist {index}"),
                    providers: vec!["youtube".to_owned()],
                    aliases: Vec::new(),
                    avatar_ref: None,
                    fetched_at_secs: 1_000,
                    negative: false,
                    last_access: 0,
                },
                1_000,
            );
        }
        assert_eq!(artist_cache.entries.len(), DISCOVERY_ARTIST_CACHE_MAX);
        assert!(!artist_cache.entries.contains_key("artist 0"));

        let (state, dir) = discovery_test_state("corrupt-cache");
        let discovery_dir = dir.join("discovery");
        fs::create_dir_all(&discovery_dir).expect("discovery dir");
        fs::write(discovery_dir.join("quality-cache.json"), b"not json")
            .expect("write corrupt quality cache");
        fs::write(discovery_dir.join("artist-cache.json"), b"{bad json")
            .expect("write corrupt artist cache");
        TestBackend::new()
            .quality(|_source_id| Ok(high_test_quality(160)))
            .install(&state, "youtube");
        let resolution = resolve_music_quality_inner(
            &state.discovery,
            vec![QualityRequestItemDto {
                provider: "youtube".to_owned(),
                source_id: "vid1".to_owned(),
            }],
        )
        .expect("quality after corrupt cache");
        assert_eq!(
            resolution.results[0].status,
            QualityResolutionStatus::Resolved
        );
        let artist = state
            .discovery
            .resolve_artist_metadata("Nobody At All")
            .expect("artist after corrupt cache");
        assert!(artist.negative);
        let quality_json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(discovery_dir.join("quality-cache.json"))
                .expect("quality cache file"),
        )
        .expect("quality cache json");
        assert_eq!(quality_json["version"].as_u64(), Some(1));
        assert_eq!(
            quality_json["entries"].as_array().expect("entries").len(),
            1
        );
        let artist_json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(discovery_dir.join("artist-cache.json"))
                .expect("artist cache file"),
        )
        .expect("artist cache json");
        assert_eq!(artist_json["version"].as_u64(), Some(1));
        assert_eq!(artist_json["entries"].as_array().expect("entries").len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spec022_settings_defaults_and_host_validation() {
        let settings = AppSettings::default();
        assert_eq!(settings.host_name, "Host");
        assert_eq!(settings.host_label, "Host");
        assert!(settings.auto_fill_enabled);
        assert!(settings.pause_analysis_on_battery);
        assert!(settings.notifications.queue);

        let legacy: AppSettings = serde_json::from_str(
            r#"{"auto_dj_profile":"smart","reccobeats_enabled":true,"allow_audio_upload":false}"#,
        )
        .expect("legacy settings");
        assert_eq!(legacy.host_name, "Host");
        assert_eq!(legacy.host_label, "Host");
        assert!(legacy.auto_fill_enabled);
        assert!(legacy.pause_analysis_on_battery);
        assert!(legacy.notifications.queue);

        let legacy_custom_label: AppSettings = serde_json::from_str(
            r#"{"auto_dj_profile":"smart","reccobeats_enabled":true,"allow_audio_upload":false,"host_name":"DJ Alex","host_label":"DJ"}"#,
        )
        .expect("legacy custom host label settings");
        assert_eq!(legacy_custom_label.host_name, "DJ Alex");
        assert_eq!(legacy_custom_label.host_label, "Host");
        let serialized_label =
            serde_json::to_value(&legacy_custom_label).expect("serialize legacy settings");
        assert_eq!(serialized_label["host_label"], "Host");

        assert!(validate_host_name("   ").is_err());
        assert!(validate_host_name("Bad\nName").is_err());
        assert!(validate_host_name(&"x".repeat(party_core::MAX_DISPLAY_NAME_CHARS + 1)).is_err());
        assert_eq!(validate_host_name("  DJ Alex  ").expect("name"), "DJ Alex");
        assert_eq!(validate_host_label("   ").expect("empty label"), "Host");
        assert_eq!(validate_host_label(" DJ ").expect("legacy label"), "Host");
        assert_eq!(
            validate_host_label(&"x".repeat(party_node::MAX_HOST_LABEL_CHARS + 1))
                .expect("long legacy label"),
            "Host"
        );
    }

    #[test]
    fn legacy_custom_host_label_is_normalized_on_startup_and_identity_updates() {
        let state = AppState::new();
        let dir = temp_dir("host-label-legacy");
        let settings_path = dir.join("settings.json");
        state
            .settings_path
            .set(settings_path.clone())
            .expect("settings path");
        {
            let mut settings = state.settings.lock().expect("settings");
            settings.host_name = "DJ Alex".to_owned();
            settings.host_label = "Custom".to_owned();
        }
        configure_host_identity(&state);
        {
            let settings = state.settings.lock().expect("settings").clone();
            assert_eq!(settings.host_name, "DJ Alex");
            assert_eq!(settings.host_label, "Host");
        }
        assert_eq!(
            current_party_snapshot(&state).expect("snapshot").host_label,
            "Host"
        );
        assert_eq!(
            state
                .party
                .lock()
                .expect("party")
                .host_display_name()
                .as_deref(),
            Some("DJ Alex")
        );
        let persisted: AppSettings =
            serde_json::from_str(&fs::read_to_string(&settings_path).expect("settings written"))
                .expect("settings json");
        assert_eq!(persisted.host_label, "Host");

        let identity =
            set_host_identity_inner(&state, "  DJ Alex  ".to_owned(), Some("Custom".to_owned()))
                .expect("identity update");
        assert_eq!(identity.settings.host_name, "DJ Alex");
        assert_eq!(identity.settings.host_label, "Host");
        assert_eq!(identity.snapshot.host_label, "Host");
        let persisted: AppSettings =
            serde_json::from_str(&fs::read_to_string(&settings_path).expect("settings written"))
                .expect("settings json");
        assert_eq!(persisted.host_label, "Host");

        let no_label = set_host_identity_inner(&state, "Host".to_owned(), None)
            .expect("identity without label");
        assert_eq!(no_label.settings.host_label, "Host");
        assert_eq!(no_label.snapshot.host_label, "Host");
        assert!(set_host_identity_inner(&state, "   ".to_owned(), None).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spec025_support_prompt_settings_legacy_defaults_and_roundtrip() {
        let legacy: AppSettings = serde_json::from_str(
            r#"{"auto_dj_profile":"smart","reccobeats_enabled":true,"allow_audio_upload":false}"#,
        )
        .expect("legacy settings");
        assert_eq!(
            legacy.support_prompts,
            support::SupportPromptSettings::default()
        );
        assert!(!legacy.support_prompts.opt_out);
        assert!(legacy.support_prompts.first_seen_unix.is_none());

        let partial: AppSettings = serde_json::from_str(
            r#"{"auto_dj_profile":"smooth","reccobeats_enabled":false,"allow_audio_upload":true,"support_prompts":{"opt_out":true,"snoozed_until_unix":123,"recent_impressions_unix":[10]}}"#,
        )
        .expect("partial support settings");
        assert!(partial.support_prompts.opt_out);
        assert_eq!(partial.support_prompts.snoozed_until_unix, Some(123));
        assert_eq!(partial.support_prompts.recent_impressions_unix, vec![10]);
        assert_eq!(partial.support_prompts.next_eligible_unix, None);
        assert_eq!(partial.support_prompts.first_seen_unix, None);

        let custom = AppSettings {
            support_prompts: support::SupportPromptSettings {
                opt_out: false,
                snoozed_until_unix: None,
                next_eligible_unix: Some(200),
                recent_impressions_unix: vec![10, 20],
                first_seen_unix: Some(1),
            },
            ..AppSettings::default()
        };
        let roundtrip: AppSettings =
            serde_json::from_str(&serde_json::to_string(&custom).expect("serialize settings"))
                .expect("roundtrip settings");
        assert_eq!(roundtrip, custom);
        assert_eq!(roundtrip.support_prompts.first_seen_unix, Some(1));
    }

    #[test]
    fn atomic_settings_write_replaces_file_and_cleans_temp_files() {
        let dir = temp_dir("settings-atomic");
        let path = dir.join("settings.json");
        write_text_atomic(&path, r#"{"version":1}"#).expect("first atomic write");
        write_text_atomic(&path, r#"{"version":2}"#).expect("second atomic write");
        assert_eq!(
            fs::read_to_string(&path).expect("settings file"),
            r#"{"version":2}"#
        );
        let temp_leftovers = fs::read_dir(&dir)
            .expect("read temp dir")
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains("settings.json")
                    && entry.file_name().to_string_lossy().ends_with(".tmp")
            })
            .count();
        assert_eq!(temp_leftovers, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn followed_artist_refresh_due_is_daily_with_clock_rollback_handling() {
        let day = FOLLOWED_ARTIST_REFRESH_INTERVAL_SECS;
        let now = 10 * day;
        assert!(followed_artist_refresh_due(None, now));
        assert!(followed_artist_refresh_due(Some(0), now));
        assert!(!followed_artist_refresh_due(Some(now - day + 1), now));
        assert!(followed_artist_refresh_due(Some(now - day), now));
        assert!(followed_artist_refresh_due(Some(now + 1), now));
        assert!(!followed_artist_refresh_due(Some(now), now));
        assert!(!followed_artist_refresh_due(Some(now - 60), now));
    }

    #[test]
    fn followed_artist_settings_default_sanitize_and_roundtrip() {
        let legacy: AppSettings = serde_json::from_str(
            r#"{"auto_dj_profile":"smart","reccobeats_enabled":true,"allow_audio_upload":false}"#,
        )
        .expect("legacy settings");
        assert!(legacy.followed_artists.is_empty());

        let (name, provider) =
            sanitize_followed_artist("  Daft Punk  ", Some("SoundCloud")).expect("artist");
        assert_eq!(name, "Daft Punk");
        assert_eq!(provider.as_deref(), Some("soundcloud"));
        assert!(sanitize_followed_artist("   ", None).is_err());
        assert!(sanitize_followed_artist("Bad\u{0000}Name", None).is_err());

        let custom = AppSettings {
            followed_artists: vec![FollowedArtist {
                name: name.clone(),
                provider,
                followed_at_secs: 10,
                last_refreshed_secs: Some(20),
                last_attempt_secs: Some(21),
                last_error: None,
                tracks: Vec::new(),
                refresh_generation: 0,
            }],
            ..AppSettings::default()
        };
        let roundtrip: AppSettings =
            serde_json::from_str(&serde_json::to_string(&custom).expect("serialize settings"))
                .expect("roundtrip settings");
        assert_eq!(roundtrip, custom);
        assert_eq!(roundtrip.followed_artists[0].name, "Daft Punk");
    }

    #[test]
    fn spec025_support_prompt_initialization_and_mutations_persist() {
        let state = AppState::new();
        let dir = temp_dir("support-prompts");
        let settings_path = dir.join("settings.json");
        state
            .settings_path
            .set(settings_path.clone())
            .expect("settings path");
        let base = 1_000_000_u64;

        let first = support_prompt_state_at(&state, base, 0.5, false);
        assert!(!first.eligible);
        assert_eq!(
            first.blocked_reason.as_deref(),
            Some("no_configured_channel")
        );
        assert!(!first.configured_channel_present);
        let persisted: AppSettings =
            serde_json::from_str(&fs::read_to_string(&settings_path).expect("settings written"))
                .expect("settings json");
        assert_eq!(persisted.support_prompts.first_seen_unix, Some(base));

        let due = base + support::FIRST_USE_DELAY_SECS;
        let ready = support_prompt_state_at(&state, due, 0.5, true);
        assert!(ready.eligible, "blocked: {:?}", ready.blocked_reason);
        assert!(ready.configured_channel_present);

        {
            let mut runtime = state.runtime.lock().expect("runtime");
            runtime.active = true;
        }
        let party_blocked = support_prompt_state_at(&state, due, 0.5, true);
        assert!(!party_blocked.eligible);
        assert_eq!(
            party_blocked.blocked_reason.as_deref(),
            Some("party_running")
        );
        state.runtime.lock().expect("runtime").active = false;

        let recorded =
            record_support_prompt_shown_at(&state, due, 0.0, true).expect("record shown");
        assert!(!recorded.eligible);
        assert_eq!(recorded.blocked_reason.as_deref(), Some("scheduled"));
        assert_eq!(
            recorded.next_eligible_unix,
            Some(due + support::MIN_INTERVAL_SECS)
        );

        let next = due + support::MIN_INTERVAL_SECS;
        let snoozed = snooze_support_prompt_at(&state, next, 0.5, None, true).expect("snooze");
        assert_eq!(
            snoozed.snoozed_until_unix,
            Some(next + u64::from(support::DEFAULT_SNOOZE_DAYS) * support::DAY_SECS)
        );
        assert_eq!(snoozed.blocked_reason.as_deref(), Some("snoozed"));
        assert!(snooze_support_prompt_at(&state, next, 0.5, Some(0), true).is_err());
        assert!(
            snooze_support_prompt_at(&state, next, 0.5, Some(support::MAX_SNOOZE_DAYS + 1), true)
                .is_err()
        );

        let opted_out =
            set_support_prompt_opt_out_at(&state, next, 0.5, true, true).expect("opt out");
        assert!(opted_out.opt_out);
        assert_eq!(opted_out.blocked_reason.as_deref(), Some("opted_out"));
        assert_eq!(opted_out.snoozed_until_unix, None);
        assert_eq!(opted_out.next_eligible_unix, None);

        let persisted: AppSettings =
            serde_json::from_str(&fs::read_to_string(&settings_path).expect("settings written"))
                .expect("settings json");
        assert!(persisted.support_prompts.opt_out);
        assert_eq!(persisted.support_prompts.recent_impressions_unix, vec![due]);
        assert_eq!(persisted.support_prompts.first_seen_unix, Some(base));
        let _ = fs::remove_dir_all(&dir);
    }

    fn auto_fill_test_state(tag: &str, tracks: &[&str]) -> (AppState, PathBuf) {
        let state = AppState::new();
        let dir = temp_dir(tag);
        state.cache_dir.set(dir.join("cache")).expect("cache dir");
        let folder = dir.join("Music");
        fs::create_dir_all(&folder).expect("music dir");
        for track in tracks {
            fs::write(folder.join(track), b"audio").expect("audio file");
        }
        state
            .collection
            .configure(dir.join("collection.json"), dir.join("analysis"))
            .expect("configure collection");
        state
            .collection
            .add_folder(folder.to_str().expect("folder"))
            .expect("add folder");
        let source_ids: Vec<String> = state
            .collection
            .snapshot()
            .tracks
            .iter()
            .map(|track| track.source_id.clone())
            .collect();
        let host = state.host_participant.clone();
        {
            let mut party = state.party.lock().expect("party");
            for source_id in &source_ids {
                party
                    .toggle_track_like(&host, "local", source_id)
                    .expect("like");
            }
        }
        let _ = sync_likes_state(&state);
        // Track likes emit TrackLiked notifications; clear them so queue transitions are isolated.
        {
            let mut store = state.notifications.lock().expect("notifications");
            store.clear();
        }
        (state, dir)
    }

    fn start_user_playback_and_arm_auto_fill(state: &AppState) {
        let host = state.host_participant.clone();
        let pending_snapshot = {
            let mut party = state.party.lock().expect("party");
            party
                .submit_external_proposal(&host, "User Pick", "youtube", "user-pick")
                .expect("user proposal");
            party.snapshot()
        };
        handle_queue_state(state, &pending_snapshot);
        assert!(
            !state.monitor.lock().expect("monitor").auto_fill_armed,
            "pending user proposals alone must not arm auto-fill"
        );
        let playback_snapshot = {
            let mut party = state.party.lock().expect("party");
            party.auto_advance().expect("advance").expect("turn");
            party.snapshot()
        };
        assert!(
            playback_snapshot
                .current_playback
                .as_ref()
                .is_some_and(|playback| !playback.auto_filled)
        );
        handle_queue_state(state, &playback_snapshot);
        assert!(
            state.monitor.lock().expect("monitor").auto_fill_armed,
            "user playback must arm auto-fill"
        );
    }

    fn drain_current_playback(state: &AppState) {
        let drained = {
            let mut party = state.party.lock().expect("party");
            let playback_id = party
                .snapshot()
                .current_playback
                .expect("current playback")
                .playback_id;
            party
                .mark_playback_completed(&playback_id)
                .expect("complete");
            party.auto_advance().expect("advance");
            party.snapshot()
        };
        assert!(drained.current_playback.is_none());
        assert!(drained.pending_proposals.is_empty());
        handle_queue_state(state, &drained);
    }

    #[test]
    fn cold_start_empty_queue_does_not_auto_fill_or_notify() {
        let (state, dir) = auto_fill_test_state("autofill-cold-start", &["Artist - Song.mp3"]);
        let initial = current_party_snapshot(&state).expect("snapshot");
        assert!(initial.current_playback.is_none());
        assert!(initial.pending_proposals.is_empty());
        handle_queue_state(&state, &initial);
        handle_queue_state(&state, &initial);
        let snapshot = current_party_snapshot(&state).expect("snapshot after");
        assert!(snapshot.current_playback.is_none());
        assert!(snapshot.pending_proposals.is_empty());
        assert!(!state.monitor.lock().expect("monitor").auto_fill_armed);
        let notifications = state.notifications.lock().expect("notifications").state();
        assert!(notifications.items.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_fill_arms_after_user_playback_and_fills_once_when_drained() {
        let (state, dir) = auto_fill_test_state("autofill-armed", &["Artist - Song.mp3"]);
        let initial = current_party_snapshot(&state).expect("snapshot");
        handle_queue_state(&state, &initial);
        start_user_playback_and_arm_auto_fill(&state);
        drain_current_playback(&state);
        let snapshot = current_party_snapshot(&state).expect("snapshot after fill");
        assert_eq!(snapshot.pending_proposals.len(), 1);
        assert!(snapshot.pending_proposals[0].auto_filled);
        assert!(snapshot.pending_proposals[0].title.contains("Song"));
        let notifications = state.notifications.lock().expect("notifications").state();
        assert_eq!(notifications.items.len(), 1);
        assert_eq!(notifications.items[0].category, "queue");
        assert_eq!(notifications.items[0].kind, "queue_auto_filled");
        assert!(notifications.items[0].detail.contains("Song"));
        handle_queue_state(&state, &snapshot);
        assert_eq!(
            state
                .notifications
                .lock()
                .expect("notifications")
                .items
                .len(),
            1
        );
        assert_eq!(
            current_party_snapshot(&state)
                .expect("snapshot again")
                .pending_proposals
                .len(),
            1
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_fill_continues_on_second_drain_after_armed() {
        let (state, dir) = auto_fill_test_state(
            "autofill-continuous",
            &["Artist - Alpha.mp3", "Artist - Beta.mp3"],
        );
        let initial = current_party_snapshot(&state).expect("snapshot");
        handle_queue_state(&state, &initial);
        start_user_playback_and_arm_auto_fill(&state);
        drain_current_playback(&state);
        let first = current_party_snapshot(&state).expect("first fill");
        assert_eq!(first.pending_proposals.len(), 1);
        assert!(first.pending_proposals[0].auto_filled);
        let first_source_id = first.pending_proposals[0].source_id.clone();

        let auto_playing = {
            let mut party = state.party.lock().expect("party");
            party.auto_advance().expect("advance").expect("auto turn");
            party.snapshot()
        };
        assert!(
            auto_playing
                .current_playback
                .as_ref()
                .is_some_and(|playback| playback.auto_filled)
        );
        handle_queue_state(&state, &auto_playing);
        assert!(state.monitor.lock().expect("monitor").auto_fill_armed);

        drain_current_playback(&state);
        let second = current_party_snapshot(&state).expect("second fill");
        assert_eq!(second.pending_proposals.len(), 1);
        assert!(second.pending_proposals[0].auto_filled);
        assert_ne!(second.pending_proposals[0].source_id, first_source_id);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn manual_removal_of_auto_fill_still_suppresses_refill() {
        let (state, dir) = auto_fill_test_state("autofill-removal", &["Artist - Song.mp3"]);
        let initial = current_party_snapshot(&state).expect("snapshot");
        handle_queue_state(&state, &initial);
        start_user_playback_and_arm_auto_fill(&state);
        drain_current_playback(&state);
        let filled = current_party_snapshot(&state).expect("filled");
        let auto_id = filled.pending_proposals[0].proposal_id.to_string();
        let after_removal = remove_pending_proposal_inner(&state, &auto_id).expect("remove");
        assert!(after_removal.current_playback.is_none());
        assert!(after_removal.pending_proposals.is_empty());
        assert!(state.monitor.lock().expect("monitor").auto_fill_suppressed);
        assert!(state.party.lock().expect("party").auto_fill_suppressed());
        handle_queue_state(&state, &after_removal);
        let final_snapshot = current_party_snapshot(&state).expect("final");
        assert!(final_snapshot.current_playback.is_none());
        assert!(final_snapshot.pending_proposals.is_empty());
        let notifications = state.notifications.lock().expect("notifications").state();
        assert!(
            notifications
                .items
                .iter()
                .any(|item| item.detail.contains("Auto-filled track removed"))
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_fill_disabled_setting_prevents_drain_refill() {
        let (state, dir) = auto_fill_test_state("autofill-disabled", &["Artist - Song.mp3"]);
        let initial = current_party_snapshot(&state).expect("snapshot");
        handle_queue_state(&state, &initial);
        start_user_playback_and_arm_auto_fill(&state);
        state.settings.lock().expect("settings").auto_fill_enabled = false;
        drain_current_playback(&state);
        let snapshot = current_party_snapshot(&state).expect("snapshot after disabled drain");
        assert!(snapshot.current_playback.is_none());
        assert!(snapshot.pending_proposals.is_empty());
        let notifications = state.notifications.lock().expect("notifications").state();
        assert!(
            notifications
                .items
                .iter()
                .any(|item| item.kind == "queue_empty")
        );
        assert!(
            notifications
                .items
                .iter()
                .all(|item| item.kind != "queue_auto_filled")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn request_auto_fill_adds_one_track_on_demand_and_clears_suppression() {
        let (state, dir) = auto_fill_test_state("autofill-request", &["Artist - Song.mp3"]);
        state.settings.lock().expect("settings").auto_fill_enabled = false;
        let snapshot = request_auto_fill_inner(&state).expect("manual auto fill");
        assert_eq!(snapshot.pending_proposals.len(), 1);
        assert!(snapshot.pending_proposals[0].auto_filled);
        assert!(snapshot.pending_proposals[0].title.contains("Song"));
        assert!(!state.monitor.lock().expect("monitor").auto_fill_armed);
        assert!(snapshot.audit.iter().any(|entry| matches!(
            &entry.event,
            party_core::AuditEvent::ProposalSubmitted { proposal, .. }
                if proposal == &snapshot.pending_proposals[0].proposal_id
        )));
        let notifications = state.notifications.lock().expect("notifications").state();
        assert_eq!(notifications.items.len(), 1);
        assert_eq!(notifications.items[0].kind, "queue_auto_filled");
        assert!(notifications.items[0].detail.contains("Song"));

        let non_empty_error = request_auto_fill_inner(&state).expect_err("queue not empty");
        assert!(non_empty_error.contains("queue"));

        let auto_id = snapshot.pending_proposals[0].proposal_id.to_string();
        let _ = remove_pending_proposal_inner(&state, &auto_id).expect("remove");
        assert!(state.monitor.lock().expect("monitor").auto_fill_suppressed);
        assert!(state.party.lock().expect("party").auto_fill_suppressed());
        let refilled = request_auto_fill_inner(&state).expect("manual refill");
        assert_eq!(refilled.pending_proposals.len(), 1);
        assert!(refilled.pending_proposals[0].auto_filled);
        assert!(!state.monitor.lock().expect("monitor").auto_fill_suppressed);
        assert!(!state.party.lock().expect("party").auto_fill_suppressed());
        let _ = fs::remove_dir_all(&dir);

        let (empty_state, empty_dir) = auto_fill_test_state("autofill-request-empty", &[]);
        let empty_error = request_auto_fill_inner(&empty_state).expect_err("no candidate");
        assert_eq!(
            empty_error,
            "No eligible track was found to auto-fill the queue."
        );
        let _ = fs::remove_dir_all(&empty_dir);
    }

    #[test]
    fn queue_notification_category_respects_preferences_and_master_mute() {
        let prefs = NotificationPreferences::default();
        let mut store = NotificationStore::default();
        let update = store.record_local(
            &prefs,
            NotificationCategory::Queue,
            "queue_empty",
            "queue:empty:1",
            "Queue empty",
            "No eligible track was found to auto-fill the queue.",
            "info",
            "queue-test-1".to_owned(),
            100,
        );
        assert!(update.toast.is_some());
        assert_eq!(update.state.items[0].category, "queue");

        let muted = NotificationPreferences {
            master_muted: true,
            ..NotificationPreferences::default()
        };
        assert!(store.apply_preferences(&muted));
        assert!(store.state().items[0].muted);
        let update = store.record_local(
            &muted,
            NotificationCategory::Queue,
            "queue_empty",
            "queue:empty:2",
            "Queue empty",
            "No eligible track was found to auto-fill the queue.",
            "info",
            "queue-test-2".to_owned(),
            101,
        );
        assert!(update.toast.is_none());
        assert!(update.state.items[0].muted);
        let queue_disabled = NotificationPreferences {
            queue: false,
            ..NotificationPreferences::default()
        };
        assert!(!queue_disabled.allows_toast(NotificationCategory::Queue));
    }

    #[test]
    fn storage_export_and_import_helpers_round_trip_without_paths() {
        let state = AppState::new();
        let dir = temp_dir("storage-export");
        let db = PartyDb::open_quarantine(&dir.join(db::DB_FILE_NAME))
            .expect("open db")
            .db;
        assert!(state.db.set(Arc::clone(&db)).is_ok());
        state
            .cache_dir
            .set(dir.join("cache").join("audio"))
            .expect("cache dir");
        state
            .analysis_store_dir
            .set(dir.join("analysis"))
            .expect("analysis dir");
        let mut likes = BTreeMap::new();
        likes.insert("local:abc".to_owned(), vec!["host".to_owned()]);
        db.save_likes_now(&likes).expect("save likes");
        let stats = db.storage_stats(&storage_paths(&state)).expect("stats");
        assert!(stats.database_bytes > 0);
        assert!(stats.free_space_bytes.is_none());

        let export_path = dir.join("export.json");
        export_library_to_path(&state, &export_path, false).expect("export");
        let exported: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&export_path).expect("read export"))
                .expect("parse export");
        assert_eq!(exported["format_version"], 1);
        assert_eq!(exported["include_paths"].as_bool(), Some(false));
        assert!(
            exported["collection"]["folders"]
                .as_array()
                .expect("folders")
                .is_empty()
        );

        let import_path = dir.join("import.json");
        let payload = serde_json::json!({
            "format_version": 1,
            "exported_at_secs": 1,
            "app_version": "0.1.2",
            "include_paths": false,
            "collection": {
                "folders": [{"id": "f1", "name": "Music", "added_at_secs": 1}],
                "tracks": []
            },
            "analyses": [],
            "history": [],
            "likes": [{"provider": "local", "source_id": "abc", "participant": "host"}],
            "notifications": []
        });
        fs::write(
            &import_path,
            serde_json::to_vec(&payload).expect("encode import"),
        )
        .expect("write import");
        let summary = import_library_from_path(&state, &import_path, "merge").expect("import");
        assert_eq!(summary.folders, 1);
        assert_eq!(summary.likes, 1);
        let likes = state.likes.lock().expect("likes").clone();
        assert_eq!(
            likes.get("local:abc").map(Vec::as_slice),
            Some(&["host".to_owned()][..])
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_runtime_memory_defaults_preserve_explicit_overrides() {
        use std::ffi::OsString;

        assert_eq!(
            linux_runtime_memory_defaults(|_| None),
            vec![
                ("WEBKIT_DISABLE_DMABUF_RENDERER", "1"),
                ("MALLOC_ARENA_MAX", "2"),
            ]
        );
        assert!(
            linux_runtime_memory_defaults(|key| match key {
                "WEBKIT_DISABLE_DMABUF_RENDERER" => Some(OsString::from("0")),
                "MALLOC_ARENA_MAX" => Some(OsString::from("4")),
                _ => None,
            })
            .is_empty()
        );
        assert_eq!(
            linux_runtime_memory_defaults(|key| match key {
                "MALLOC_ARENA_MAX" => Some(OsString::from("not-a-number")),
                _ => None,
            }),
            vec![("WEBKIT_DISABLE_DMABUF_RENDERER", "1")]
        );
        assert_eq!(
            linux_runtime_memory_defaults(|key| match key {
                "WEBKIT_DISABLE_DMABUF_RENDERER" => Some(OsString::new()),
                _ => None,
            }),
            vec![
                ("WEBKIT_DISABLE_DMABUF_RENDERER", "1"),
                ("MALLOC_ARENA_MAX", "2"),
            ]
        );
    }

    #[test]
    fn analysis_record_cache_bounds_records_and_preserves_candidates() {
        let mut cache = AnalysisRecordCache::default();
        let current = "youtube:current".to_owned();
        let next = "youtube:next".to_owned();
        let preserve = vec![current.clone(), next.clone()];
        cache.insert(current.clone(), TrackAnalysisData::default());
        cache.insert(next.clone(), TrackAnalysisData::default());
        for index in 0..(MAX_ANALYSIS_RECORDS_IN_MEMORY + 16) {
            cache.insert_preserving(
                format!("youtube:track-{index}"),
                TrackAnalysisData::default(),
                &preserve,
            );
        }
        assert_eq!(cache.len(), MAX_ANALYSIS_RECORDS_IN_MEMORY);
        assert!(cache.contains_key(&current));
        assert!(cache.contains_key(&next));
        assert!(!cache.contains_key("youtube:track-0"));
        assert!(!cache.contains_key("youtube:track-15"));
        assert!(cache.contains_key("youtube:track-18"));
    }

    #[test]
    fn analysis_record_cache_refreshes_order_and_clears_consistently() {
        let mut cache = AnalysisRecordCache::default();
        for index in 0..MAX_ANALYSIS_RECORDS_IN_MEMORY {
            cache.insert(format!("local:{index}"), TrackAnalysisData::default());
        }
        cache.insert("local:0".to_owned(), TrackAnalysisData::default());
        cache.insert("local:new".to_owned(), TrackAnalysisData::default());
        assert_eq!(cache.len(), MAX_ANALYSIS_RECORDS_IN_MEMORY);
        assert!(cache.contains_key("local:0"));
        assert!(!cache.contains_key("local:1"));
        cache.clear();
        assert!(cache.is_empty());
        assert!(cache.order.is_empty());
    }
}
