//! Persistent local music collection (Sounds / Collection).
//!
//! The Master keeps a host-only index of user folders and scanned audio files. In production the
//! canonical store is SQLite (`crate::db`); the legacy JSON index is retained only for migration,
//! backups and isolated tests. Audio files are always identified by opaque `source_id` values so
//! host filesystem paths never leave Tauri IPC or reach guests.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use party_analysis::TrackAnalysisData;
use party_media::{QualityInfo, quality_from_local_properties};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::{AnalysisJobRow, CollectionFilter, FolderRow, PartyDb, TrackRow};

const COLLECTION_VERSION: u32 = 2;
const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "m4b", "mp4", "aac", "flac", "wav", "caf", "ogg", "oga", "opus", "webm", "mkv",
];
const MAX_COLLECTION_FILE_BYTES: u64 = 1 << 30;
const MAX_TITLE_CHARS: usize = 300;
const MAX_ARTIST_CHARS: usize = 200;
const MAX_GENRE_CHARS: usize = 120;
const PROGRESS_EMIT_DELTA: f32 = 0.05;
const SCAN_PROGRESS_EMIT_DELTA: f32 = 0.05;
#[cfg(test)]
const LEGACY_SAF_ANALYSIS_ERROR: &str = "Audio analysis is not available for SAF folders yet.";
const SCAN_BATCH_SIZE: usize = 250;
const LOCATION_PATH: &str = "path";
const LOCATION_TREE: &str = "tree";
const DEFAULT_QUERY_LIMIT: u32 = 100;
const MAX_QUERY_LIMIT: u32 = 500;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn scan_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn default_pending_state() -> String {
    "pending".to_owned()
}

fn default_location_kind() -> String {
    LOCATION_PATH.to_owned()
}

fn default_available() -> bool {
    true
}

fn default_idle_scan_state() -> String {
    "idle".to_owned()
}

fn default_metadata_probed() -> bool {
    true
}

fn clean_metadata_text(raw: &str, max_chars: usize) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(max_chars).collect())
}

/// Analysis priority classes (lower rank is more important).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisPriority {
    ForegroundQueue,
    ManualReanalysis,
    BackgroundDiscovery,
}

impl AnalysisPriority {
    pub fn as_i64(self) -> i64 {
        match self {
            Self::BackgroundDiscovery => 0,
            Self::ManualReanalysis => 1,
            Self::ForegroundQueue => 2,
        }
    }

    #[allow(dead_code)]
    pub fn from_i64(value: i64) -> Self {
        match value {
            2 => Self::ForegroundQueue,
            1 => Self::ManualReanalysis,
            _ => Self::BackgroundDiscovery,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ForegroundQueue => "foreground_queue",
            Self::ManualReanalysis => "manual_reanalysis",
            Self::BackgroundDiscovery => "background_discovery",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CollectionAnalysisSummary {
    pub duration_secs: Option<f64>,
    pub bpm: Option<f64>,
    pub bpm_raw: Option<f64>,
    pub bpm_confidence: Option<f32>,
    pub musical_key: Option<String>,
    pub key_camelot: Option<String>,
    pub intro_energy: Option<f32>,
    pub outro_energy: Option<f32>,
    pub vocal_score: Option<f32>,
    pub rms_dbfs: Option<f32>,
    pub peak_dbfs: Option<f32>,
    pub style_tags: Vec<String>,
    pub confidence: f32,
    pub source: String,
}

impl CollectionAnalysisSummary {
    pub fn from_analysis(data: &TrackAnalysisData) -> Self {
        Self {
            duration_secs: (data.duration_secs.is_finite() && data.duration_secs > 0.0)
                .then_some(data.duration_secs),
            bpm: data.bpm,
            bpm_raw: data.bpm_raw,
            bpm_confidence: data.bpm.map(|_| data.bpm_confidence),
            musical_key: data.key_name.clone(),
            key_camelot: data.key_camelot.clone(),
            intro_energy: data.intro_energy,
            outro_energy: data.outro_energy,
            vocal_score: data.vocal_score,
            rms_dbfs: data.rms_dbfs,
            peak_dbfs: data.peak_dbfs,
            style_tags: data.style_tags.clone(),
            confidence: data.confidence,
            source: data.source.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CollectionFolderRecord {
    id: String,
    path: String,
    name: String,
    added_at_secs: u64,
    #[serde(default)]
    last_scanned_secs: Option<u64>,
    /// `path` for desktop filesystem folders, `tree` for Android SAF document trees.
    #[serde(default = "default_location_kind")]
    location_kind: String,
    /// Host-only persisted SAF tree URI. Never sent to guests.
    #[serde(default)]
    tree_uri: Option<String>,
    /// Availability flag for tree folders (revoked permission or provider errors).
    #[serde(default = "default_available")]
    available: bool,
    #[serde(default = "default_idle_scan_state")]
    scan_state: String,
    #[serde(default)]
    scan_checkpoint: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CollectionTrackRecord {
    source_id: String,
    folder_id: String,
    /// Native filesystem path for desktop tracks; empty for SAF document tracks.
    path: String,
    file_name: String,
    title: String,
    #[serde(default)]
    artist: Option<String>,
    #[serde(default)]
    album: Option<String>,
    #[serde(default)]
    album_artist: Option<String>,
    #[serde(default)]
    genre: Option<String>,
    #[serde(default)]
    year: Option<u16>,
    #[serde(default)]
    track_number: Option<u32>,
    #[serde(default)]
    disc_number: Option<u32>,
    #[serde(default)]
    container_format: Option<String>,
    #[serde(default)]
    bitrate_kbps: Option<u32>,
    #[serde(default)]
    sample_rate_hz: Option<u32>,
    #[serde(default)]
    bit_depth: Option<u8>,
    #[serde(default)]
    channels: Option<u8>,
    file_size: u64,
    modified_secs: u64,
    added_at_secs: u64,
    #[serde(default)]
    duration_secs: Option<f64>,
    #[serde(default)]
    analysis: Option<CollectionAnalysisSummary>,
    #[serde(default = "default_pending_state")]
    analysis_state: String,
    #[serde(default)]
    analysis_error: Option<String>,
    #[serde(default)]
    analyzed_at_secs: Option<u64>,
    #[serde(default = "default_location_kind")]
    location_kind: String,
    /// Host-only SAF tree URI for this track, when `location_kind == "tree"`.
    #[serde(default)]
    tree_uri: Option<String>,
    /// Host-only SAF document identifier, when `location_kind == "tree"`.
    #[serde(default)]
    document_id: Option<String>,
    #[serde(default = "default_available")]
    available: bool,
    #[serde(default = "default_metadata_probed")]
    metadata_probed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CollectionIndex {
    version: u32,
    #[serde(default)]
    folders: Vec<CollectionFolderRecord>,
    #[serde(default)]
    tracks: Vec<CollectionTrackRecord>,
}

impl Default for CollectionIndex {
    fn default() -> Self {
        Self {
            version: COLLECTION_VERSION,
            folders: Vec::new(),
            tracks: Vec::new(),
        }
    }
}

fn migrate_collection_index(mut index: CollectionIndex) -> Option<CollectionIndex> {
    match index.version {
        1 => {
            for folder in &mut index.folders {
                if folder.location_kind.is_empty() {
                    folder.location_kind = LOCATION_PATH.to_owned();
                }
                folder.tree_uri = None;
                folder.available = true;
            }
            for track in &mut index.tracks {
                if track.location_kind.is_empty() {
                    track.location_kind = LOCATION_PATH.to_owned();
                }
                track.tree_uri = None;
                track.document_id = None;
                track.available = true;
                track.metadata_probed = true;
            }
            index.version = COLLECTION_VERSION;
            Some(index)
        }
        COLLECTION_VERSION => Some(index),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CollectionFolderDto {
    pub id: String,
    pub name: String,
    pub path: String,
    /// How the folder is stored: native path on desktop, SAF tree on Android.
    pub location_kind: String,
    pub track_count: usize,
    pub analyzed_count: usize,
    pub pending_count: usize,
    pub failed_count: usize,
    #[serde(default)]
    pub unanalyzed_count: usize,
    #[serde(default)]
    pub metadata_probed_count: usize,
    #[serde(default)]
    pub metadata_pending_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_discovered_count: Option<u64>,
    pub available: bool,
    pub added_at_secs: u64,
    pub last_scanned_secs: Option<u64>,
    pub scan_state: String,
    pub scan_progress: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CollectionTrackDto {
    pub key: String,
    pub provider: String,
    pub source_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub year: Option<u16>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate_hz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityInfo>,
    pub liked: bool,
    pub like_count: u32,
    pub waveform_available: bool,
    pub duration_secs: Option<f64>,
    pub cached: bool,
    pub origin: String,
    pub folder_id: Option<String>,
    pub folder_name: Option<String>,
    pub file_name: Option<String>,
    pub added_at_secs: Option<u64>,
    pub file_size: Option<u64>,
    pub analysis_state: String,
    pub analysis_stage: Option<String>,
    pub analysis_progress: Option<f32>,
    pub analysis_error: Option<String>,
    #[serde(default)]
    pub metadata_probed: bool,
    pub analysis_source: String,
    pub bpm: Option<f64>,
    pub bpm_raw: Option<f64>,
    pub bpm_confidence: Option<f32>,
    pub musical_key: Option<String>,
    pub key_camelot: Option<String>,
    pub intro_energy: Option<f32>,
    pub outro_energy: Option<f32>,
    pub vocal_score: Option<f32>,
    pub rms_dbfs: Option<f32>,
    pub peak_dbfs: Option<f32>,
    pub style_tags: Vec<String>,
    pub confidence: f32,
    pub analyzed_at_secs: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CollectionSnapshotDto {
    pub folders: Vec<CollectionFolderDto>,
    pub tracks: Vec<CollectionTrackDto>,
    pub pending_count: usize,
    pub analyzing_count: usize,
    #[serde(default)]
    pub unanalyzed_count: usize,
    #[serde(default)]
    pub metadata_probed_count: usize,
    #[serde(default)]
    pub metadata_pending_count: usize,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CollectionSummaryDto {
    pub folders: Vec<CollectionFolderDto>,
    pub pending_count: usize,
    pub analyzing_count: usize,
    #[serde(default)]
    pub unanalyzed_count: usize,
    #[serde(default)]
    pub metadata_probed_count: usize,
    #[serde(default)]
    pub metadata_pending_count: usize,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CollectionMetadataDeltaDto {
    pub revision: u64,
    pub tracks: Vec<CollectionTrackDto>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CollectionRevisionDto {
    pub revision: u64,
    pub folders: usize,
    pub tracks: usize,
    pub pending_count: usize,
    pub analyzing_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CollectionProgressDto {
    pub stage: Option<String>,
    pub progress: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CollectionTrackInfo {
    pub title: String,
    pub artist: Option<String>,
    pub available: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollectionQueryDto {
    #[serde(default)]
    pub query: String,
    /// `all`, `folder` or `cache`.
    #[serde(default = "default_origin")]
    pub origin: String,
    #[serde(default)]
    pub liked_only: bool,
    #[serde(default)]
    pub style: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub year: Option<u16>,
    #[serde(default)]
    pub year_from: Option<u16>,
    #[serde(default)]
    pub year_to: Option<u16>,
    #[serde(default = "default_sort")]
    pub sort: String,
    #[serde(default = "default_query_limit")]
    pub limit: u32,
    #[serde(default)]
    pub offset: u32,
}

fn default_origin() -> String {
    "all".to_owned()
}

fn default_sort() -> String {
    "title".to_owned()
}

fn default_query_limit() -> u32 {
    DEFAULT_QUERY_LIMIT
}

impl Default for CollectionQueryDto {
    fn default() -> Self {
        Self {
            query: String::new(),
            origin: default_origin(),
            liked_only: false,
            style: None,
            artist: None,
            album: None,
            genre: None,
            format: None,
            year: None,
            year_from: None,
            year_to: None,
            sort: default_sort(),
            limit: default_query_limit(),
            offset: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CollectionPageDto {
    pub items: Vec<CollectionTrackDto>,
    pub total: usize,
    pub revision: u64,
    pub limit: u32,
    pub offset: u32,
    pub has_more: bool,
    pub next_offset: Option<u32>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CollectionFilterOptionsDto {
    pub artists: Vec<String>,
    pub albums: Vec<String>,
    pub genres: Vec<String>,
    pub years: Vec<u16>,
}

/// Document entry returned by the Android SAF tree scanner for `CollectionManager`.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeDocumentEntry {
    pub document_id: String,
    pub display_name: String,
    #[allow(dead_code)]
    pub mime_type: String,
    pub file_size: u64,
    pub modified_secs: u64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration_secs: Option<f64>,
}

/// Resolved local collection source used by playback/analysis integration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalSource {
    Path(PathBuf),
    Tree {
        tree_uri: String,
        document_id: String,
        file_name: String,
        file_size: Option<u64>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct CollectionJob {
    pub source_id: String,
    pub source: LocalSource,
    pub title: String,
    pub artist: Option<String>,
    pub force: bool,
    pub store_sidecar: PathBuf,
    pub priority: AnalysisPriority,
    pub attempts: u32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct MetadataUpdate {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub year: Option<u16>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub duration_secs: Option<f64>,
    pub container_format: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
}

fn apply_metadata_update_to_track(track: &mut CollectionTrackRecord, update: MetadataUpdate) {
    if let Some(value) = update.title {
        track.title = value;
    }
    if let Some(value) = update.artist {
        track.artist = Some(value);
    }
    if let Some(value) = update.album {
        track.album = Some(value);
    }
    if let Some(value) = update.album_artist {
        track.album_artist = Some(value);
    }
    if let Some(value) = update.genre {
        track.genre = Some(value);
    }
    if let Some(value) = update.year {
        track.year = Some(value);
    }
    if let Some(value) = update.track_number {
        track.track_number = Some(value);
    }
    if let Some(value) = update.disc_number {
        track.disc_number = Some(value);
    }
    if let Some(value) = update.duration_secs {
        track.duration_secs = Some(value);
    }
    if let Some(value) = update.container_format {
        track.container_format = Some(value);
    }
    if let Some(value) = update.bitrate_kbps {
        track.bitrate_kbps = Some(value);
    }
    if let Some(value) = update.sample_rate_hz {
        track.sample_rate_hz = Some(value);
    }
    if let Some(value) = update.bit_depth {
        track.bit_depth = Some(value);
    }
    if let Some(value) = update.channels {
        track.channels = Some(value);
    }
    track.metadata_probed = true;
}

#[derive(Clone, Debug)]
struct QueuedJob {
    source_id: String,
    force: bool,
    priority: AnalysisPriority,
    attempts: u32,
}

#[derive(Default)]
struct CollectionInner {
    index_path: Option<PathBuf>,
    store_dir: Option<PathBuf>,
    db: Option<Arc<PartyDb>>,
    index: CollectionIndex,
    jobs: Vec<QueuedJob>,
    progress: HashMap<String, CollectionProgressDto>,
    scan_progress: HashMap<String, f32>,
    scan_found: HashMap<String, u64>,
    metadata_inflight: HashSet<String>,
    metadata_cursor: usize,
    metadata_blocked: bool,
    configured: bool,
}

pub struct CollectionManager {
    inner: Mutex<CollectionInner>,
    revision: AtomicU64,
}

impl Default for CollectionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl CollectionManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(CollectionInner::default()),
            revision: AtomicU64::new(0),
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    fn bump_revision(&self) -> u64 {
        self.revision.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    }

    /// Legacy JSON configuration kept for migration and isolated tests.
    pub fn configure(&self, index_path: PathBuf, store_dir: PathBuf) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        inner.index_path = Some(index_path.clone());
        inner.store_dir = Some(store_dir.clone());
        inner.db = None;
        fs::create_dir_all(&store_dir)
            .map_err(|error| format!("create collection analysis dir: {error}"))?;
        if let Some(parent) = index_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|error| format!("create collection data dir: {error}"))?;
        }
        let index = fs::read_to_string(&index_path)
            .ok()
            .and_then(|text| serde_json::from_str::<CollectionIndex>(&text).ok())
            .and_then(migrate_collection_index)
            .unwrap_or_default();
        inner.index = index;
        inner.configured = true;
        inner.jobs.clear();
        inner.progress.clear();
        inner.scan_progress.clear();
        inner.scan_found.clear();
        inner.metadata_inflight.clear();
        inner.metadata_cursor = 0;
        inner.metadata_blocked = false;
        for track in &mut inner.index.tracks {
            if matches!(
                track.analysis_state.as_str(),
                "pending" | "analyzing" | "failed"
            ) {
                track.analysis_state = "unanalyzed".to_owned();
                track.analysis_error = None;
            }
        }
        self.persist_locked(&inner)?;
        self.bump_revision();
        Ok(())
    }

    /// Production configuration backed by the canonical SQLite database.
    pub fn configure_with_db(
        &self,
        db: Arc<PartyDb>,
        store_dir: PathBuf,
        legacy_index_path: Option<PathBuf>,
    ) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        inner.index_path = legacy_index_path;
        inner.store_dir = Some(store_dir.clone());
        inner.db = Some(db);
        fs::create_dir_all(&store_dir)
            .map_err(|error| format!("create collection analysis dir: {error}"))?;
        inner.configured = true;
        inner.progress.clear();
        inner.scan_progress.clear();
        inner.scan_found.clear();
        inner.metadata_inflight.clear();
        inner.metadata_cursor = 0;
        inner.metadata_blocked = false;
        self.hydrate_from_db_locked(&mut inner)?;
        self.bump_revision();
        Ok(())
    }

    fn hydrate_from_db_locked(&self, inner: &mut CollectionInner) -> Result<(), String> {
        let Some(db) = inner.db.clone() else {
            return Ok(());
        };
        let reset_saf_metadata = db.get_meta("saf_metadata_reset_v1")?.as_deref() != Some("1");
        db.reset_collection_analysis_to_on_demand(reset_saf_metadata)?;
        let folders = db.load_folders()?;
        let rows = db.load_collection_tracks()?;
        let analyses = db.load_local_analyses().unwrap_or_default();
        inner.index = CollectionIndex {
            version: COLLECTION_VERSION,
            folders: folders.into_iter().map(folder_record_from_row).collect(),
            tracks: rows
                .into_iter()
                .map(|row| {
                    let analysis = analyses
                        .get(&row.source_id)
                        .map(CollectionAnalysisSummary::from_analysis)
                        .or_else(|| row.summary.as_ref().map(summary_from_row));
                    track_record_from_row(row, analysis)
                })
                .collect(),
        };
        inner.jobs.clear();
        inner.progress.clear();
        inner.scan_progress.clear();
        inner.scan_found.clear();
        inner.metadata_inflight.clear();
        inner.metadata_cursor = 0;
        inner.metadata_blocked = false;
        for track in &mut inner.index.tracks {
            if matches!(
                track.analysis_state.as_str(),
                "pending" | "analyzing" | "failed"
            ) {
                track.analysis_state = "unanalyzed".to_owned();
                track.analysis_error = None;
            }
        }
        Ok(())
    }

    pub fn reload_from_db(&self) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        if !inner.configured || inner.db.is_none() {
            return Ok(());
        }
        self.hydrate_from_db_locked(&mut inner)?;
        drop(inner);
        self.bump_revision();
        Ok(())
    }

    #[allow(dead_code)]
    pub fn revision_summary(&self) -> CollectionRevisionDto {
        let revision = self.revision();
        let Ok(inner) = self.inner.lock() else {
            return CollectionRevisionDto {
                revision,
                folders: 0,
                tracks: 0,
                pending_count: 0,
                analyzing_count: 0,
            };
        };
        let pending_count = inner
            .index
            .tracks
            .iter()
            .filter(|track| {
                !inner.progress.contains_key(&track.source_id) && track.analysis_state == "pending"
            })
            .count();
        let analyzing_count = inner
            .index
            .tracks
            .iter()
            .filter(|track| inner.progress.contains_key(&track.source_id))
            .count();
        CollectionRevisionDto {
            revision,
            folders: inner.index.folders.len(),
            tracks: inner.index.tracks.len(),
            pending_count,
            analyzing_count,
        }
    }

    pub fn snapshot(&self) -> CollectionSnapshotDto {
        let revision = self.revision();
        let (mut snapshot, db) = {
            let Ok(inner) = self.inner.lock() else {
                return CollectionSnapshotDto {
                    folders: Vec::new(),
                    tracks: Vec::new(),
                    pending_count: 0,
                    analyzing_count: 0,
                    unanalyzed_count: 0,
                    metadata_probed_count: 0,
                    metadata_pending_count: 0,
                    revision,
                };
            };
            let folder_names: HashMap<&str, &str> = inner
                .index
                .folders
                .iter()
                .map(|folder| (folder.id.as_str(), folder.name.as_str()))
                .collect();
            let mut analyzed_by_folder: HashMap<&str, usize> = HashMap::new();
            let mut pending_by_folder: HashMap<&str, usize> = HashMap::new();
            let mut failed_by_folder: HashMap<&str, usize> = HashMap::new();
            let mut unanalyzed_by_folder: HashMap<&str, usize> = HashMap::new();
            let mut metadata_probed_by_folder: HashMap<&str, usize> = HashMap::new();
            let mut metadata_pending_by_folder: HashMap<&str, usize> = HashMap::new();
            let mut total_by_folder: HashMap<&str, usize> = HashMap::new();
            let tracks: Vec<CollectionTrackDto> = inner
                .index
                .tracks
                .iter()
                .map(|track| {
                    let entry = inner.progress.get(&track.source_id);
                    let analysis_state = if entry.is_some() {
                        "analyzing"
                    } else {
                        track.analysis_state.as_str()
                    };
                    *total_by_folder.entry(&track.folder_id).or_default() += 1;
                    match analysis_state {
                        "done" => *analyzed_by_folder.entry(&track.folder_id).or_default() += 1,
                        "failed" => *failed_by_folder.entry(&track.folder_id).or_default() += 1,
                        "pending" => *pending_by_folder.entry(&track.folder_id).or_default() += 1,
                        "unanalyzed" => {
                            *unanalyzed_by_folder.entry(&track.folder_id).or_default() += 1
                        }
                        _ => {}
                    }
                    if track.metadata_probed {
                        *metadata_probed_by_folder
                            .entry(&track.folder_id)
                            .or_default() += 1;
                    } else {
                        *metadata_pending_by_folder
                            .entry(&track.folder_id)
                            .or_default() += 1;
                    }
                    let summary = track.analysis.as_ref();
                    let is_tree = track.location_kind == LOCATION_TREE;
                    let track_available = if is_tree {
                        track.available
                    } else {
                        Path::new(&track.path).is_file()
                    };
                    CollectionTrackDto {
                        key: format!("local:{}", track.source_id),
                        provider: "local".to_owned(),
                        source_id: track.source_id.clone(),
                        title: track.title.clone(),
                        artist: track.artist.clone(),
                        album: track.album.clone(),
                        album_artist: track.album_artist.clone(),
                        genre: track.genre.clone(),
                        year: track.year,
                        track_number: track.track_number,
                        disc_number: track.disc_number,
                        format: track.container_format.clone(),
                        bitrate_kbps: track.bitrate_kbps,
                        sample_rate_hz: track.sample_rate_hz,
                        bit_depth: track.bit_depth,
                        channels: track.channels,
                        quality: local_quality_for_record(track),
                        liked: false,
                        like_count: 0,
                        waveform_available: false,
                        duration_secs: summary
                            .and_then(|value| value.duration_secs)
                            .or(track.duration_secs),
                        cached: track_available,
                        origin: "folder".to_owned(),
                        folder_id: Some(track.folder_id.clone()),
                        folder_name: folder_names
                            .get(track.folder_id.as_str())
                            .map(|name| (*name).to_owned()),
                        file_name: Some(track.file_name.clone()),
                        added_at_secs: Some(track.added_at_secs),
                        file_size: Some(track.file_size),
                        analysis_state: analysis_state.to_owned(),
                        analysis_stage: entry.and_then(|value| value.stage.clone()),
                        analysis_progress: entry.and_then(|value| value.progress),
                        analysis_error: (analysis_state == "failed").then(|| {
                            track.analysis_error.clone().unwrap_or_else(|| {
                                "Analysis failed. Try reanalyzing this track.".to_owned()
                            })
                        }),
                        metadata_probed: track.metadata_probed,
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
                        analyzed_at_secs: track.analyzed_at_secs,
                    }
                })
                .collect();
            let folders: Vec<CollectionFolderDto> = inner
                .index
                .folders
                .iter()
                .map(|folder| {
                    let is_tree = folder.location_kind == LOCATION_TREE;
                    CollectionFolderDto {
                        id: folder.id.clone(),
                        name: folder.name.clone(),
                        path: if is_tree {
                            folder.tree_uri.clone().unwrap_or_default()
                        } else {
                            folder.path.clone()
                        },
                        location_kind: folder.location_kind.clone(),
                        track_count: *total_by_folder.get(folder.id.as_str()).unwrap_or(&0),
                        analyzed_count: *analyzed_by_folder.get(folder.id.as_str()).unwrap_or(&0),
                        pending_count: *pending_by_folder.get(folder.id.as_str()).unwrap_or(&0),
                        failed_count: *failed_by_folder.get(folder.id.as_str()).unwrap_or(&0),
                        unanalyzed_count: *unanalyzed_by_folder
                            .get(folder.id.as_str())
                            .unwrap_or(&0),
                        metadata_probed_count: *metadata_probed_by_folder
                            .get(folder.id.as_str())
                            .unwrap_or(&0),
                        metadata_pending_count: *metadata_pending_by_folder
                            .get(folder.id.as_str())
                            .unwrap_or(&0),
                        scan_discovered_count: inner.scan_found.get(folder.id.as_str()).copied(),
                        available: if is_tree {
                            folder.available
                        } else {
                            Path::new(&folder.path).is_dir()
                        },
                        added_at_secs: folder.added_at_secs,
                        last_scanned_secs: folder.last_scanned_secs,
                        scan_state: folder.scan_state.clone(),
                        scan_progress: inner.scan_progress.get(folder.id.as_str()).copied(),
                    }
                })
                .collect();
            let pending_count = tracks
                .iter()
                .filter(|track| track.analysis_state == "pending")
                .count();
            let analyzing_count = tracks
                .iter()
                .filter(|track| track.analysis_state == "analyzing")
                .count();
            let unanalyzed_count = tracks
                .iter()
                .filter(|track| track.analysis_state == "unanalyzed")
                .count();
            let metadata_probed_count = tracks.iter().filter(|track| track.metadata_probed).count();
            let metadata_pending_count = tracks.len().saturating_sub(metadata_probed_count);
            (
                CollectionSnapshotDto {
                    folders,
                    tracks,
                    pending_count,
                    analyzing_count,
                    unanalyzed_count,
                    metadata_probed_count,
                    metadata_pending_count,
                    revision,
                },
                inner.db.clone(),
            )
        };
        if let Some(db) = db
            && let Ok((likes, waveforms)) = db.collection_likes_and_waveforms()
        {
            for track in &mut snapshot.tracks {
                if let Some((liked, count)) = likes.get(&track.source_id) {
                    track.liked = *liked;
                    track.like_count = *count;
                }
                if let Some(file_size) = waveforms.get(&track.source_id) {
                    track.waveform_available =
                        track.file_size.is_some_and(|size| size == *file_size);
                }
            }
        }
        snapshot
    }

    /// Registers a path folder immediately so the UI can show it as queued before the
    /// background worker starts scanning.
    pub fn register_path_folder(&self, raw_path: &str) -> Result<String, String> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err("Enter a folder path.".to_owned());
        }
        let canonical = fs::canonicalize(trimmed)
            .map_err(|error| format!("Folder not found or unreadable: {error}"))?;
        if !canonical.is_dir() {
            return Err("The selected path is not a folder.".to_owned());
        }
        let canonical_text = canonical.to_string_lossy().to_string();
        let folder_id = hash_id("folder", &canonical_text, 16);
        let folder_name = canonical
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Music folder")
            .to_owned();
        let scanned_at = now_secs();
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        if !inner.configured {
            return Err("Collection storage is not initialized.".to_owned());
        }
        let previous = inner
            .index
            .folders
            .iter()
            .find(|folder| folder.id == folder_id)
            .cloned();
        let scan_state = if previous
            .as_ref()
            .is_some_and(|folder| folder.scan_state == "scanning")
        {
            "scanning".to_owned()
        } else {
            "queued".to_owned()
        };
        let record = CollectionFolderRecord {
            id: folder_id.clone(),
            path: canonical_text,
            name: folder_name,
            added_at_secs: previous
                .as_ref()
                .map(|folder| folder.added_at_secs)
                .unwrap_or(scanned_at),
            last_scanned_secs: previous
                .as_ref()
                .and_then(|folder| folder.last_scanned_secs),
            location_kind: LOCATION_PATH.to_owned(),
            tree_uri: None,
            available: true,
            scan_state,
            scan_checkpoint: previous
                .as_ref()
                .and_then(|folder| folder.scan_checkpoint.clone()),
        };
        upsert_folder_record(&mut inner.index, record);
        inner.scan_progress.remove(&folder_id);
        inner.scan_found.remove(&folder_id);
        if inner.db.is_none() {
            self.persist_locked(&inner)?;
        } else if let Some(db) = inner.db.clone()
            && let Some(folder) = inner
                .index
                .folders
                .iter()
                .find(|folder| folder.id == folder_id)
                .cloned()
        {
            db.upsert_folder(&folder_to_row(&folder))?;
        }
        drop(inner);
        self.bump_revision();
        Ok(folder_id)
    }

    /// Registers an Android SAF tree immediately as queued before scanning its documents.
    #[allow(dead_code)]
    pub fn register_tree_folder(
        &self,
        tree_uri: &str,
        display_name: &str,
    ) -> Result<String, String> {
        let tree_uri = tree_uri.trim();
        if tree_uri.is_empty() {
            return Err("The selected folder has no usable document tree URI.".to_owned());
        }
        let scanned_at = now_secs();
        let folder_id = hash_id("folder-tree", tree_uri, 16);
        let folder_name = clean_metadata_text(display_name, MAX_TITLE_CHARS)
            .unwrap_or_else(|| "Music folder".to_owned());
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        if !inner.configured {
            return Err("Collection storage is not initialized.".to_owned());
        }
        let previous = inner
            .index
            .folders
            .iter()
            .find(|folder| folder.id == folder_id)
            .cloned();
        let scan_state = if previous
            .as_ref()
            .is_some_and(|folder| folder.scan_state == "scanning")
        {
            "scanning".to_owned()
        } else {
            "queued".to_owned()
        };
        let record = CollectionFolderRecord {
            id: folder_id.clone(),
            path: tree_uri.to_owned(),
            name: folder_name,
            added_at_secs: previous
                .as_ref()
                .map(|folder| folder.added_at_secs)
                .unwrap_or(scanned_at),
            last_scanned_secs: previous
                .as_ref()
                .and_then(|folder| folder.last_scanned_secs),
            location_kind: LOCATION_TREE.to_owned(),
            tree_uri: Some(tree_uri.to_owned()),
            available: true,
            scan_state,
            scan_checkpoint: Some("{\"phase\":\"tree_scan\"}".to_owned()),
        };
        upsert_folder_record(&mut inner.index, record);
        inner.scan_progress.remove(&folder_id);
        inner.scan_found.remove(&folder_id);
        if inner.db.is_none() {
            self.persist_locked(&inner)?;
        } else if let Some(db) = inner.db.clone()
            && let Some(folder) = inner
                .index
                .folders
                .iter()
                .find(|folder| folder.id == folder_id)
                .cloned()
        {
            db.upsert_folder(&folder_to_row(&folder))?;
        }
        drop(inner);
        self.bump_revision();
        Ok(folder_id)
    }

    pub fn mark_folder_scanning(&self, folder_id: &str) -> Result<bool, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        let Some(position) = inner
            .index
            .folders
            .iter()
            .position(|folder| folder.id == folder_id)
        else {
            return Ok(false);
        };
        {
            let folder = &mut inner.index.folders[position];
            folder.scan_state = "scanning".to_owned();
            folder.available = true;
        }
        inner.scan_progress.remove(folder_id);
        inner.scan_found.remove(folder_id);
        let row = folder_to_row(&inner.index.folders[position]);
        let db = inner.db.clone();
        if let Some(db) = db {
            db.upsert_folder(&row)?;
        } else {
            let inner = &inner;
            self.persist_locked(inner)?;
        }
        drop(inner);
        self.bump_revision();
        Ok(true)
    }

    pub fn finish_folder_scan_state(
        &self,
        folder_id: &str,
        available: Option<bool>,
    ) -> Result<bool, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        let Some(position) = inner
            .index
            .folders
            .iter()
            .position(|folder| folder.id == folder_id)
        else {
            inner.scan_progress.remove(folder_id);
            inner.scan_found.remove(folder_id);
            return Ok(false);
        };
        {
            let folder = &mut inner.index.folders[position];
            folder.scan_state = "idle".to_owned();
            folder.scan_checkpoint = None;
            if let Some(available) = available {
                folder.available = available;
            }
        }
        inner.scan_progress.remove(folder_id);
        inner.scan_found.remove(folder_id);
        let row = folder_to_row(&inner.index.folders[position]);
        let db = inner.db.clone();
        if let Some(db) = db {
            db.upsert_folder(&row)?;
        } else {
            self.persist_locked(&inner)?;
        }
        drop(inner);
        self.bump_revision();
        Ok(true)
    }

    /// Updates visible scan progress (0..1, `None` = indeterminate). Returns whether the
    /// change is large enough to emit a progress snapshot.
    pub fn set_scan_progress(&self, folder_id: &str, progress: Option<f32>) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        if !inner
            .index
            .folders
            .iter()
            .any(|folder| folder.id == folder_id)
        {
            return false;
        }
        let previous = inner.scan_progress.get(folder_id).copied();
        match progress {
            Some(value) => {
                let next = if value.is_finite() {
                    value.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let changed = match previous {
                    Some(old) => (old - next).abs() >= SCAN_PROGRESS_EMIT_DELTA,
                    None => true,
                };
                inner.scan_progress.insert(folder_id.to_owned(), next);
                changed
            }
            None => {
                let changed = previous.is_some();
                inner.scan_progress.remove(folder_id);
                changed
            }
        }
    }

    /// Records how many entries a running folder scan has discovered so far.
    #[allow(dead_code)]
    pub fn set_scan_found(&self, folder_id: &str, count: u64) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        if !inner
            .index
            .folders
            .iter()
            .any(|folder| folder.id == folder_id)
        {
            return false;
        }
        let changed = if count == 0 {
            inner.scan_found.remove(folder_id).is_some()
        } else {
            inner.scan_found.insert(folder_id.to_owned(), count) != Some(count)
        };
        if !changed {
            return false;
        }
        drop(inner);
        self.bump_revision();
        true
    }

    /// Returns `(location_kind, path_or_tree_uri, name)` for lightweight command lookups.
    pub fn folder_location(&self, folder_id: &str) -> Option<(String, String, String)> {
        let inner = self.inner.lock().ok()?;
        let folder = inner
            .index
            .folders
            .iter()
            .find(|folder| folder.id == folder_id)?;
        let value = if folder.location_kind == LOCATION_TREE {
            folder.tree_uri.clone().unwrap_or_default()
        } else {
            folder.path.clone()
        };
        Some((folder.location_kind.clone(), value, folder.name.clone()))
    }

    /// Folders whose persisted scan was interrupted and should be resumed at startup.
    pub fn folders_needing_resume(&self) -> Vec<(String, String, String, String)> {
        self.inner
            .lock()
            .ok()
            .map(|inner| {
                inner
                    .index
                    .folders
                    .iter()
                    .filter(|folder| {
                        folder.scan_state != "idle"
                            && if folder.location_kind == LOCATION_TREE {
                                folder.available
                            } else {
                                Path::new(&folder.path).is_dir()
                            }
                    })
                    .map(|folder| {
                        let value = if folder.location_kind == LOCATION_TREE {
                            folder.tree_uri.clone().unwrap_or_default()
                        } else {
                            folder.path.clone()
                        };
                        (
                            folder.id.clone(),
                            folder.location_kind.clone(),
                            value,
                            folder.name.clone(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn add_folder(&self, raw_path: &str) -> Result<(), String> {
        self.add_folder_with_progress(raw_path, &mut |_| {}, None)
    }

    pub fn scan_folder_with_progress(
        &self,
        raw_path: &str,
        progress_cb: &mut dyn FnMut(Option<f32>),
        cancel: Option<&AtomicBool>,
    ) -> Result<(), String> {
        self.add_folder_with_progress(raw_path, progress_cb, cancel)
    }

    fn add_folder_with_progress(
        &self,
        raw_path: &str,
        progress_cb: &mut dyn FnMut(Option<f32>),
        cancel: Option<&AtomicBool>,
    ) -> Result<(), String> {
        if scan_cancelled(cancel) {
            return Err("scan cancelled".to_owned());
        }
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err("Enter a folder path.".to_owned());
        }
        let canonical = fs::canonicalize(trimmed)
            .map_err(|error| format!("Folder not found or unreadable: {error}"))?;
        if !canonical.is_dir() {
            return Err("The selected path is not a folder.".to_owned());
        }
        let canonical_text = canonical.to_string_lossy().to_string();
        let folder_id = hash_id("folder", &canonical_text, 16);
        let folder_name = canonical
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Music folder")
            .to_owned();
        let store_dir = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| "Collection lock is poisoned.".to_owned())?;
            if !inner.configured {
                return Err("Collection storage is not initialized.".to_owned());
            }
            inner
                .store_dir
                .clone()
                .ok_or_else(|| "Collection storage is not initialized.".to_owned())?
        };
        let scanned_at = now_secs();
        progress_cb(None);
        let walked = walk_audio_files(&canonical)?;
        if scan_cancelled(cancel) {
            return Err("scan cancelled".to_owned());
        }
        let scanned: Vec<ScannedPath> = walked
            .into_iter()
            .map(|path| {
                let metadata = fs::metadata(&path).ok();
                let file_size = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
                let modified_secs = metadata
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs())
                    .unwrap_or(0);
                let path_text = path.to_string_lossy().to_string();
                let file_name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Untitled")
                    .to_owned();
                ScannedPath {
                    source_id: hash_id("file", &path_text, 32),
                    path_text,
                    file_name,
                    file_size,
                    modified_secs,
                    path,
                }
            })
            .collect();
        let present_ids: HashSet<String> = scanned
            .iter()
            .map(|entry| entry.source_id.clone())
            .collect();

        let (existing_tracks, folder_paths, db, existing_folder) = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| "Collection lock is poisoned.".to_owned())?;
            let folder_paths: HashMap<String, PathBuf> = inner
                .index
                .folders
                .iter()
                .map(|folder| (folder.id.clone(), PathBuf::from(&folder.path)))
                .collect();
            (
                inner.index.tracks.clone(),
                folder_paths,
                inner.db.clone(),
                inner
                    .index
                    .folders
                    .iter()
                    .find(|folder| folder.id == folder_id)
                    .cloned(),
            )
        };
        let existing_by_source: HashMap<String, CollectionTrackRecord> = existing_tracks
            .into_iter()
            .map(|track| (track.source_id.clone(), track))
            .collect();
        let resume_last_path = existing_folder
            .as_ref()
            .and_then(|folder| folder.scan_checkpoint.as_deref())
            .and_then(parse_scan_checkpoint_last_path);
        let existing_checkpoint = existing_folder
            .as_ref()
            .and_then(|folder| folder.scan_checkpoint.clone());
        let folder_added_at = existing_folder
            .as_ref()
            .map(|folder| folder.added_at_secs)
            .unwrap_or(scanned_at);
        let folder_last_scanned = existing_folder
            .as_ref()
            .and_then(|folder| folder.last_scanned_secs);

        // Register the folder as scanning immediately so a crash records an active scan.
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| "Collection lock is poisoned.".to_owned())?;
            upsert_folder_record(
                &mut inner.index,
                CollectionFolderRecord {
                    id: folder_id.clone(),
                    path: canonical_text.clone(),
                    name: folder_name.clone(),
                    added_at_secs: folder_added_at,
                    last_scanned_secs: folder_last_scanned,
                    location_kind: LOCATION_PATH.to_owned(),
                    tree_uri: None,
                    available: true,
                    scan_state: "scanning".to_owned(),
                    scan_checkpoint: existing_checkpoint,
                },
            );
            inner.scan_found.remove(&folder_id);
            if inner.db.is_none() {
                self.persist_locked(&inner)?;
            } else if let Some(db) = inner.db.clone()
                && let Some(folder) = inner
                    .index
                    .folders
                    .iter()
                    .find(|folder| folder.id == folder_id)
                    .cloned()
            {
                db.upsert_folder(&folder_to_row(&folder))?;
            }
        }

        let total_scanned = scanned.len().max(1);
        progress_cb(Some(0.0));
        let mut processed = 0usize;
        for chunk in scanned.chunks(SCAN_BATCH_SIZE) {
            if scan_cancelled(cancel) {
                return Err("scan cancelled".to_owned());
            }
            struct PreparedFile {
                entry: ScannedPath,
                tags: Option<TrackTags>,
                needs_probe: bool,
                claimed_from_ancestor: bool,
                content_changed: bool,
            }
            let mut prepared = Vec::with_capacity(chunk.len());
            for entry in chunk {
                let existing = existing_by_source.get(&entry.source_id);
                let claimed_from_ancestor = existing
                    .and_then(|track| folder_paths.get(&track.folder_id))
                    .is_some_and(|other| other != &canonical && canonical.starts_with(other));
                let belongs_other = existing.is_some_and(|track| track.folder_id != folder_id);
                if !claimed_from_ancestor && belongs_other {
                    continue;
                }
                let content_changed = match existing {
                    None => true,
                    Some(track) => {
                        track.file_size != entry.file_size
                            || track.modified_secs != entry.modified_secs
                            || track.path != entry.path_text
                            || track.location_kind != LOCATION_PATH
                    }
                };
                let metadata_missing = existing.is_none_or(|track| !track.metadata_probed);
                let resume_skip = resume_last_path
                    .as_deref()
                    .is_some_and(|last| entry.path_text.as_str() <= last)
                    && existing.is_some_and(|track| !content_changed && track.metadata_probed);
                let needs_probe =
                    !resume_skip && existing.is_some() && (content_changed || metadata_missing);
                let is_new = existing.is_none() && !resume_skip;
                prepared.push(PreparedFile {
                    tags: None,
                    needs_probe: needs_probe || is_new,
                    claimed_from_ancestor,
                    content_changed,
                    entry: entry.clone(),
                });
            }
            // Tag probing happens without the collection lock held.
            for item in &mut prepared {
                if item.needs_probe {
                    item.tags = Some(probe_audio_metadata(&item.entry.path));
                }
            }
            let checkpoint_processed = processed + chunk.len();
            let last_path = chunk
                .last()
                .map(|entry| entry.path_text.clone())
                .unwrap_or_default();
            let checkpoint = format_scan_checkpoint(&last_path, checkpoint_processed);
            let mut db_upserts: Vec<TrackRow> = Vec::new();
            let mut db_jobs_remove: Vec<String> = Vec::new();
            let mut db_invalidated: Vec<String> = Vec::new();
            let folder_snapshot;
            {
                let mut inner = self
                    .inner
                    .lock()
                    .map_err(|_| "Collection lock is poisoned.".to_owned())?;
                for item in prepared {
                    let entry = &item.entry;
                    if let Some(index) = inner
                        .index
                        .tracks
                        .iter()
                        .position(|track| track.source_id == entry.source_id)
                    {
                        if let Some(tags) = item.tags.as_ref() {
                            let content_changed = item.content_changed
                                || inner.index.tracks[index].file_size != entry.file_size
                                || inner.index.tracks[index].modified_secs != entry.modified_secs
                                || inner.index.tracks[index].path != entry.path_text;
                            let state_before = inner.index.tracks[index].analysis_state.clone();
                            let had_derived_analysis = inner.index.tracks[index].analysis.is_some()
                                || inner.index.tracks[index].analyzed_at_secs.is_some()
                                || inner.index.tracks[index].analysis_error.is_some();
                            let reset_analysis = content_changed
                                || (state_before != "done"
                                    && (state_before != "unanalyzed" || had_derived_analysis));
                            {
                                let track = &mut inner.index.tracks[index];
                                track.folder_id = folder_id.clone();
                                track.path = entry.path_text.clone();
                                track.location_kind = LOCATION_PATH.to_owned();
                                track.tree_uri = None;
                                track.document_id = None;
                                track.available = true;
                                track.file_name = entry.file_name.clone();
                                track.title = tags.title.clone();
                                track.artist = tags.artist.clone();
                                track.album = tags.album.clone();
                                track.album_artist = tags.album_artist.clone();
                                track.genre = tags.genre.clone();
                                track.year = tags.year;
                                track.track_number = tags.track_number;
                                track.disc_number = tags.disc_number;
                                track.container_format = tags.container_format.clone();
                                track.bitrate_kbps = tags.bitrate_kbps;
                                track.sample_rate_hz = tags.sample_rate_hz;
                                track.bit_depth = tags.bit_depth;
                                track.channels = tags.channels;
                                track.metadata_probed = tags.metadata_probed;
                                track.file_size = entry.file_size;
                                track.modified_secs = entry.modified_secs;
                                if content_changed {
                                    track.analysis = None;
                                    track.analyzed_at_secs = None;
                                    track.analysis_state = "unanalyzed".to_owned();
                                    track.analysis_error = None;
                                    track.duration_secs = tags.duration_secs;
                                    db_invalidated.push(entry.source_id.clone());
                                } else {
                                    if track.analysis_state != "done" {
                                        track.analysis = None;
                                        track.analyzed_at_secs = None;
                                        track.analysis_state = "unanalyzed".to_owned();
                                        track.analysis_error = None;
                                    }
                                    if track.duration_secs.is_none() {
                                        track.duration_secs = tags.duration_secs;
                                    }
                                }
                                db_upserts.push(track_to_row(track));
                            }
                            if reset_analysis {
                                inner.jobs.retain(|job| job.source_id != entry.source_id);
                                inner.progress.remove(&entry.source_id);
                                inner.metadata_inflight.remove(&entry.source_id);
                                db_jobs_remove.push(entry.source_id.clone());
                            }
                        } else {
                            // Unchanged file: still re-home a track claimed from an ancestor.
                            let state_before = inner.index.tracks[index].analysis_state.clone();
                            let had_derived_analysis = inner.index.tracks[index].analysis.is_some()
                                || inner.index.tracks[index].analyzed_at_secs.is_some()
                                || inner.index.tracks[index].analysis_error.is_some();
                            let reset_analysis = state_before != "done"
                                && (state_before != "unanalyzed" || had_derived_analysis);
                            {
                                let track = &mut inner.index.tracks[index];
                                let mut changed = false;
                                if state_before != "done" {
                                    track.analysis = None;
                                    track.analyzed_at_secs = None;
                                    track.analysis_state = "unanalyzed".to_owned();
                                    track.analysis_error = None;
                                    changed |= reset_analysis;
                                }
                                if track.folder_id != folder_id
                                    || item.claimed_from_ancestor
                                    || track.location_kind != LOCATION_PATH
                                {
                                    track.folder_id = folder_id.clone();
                                    track.path = entry.path_text.clone();
                                    track.location_kind = LOCATION_PATH.to_owned();
                                    track.tree_uri = None;
                                    track.document_id = None;
                                    track.available = true;
                                    changed = true;
                                }
                                if changed {
                                    db_upserts.push(track_to_row(track));
                                }
                            }
                            if reset_analysis {
                                inner.jobs.retain(|job| job.source_id != entry.source_id);
                                inner.progress.remove(&entry.source_id);
                                inner.metadata_inflight.remove(&entry.source_id);
                                db_jobs_remove.push(entry.source_id.clone());
                            }
                        }
                    } else {
                        let tags = item
                            .tags
                            .clone()
                            .unwrap_or_else(|| TrackTags::from_filename(&entry.path));
                        let record = CollectionTrackRecord {
                            source_id: entry.source_id.clone(),
                            folder_id: folder_id.clone(),
                            path: entry.path_text.clone(),
                            file_name: entry.file_name.clone(),
                            title: tags.title,
                            artist: tags.artist,
                            album: tags.album,
                            album_artist: tags.album_artist,
                            genre: tags.genre,
                            year: tags.year,
                            track_number: tags.track_number,
                            disc_number: tags.disc_number,
                            container_format: tags.container_format,
                            bitrate_kbps: tags.bitrate_kbps,
                            sample_rate_hz: tags.sample_rate_hz,
                            bit_depth: tags.bit_depth,
                            channels: tags.channels,
                            file_size: entry.file_size,
                            modified_secs: entry.modified_secs,
                            added_at_secs: scanned_at,
                            duration_secs: tags.duration_secs,
                            analysis: None,
                            analysis_state: "unanalyzed".to_owned(),
                            analysis_error: None,
                            analyzed_at_secs: None,
                            location_kind: LOCATION_PATH.to_owned(),
                            tree_uri: None,
                            document_id: None,
                            available: true,
                            metadata_probed: tags.metadata_probed,
                        };
                        db_upserts.push(track_to_row(&record));
                        inner.index.tracks.push(record);
                    }
                }
                if let Some(folder) = inner
                    .index
                    .folders
                    .iter_mut()
                    .find(|folder| folder.id == folder_id)
                {
                    folder.scan_state = "scanning".to_owned();
                    folder.scan_checkpoint = Some(checkpoint.clone());
                }
                if inner.db.is_none() {
                    self.persist_locked(&inner)?;
                }
                folder_snapshot = inner
                    .index
                    .folders
                    .iter()
                    .find(|folder| folder.id == folder_id)
                    .cloned()
                    .map(|folder| folder_to_row(&folder))
                    .unwrap_or_else(|| FolderRow {
                        id: folder_id.clone(),
                        path: canonical_text.clone(),
                        name: folder_name.clone(),
                        added_at_secs: folder_added_at,
                        last_scanned_secs: folder_last_scanned,
                        scan_state: "scanning".to_owned(),
                        scan_checkpoint: Some(checkpoint.clone()),
                        location_kind: LOCATION_PATH.to_owned(),
                        tree_uri: None,
                        available: true,
                    });
            }
            if let Some(db) = &db {
                db.apply_scan_batch(
                    &folder_snapshot,
                    &db_upserts,
                    &[],
                    &[],
                    &db_jobs_remove,
                    &db_invalidated,
                    "scanning",
                    Some(checkpoint.as_str()),
                    None,
                )?;
            }
            processed = checkpoint_processed;
            progress_cb(Some(
                (processed as f32 / total_scanned as f32).clamp(0.0, 1.0),
            ));
        }

        let mut removed_ids = Vec::new();
        let folder_snapshot;
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| "Collection lock is poisoned.".to_owned())?;
            inner.index.tracks.retain(|track| {
                if track.folder_id == folder_id && !present_ids.contains(&track.source_id) {
                    removed_ids.push(track.source_id.clone());
                    false
                } else {
                    true
                }
            });
            if !removed_ids.is_empty() {
                let removed_set: HashSet<&str> = removed_ids.iter().map(String::as_str).collect();
                inner
                    .jobs
                    .retain(|job| !removed_set.contains(job.source_id.as_str()));
                for source_id in &removed_ids {
                    inner.progress.remove(source_id);
                    inner.metadata_inflight.remove(source_id);
                    let _ = fs::remove_file(local_sidecar_path(&store_dir, source_id));
                }
            }
            if let Some(folder) = inner
                .index
                .folders
                .iter_mut()
                .find(|folder| folder.id == folder_id)
            {
                folder.scan_state = "idle".to_owned();
                folder.scan_checkpoint = None;
                folder.last_scanned_secs = Some(scanned_at);
            }
            inner.scan_progress.remove(&folder_id);
            inner.scan_found.remove(&folder_id);
            if inner.db.is_none() {
                self.persist_locked(&inner)?;
            }
            folder_snapshot = inner
                .index
                .folders
                .iter()
                .find(|folder| folder.id == folder_id)
                .cloned()
                .map(|folder| folder_to_row(&folder))
                .unwrap_or_else(|| FolderRow {
                    id: folder_id.clone(),
                    path: canonical_text.clone(),
                    name: folder_name.clone(),
                    added_at_secs: folder_added_at,
                    last_scanned_secs: Some(scanned_at),
                    scan_state: "idle".to_owned(),
                    scan_checkpoint: None,
                    location_kind: LOCATION_PATH.to_owned(),
                    tree_uri: None,
                    available: true,
                });
        }
        if let Some(db) = &db {
            if removed_ids.len() <= SCAN_BATCH_SIZE {
                db.apply_scan_batch(
                    &folder_snapshot,
                    &[],
                    &removed_ids,
                    &[],
                    &[],
                    &[],
                    "idle",
                    None,
                    Some(scanned_at),
                )?;
            } else {
                let mut removing_folder = folder_snapshot.clone();
                removing_folder.scan_state = "scanning".to_owned();
                removing_folder.scan_checkpoint = Some("{\"phase\":\"removing\"}".to_owned());
                for chunk in removed_ids.chunks(SCAN_BATCH_SIZE) {
                    db.apply_scan_batch(
                        &removing_folder,
                        &[],
                        chunk,
                        &[],
                        &[],
                        &[],
                        "scanning",
                        removing_folder.scan_checkpoint.as_deref(),
                        None,
                    )?;
                }
                db.apply_scan_batch(
                    &folder_snapshot,
                    &[],
                    &[],
                    &[],
                    &[],
                    &[],
                    "idle",
                    None,
                    Some(scanned_at),
                )?;
            }
        }
        self.bump_revision();
        Ok(())
    }

    /// Adds or rescans an Android SAF document tree without copying files into app storage.
    #[allow(dead_code)]
    pub fn add_tree_folder(
        &self,
        tree_uri: &str,
        display_name: &str,
        entries: Vec<TreeDocumentEntry>,
    ) -> Result<(), String> {
        let tree_uri = tree_uri.trim();
        if tree_uri.is_empty() {
            return Err("The selected folder has no usable document tree URI.".to_owned());
        }
        let scanned_at = now_secs();
        let folder_id = hash_id("folder-tree", tree_uri, 16);
        let folder_name = clean_metadata_text(display_name, MAX_TITLE_CHARS)
            .unwrap_or_else(|| "Music folder".to_owned());
        let store_dir = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| "Collection lock is poisoned.".to_owned())?;
            if !inner.configured {
                return Err("Collection storage is not initialized.".to_owned());
            }
            inner
                .store_dir
                .clone()
                .ok_or_else(|| "Collection storage is not initialized.".to_owned())?
        };
        let mut removed_ids = Vec::new();
        let mut db_upserts: Vec<TrackRow> = Vec::new();
        let mut db_jobs_remove: Vec<String> = Vec::new();
        let mut db_invalidated: Vec<String> = Vec::new();
        let db;
        let folder_snapshot;
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| "Collection lock is poisoned.".to_owned())?;
            db = inner.db.clone();
            let added_at_secs = inner
                .index
                .folders
                .iter()
                .find(|folder| folder.id == folder_id)
                .map(|folder| folder.added_at_secs)
                .unwrap_or(scanned_at);
            upsert_folder_record(
                &mut inner.index,
                CollectionFolderRecord {
                    id: folder_id.clone(),
                    path: tree_uri.to_owned(),
                    name: folder_name.clone(),
                    added_at_secs,
                    last_scanned_secs: Some(scanned_at),
                    location_kind: LOCATION_TREE.to_owned(),
                    tree_uri: Some(tree_uri.to_owned()),
                    available: true,
                    scan_state: "idle".to_owned(),
                    scan_checkpoint: None,
                },
            );
            inner.scan_progress.remove(&folder_id);
            inner.scan_found.remove(&folder_id);
            let mut scanned_ids: HashSet<String> = HashSet::new();
            let mut track_indices: HashMap<String, usize> = inner
                .index
                .tracks
                .iter()
                .enumerate()
                .map(|(index, track)| (track.source_id.clone(), index))
                .collect();
            for entry in entries {
                let document_id = entry.document_id.trim();
                if document_id.is_empty() {
                    continue;
                }
                let display_name = entry.display_name.trim();
                if !is_tree_audio_entry(display_name, &entry.mime_type) {
                    continue;
                }
                if entry.file_size > MAX_COLLECTION_FILE_BYTES {
                    continue;
                }
                let source_value = format!("{tree_uri}\0{document_id}");
                let source_id = hash_id("tree", &source_value, 32);
                scanned_ids.insert(source_id.clone());
                let (fallback_title, fallback_artist) =
                    metadata_from_filename(Path::new(display_name));
                let title = entry
                    .title
                    .as_deref()
                    .and_then(|text| clean_metadata_text(text, MAX_TITLE_CHARS))
                    .unwrap_or(fallback_title);
                let artist = entry
                    .artist
                    .as_deref()
                    .and_then(|text| clean_metadata_text(text, MAX_ARTIST_CHARS))
                    .or(fallback_artist);
                let existing = track_indices.get(&source_id).copied();
                if let Some(index) = existing {
                    let content_changed = {
                        let track = &inner.index.tracks[index];
                        track.file_size != entry.file_size
                            || track.modified_secs != entry.modified_secs
                            || track.file_name != display_name
                            || track.tree_uri.as_deref() != Some(tree_uri)
                            || track.document_id.as_deref() != Some(document_id)
                            || track.location_kind != LOCATION_TREE
                    };
                    let state_before = inner.index.tracks[index].analysis_state.clone();
                    let metadata_probed_before = inner.index.tracks[index].metadata_probed;
                    let had_derived_analysis = inner.index.tracks[index].analysis.is_some()
                        || inner.index.tracks[index].analyzed_at_secs.is_some()
                        || inner.index.tracks[index].analysis_error.is_some();
                    let needs_fallback_metadata = content_changed || !metadata_probed_before;
                    let reset_analysis = content_changed
                        || (state_before != "done"
                            && (state_before != "unanalyzed" || had_derived_analysis));
                    {
                        let track = &mut inner.index.tracks[index];
                        track.folder_id = folder_id.clone();
                        track.path.clear();
                        track.location_kind = LOCATION_TREE.to_owned();
                        track.tree_uri = Some(tree_uri.to_owned());
                        track.document_id = Some(document_id.to_owned());
                        track.available = true;
                        track.file_name = display_name.to_owned();
                        track.file_size = entry.file_size;
                        track.modified_secs = entry.modified_secs;
                        if needs_fallback_metadata {
                            track.title = title;
                            track.artist = artist;
                            track.container_format =
                                container_format_from_extension(Path::new(display_name));
                            track.album = None;
                            track.album_artist = None;
                            track.genre = None;
                            track.year = None;
                            track.track_number = None;
                            track.disc_number = None;
                            track.bitrate_kbps = None;
                            track.sample_rate_hz = None;
                            track.bit_depth = None;
                            track.channels = None;
                            track.metadata_probed = false;
                        }
                        if content_changed {
                            track.analysis = None;
                            track.analyzed_at_secs = None;
                            track.analysis_state = "unanalyzed".to_owned();
                            track.analysis_error = None;
                            track.duration_secs = entry.duration_secs;
                            db_invalidated.push(source_id.clone());
                        } else {
                            if track.analysis_state != "done" {
                                track.analysis = None;
                                track.analyzed_at_secs = None;
                                track.analysis_state = "unanalyzed".to_owned();
                                track.analysis_error = None;
                            }
                            if track.duration_secs.is_none() {
                                track.duration_secs = entry.duration_secs;
                            }
                        }
                        db_upserts.push(track_to_row(track));
                    }
                    if reset_analysis {
                        inner.jobs.retain(|job| job.source_id != source_id);
                        inner.progress.remove(&source_id);
                        inner.metadata_inflight.remove(&source_id);
                        db_jobs_remove.push(source_id.clone());
                    }
                } else {
                    let record = CollectionTrackRecord {
                        source_id: source_id.clone(),
                        folder_id: folder_id.clone(),
                        path: String::new(),
                        file_name: display_name.to_owned(),
                        title,
                        artist,
                        album: None,
                        album_artist: None,
                        genre: None,
                        year: None,
                        track_number: None,
                        disc_number: None,
                        container_format: container_format_from_extension(Path::new(display_name)),
                        bitrate_kbps: None,
                        sample_rate_hz: None,
                        bit_depth: None,
                        channels: None,
                        file_size: entry.file_size,
                        modified_secs: entry.modified_secs,
                        added_at_secs: scanned_at,
                        duration_secs: entry.duration_secs,
                        analysis: None,
                        analysis_state: "unanalyzed".to_owned(),
                        analysis_error: None,
                        analyzed_at_secs: None,
                        location_kind: LOCATION_TREE.to_owned(),
                        tree_uri: Some(tree_uri.to_owned()),
                        document_id: Some(document_id.to_owned()),
                        available: true,
                        metadata_probed: false,
                    };
                    db_upserts.push(track_to_row(&record));
                    track_indices.insert(source_id.clone(), inner.index.tracks.len());
                    inner.index.tracks.push(record);
                }
            }
            inner.index.tracks.retain(|track| {
                if track.folder_id == folder_id && !scanned_ids.contains(&track.source_id) {
                    removed_ids.push(track.source_id.clone());
                    false
                } else {
                    true
                }
            });
            if !removed_ids.is_empty() {
                let removed_set: HashSet<&str> = removed_ids.iter().map(String::as_str).collect();
                inner
                    .jobs
                    .retain(|job| !removed_set.contains(job.source_id.as_str()));
                for source_id in &removed_ids {
                    inner.progress.remove(source_id);
                    inner.metadata_inflight.remove(source_id);
                    db_jobs_remove.push(source_id.clone());
                    let _ = fs::remove_file(local_sidecar_path(&store_dir, source_id));
                }
            }
            inner.scan_progress.remove(&folder_id);
            inner.scan_found.remove(&folder_id);
            if inner.db.is_none() {
                self.persist_locked(&inner)?;
            }
            folder_snapshot = inner
                .index
                .folders
                .iter()
                .find(|folder| folder.id == folder_id)
                .cloned()
                .map(|folder| folder_to_row(&folder));
        }
        if let (Some(db), Some(folder_snapshot)) = (db, folder_snapshot) {
            if db_upserts.len() <= SCAN_BATCH_SIZE && removed_ids.len() <= SCAN_BATCH_SIZE {
                db.apply_scan_batch(
                    &folder_snapshot,
                    &db_upserts,
                    &removed_ids,
                    &[],
                    &db_jobs_remove,
                    &db_invalidated,
                    "idle",
                    None,
                    Some(scanned_at),
                )?;
            } else {
                let mut scanning_folder = folder_snapshot.clone();
                scanning_folder.scan_state = "scanning".to_owned();
                scanning_folder.scan_checkpoint = Some("{\"phase\":\"tree_scan\"}".to_owned());
                let mut jobs_removed = false;
                for chunk in db_upserts.chunks(SCAN_BATCH_SIZE) {
                    let jobs_to_remove: &[String] =
                        if jobs_removed { &[] } else { &db_jobs_remove };
                    db.apply_scan_batch(
                        &scanning_folder,
                        chunk,
                        &[],
                        &[],
                        jobs_to_remove,
                        &db_invalidated,
                        "scanning",
                        scanning_folder.scan_checkpoint.as_deref(),
                        None,
                    )?;
                    jobs_removed = true;
                }
                for chunk in removed_ids.chunks(SCAN_BATCH_SIZE) {
                    let jobs: &[String] = if jobs_removed { &[] } else { &db_jobs_remove };
                    db.apply_scan_batch(
                        &scanning_folder,
                        &[],
                        chunk,
                        &[],
                        jobs,
                        &[],
                        "scanning",
                        scanning_folder.scan_checkpoint.as_deref(),
                        None,
                    )?;
                    jobs_removed = true;
                }
                db.apply_scan_batch(
                    &folder_snapshot,
                    &[],
                    &[],
                    &[],
                    &[],
                    &[],
                    "idle",
                    None,
                    Some(scanned_at),
                )?;
            }
        }
        self.bump_revision();
        Ok(())
    }

    /// Lists tree folders so startup can verify persisted Android URI permissions.
    #[allow(dead_code)]
    pub fn tree_folders(&self) -> Vec<(String, String)> {
        self.inner
            .lock()
            .ok()
            .map(|inner| {
                inner
                    .index
                    .folders
                    .iter()
                    .filter(|folder| folder.location_kind == LOCATION_TREE)
                    .filter_map(|folder| {
                        folder
                            .tree_uri
                            .clone()
                            .map(|tree_uri| (folder.id.clone(), tree_uri))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Returns the persisted SAF tree URI for a tree folder, if applicable.
    #[allow(dead_code)]
    pub fn folder_tree_uri(&self, folder_id: &str) -> Option<String> {
        let inner = self.inner.lock().ok()?;
        inner
            .index
            .folders
            .iter()
            .find(|folder| folder.id == folder_id && folder.location_kind == LOCATION_TREE)
            .and_then(|folder| folder.tree_uri.clone())
    }

    /// Marks a tree folder and its tracks unavailable/available without deleting cached analysis.
    #[allow(dead_code)]
    pub fn set_tree_folder_available(
        &self,
        folder_id: &str,
        available: bool,
    ) -> Result<bool, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        let Some(folder) = inner
            .index
            .folders
            .iter_mut()
            .find(|folder| folder.id == folder_id && folder.location_kind == LOCATION_TREE)
        else {
            return Ok(false);
        };
        let mut changed = folder.available != available;
        folder.available = available;
        let mut changed_rows = Vec::new();
        for track in &mut inner.index.tracks {
            if track.folder_id == folder_id
                && track.location_kind == LOCATION_TREE
                && track.available != available
            {
                track.available = available;
                changed = true;
                changed_rows.push(track_to_row(track));
            }
        }
        if changed {
            let db = inner.db.clone();
            if db.is_none() {
                self.persist_locked(&inner)?;
            } else if let (Some(db), Some(folder_row)) = (
                db,
                inner
                    .index
                    .folders
                    .iter()
                    .find(|folder| folder.id == folder_id)
                    .map(folder_to_row),
            ) {
                db.apply_scan_batch(
                    &folder_row,
                    &changed_rows,
                    &[],
                    &[],
                    &[],
                    &[],
                    &folder_row.scan_state.clone(),
                    folder_row.scan_checkpoint.as_deref(),
                    folder_row.last_scanned_secs,
                )?;
            }
            drop(inner);
            self.bump_revision();
        }
        Ok(true)
    }

    /// Marks the owning tree folder unavailable when direct access reports a revoked permission.
    #[allow(dead_code)]
    pub fn mark_tree_source_unavailable(&self, source_id: &str) -> Result<bool, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        let Some(folder_id) = inner
            .index
            .tracks
            .iter()
            .find(|track| track.source_id == source_id)
            .filter(|track| track.location_kind == LOCATION_TREE)
            .map(|track| track.folder_id.clone())
        else {
            return Ok(false);
        };
        let mut changed = false;
        for folder in &mut inner.index.folders {
            if folder.id == folder_id && folder.available {
                folder.available = false;
                changed = true;
            }
        }
        let mut changed_rows = Vec::new();
        for track in &mut inner.index.tracks {
            if track.folder_id == folder_id && track.available {
                track.available = false;
                changed = true;
                changed_rows.push(track_to_row(track));
            }
        }
        if changed {
            let db = inner.db.clone();
            if db.is_none() {
                self.persist_locked(&inner)?;
            } else if let (Some(db), Some(folder_row)) = (
                db,
                inner
                    .index
                    .folders
                    .iter()
                    .find(|folder| folder.id == folder_id)
                    .map(folder_to_row),
            ) {
                db.apply_scan_batch(
                    &folder_row,
                    &changed_rows,
                    &[],
                    &[],
                    &[],
                    &[],
                    &folder_row.scan_state.clone(),
                    folder_row.scan_checkpoint.as_deref(),
                    folder_row.last_scanned_secs,
                )?;
            }
            drop(inner);
            self.bump_revision();
        }
        Ok(true)
    }

    #[allow(dead_code)]
    pub fn rescan_folder(&self, folder_id: &str) -> Result<(), String> {
        let path = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| "Collection lock is poisoned.".to_owned())?;
            let folder = inner
                .index
                .folders
                .iter()
                .find(|folder| folder.id == folder_id)
                .ok_or_else(|| "Folder is not in the collection.".to_owned())?;
            if folder.location_kind == LOCATION_TREE {
                return Err(
                    "SAF folders must be rescanned through the Android document provider."
                        .to_owned(),
                );
            }
            folder.path.clone()
        };
        self.add_folder(&path)
    }

    /// Resumes interrupted folder scans persisted with a checkpoint.
    #[allow(dead_code)]
    pub fn resume_pending_scans(&self) -> usize {
        let paths: Vec<String> = match self.inner.lock() {
            Ok(inner) => inner
                .index
                .folders
                .iter()
                .filter(|folder| {
                    folder.location_kind == LOCATION_PATH
                        && folder.scan_state != "idle"
                        && Path::new(&folder.path).is_dir()
                })
                .map(|folder| folder.path.clone())
                .collect(),
            Err(_) => Vec::new(),
        };
        let mut resumed = 0usize;
        for path in paths {
            if self.add_folder(&path).is_ok() {
                resumed += 1;
            }
        }
        resumed
    }

    pub fn remove_folder(&self, folder_id: &str) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        let Some(position) = inner
            .index
            .folders
            .iter()
            .position(|folder| folder.id == folder_id)
        else {
            return Err("Folder is not in the collection.".to_owned());
        };
        let store_dir = inner.store_dir.clone();
        let removed_ids: HashSet<String> = inner
            .index
            .tracks
            .iter()
            .filter(|track| track.folder_id == folder_id)
            .map(|track| track.source_id.clone())
            .collect();
        inner.index.folders.remove(position);
        inner.scan_progress.remove(folder_id);
        inner.scan_found.remove(folder_id);
        inner
            .index
            .tracks
            .retain(|track| track.folder_id != folder_id);
        inner
            .jobs
            .retain(|job| !removed_ids.contains(&job.source_id));
        inner
            .metadata_inflight
            .retain(|source_id| !removed_ids.contains(source_id));
        inner.metadata_blocked = false;
        inner.metadata_cursor = 0;
        for source_id in &removed_ids {
            inner.progress.remove(source_id);
            if let Some(dir) = &store_dir {
                let _ = fs::remove_file(local_sidecar_path(dir, source_id));
            }
        }
        if let Some(db) = inner.db.clone() {
            db.delete_folder(folder_id)?;
        } else {
            self.persist_locked(&inner)?;
        }
        drop(inner);
        self.bump_revision();
        Ok(())
    }

    /// Internal migration/test helper for legacy manual reanalysis jobs.
    ///
    /// The public Tauri command and UI entry points were removed in spec 034: heavy DJ
    /// analysis is strictly on-demand, so production code must not queue library-wide jobs.
    #[allow(dead_code)]
    pub fn reanalyze(&self, source_ids: Option<Vec<String>>) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        let wanted: Option<HashSet<String>> = source_ids.map(|ids| ids.into_iter().collect());
        if wanted.as_ref().is_some_and(HashSet::is_empty) {
            return Err("Select at least one track to reanalyze.".to_owned());
        }
        let db = inner.db.clone();
        let mut matched = 0usize;
        let mut pending_jobs = Vec::new();
        let mut failed_ids = Vec::new();
        for track in &mut inner.index.tracks {
            if let Some(wanted_set) = wanted.as_ref()
                && !wanted_set.contains(&track.source_id)
            {
                continue;
            }
            matched += 1;
            let available = if track.location_kind == LOCATION_TREE {
                track.available
            } else {
                Path::new(&track.path).is_file()
            };
            if !available {
                track.analysis_state = "failed".to_owned();
                failed_ids.push(track.source_id.clone());
                continue;
            }
            track.analysis = None;
            track.analyzed_at_secs = None;
            track.analysis_state = "pending".to_owned();
            track.analysis_error = None;
            pending_jobs.push(track.source_id.clone());
        }
        if wanted.is_some() && matched == 0 {
            return Err("The selected tracks are not in the collection.".to_owned());
        }
        for source_id in &pending_jobs {
            let attempts = existing_job_attempts(&inner.jobs, source_id);
            insert_job_ordered(
                &mut inner.jobs,
                source_id.clone(),
                true,
                AnalysisPriority::ManualReanalysis,
                attempts,
            );
        }
        if let Some(db) = db {
            for source_id in &pending_jobs {
                let _ = db.invalidate_track_analysis(source_id);
                db.upsert_analysis_job(&AnalysisJobRow {
                    source_id: source_id.clone(),
                    priority: AnalysisPriority::ManualReanalysis.as_i64(),
                    force: true,
                    attempts: 0,
                    enqueued_at_secs: now_secs(),
                })?;
            }
            for source_id in &failed_ids {
                let _ = db.update_track_analysis_state(source_id, "failed", None, None);
                let _ = db.remove_analysis_job(source_id);
            }
            let _ = self.persist_locked(&inner);
        } else {
            self.persist_locked(&inner)?;
        }
        drop(inner);
        self.bump_revision();
        Ok(())
    }

    /// Legacy/test helper retained for migration and collection job tests. Production
    /// analysis no longer claims library-wide background jobs (spec 034).
    #[allow(dead_code)]
    pub fn claim_next_job(&self) -> Option<CollectionJob> {
        let mut inner = self.inner.lock().ok()?;
        let mut changed = false;
        let mut claimed = None;
        loop {
            if inner.jobs.is_empty() {
                break;
            }
            // Jobs are kept ordered by priority (best first) then FIFO within a priority.
            let mut best_index = 0usize;
            for (index, job) in inner.jobs.iter().enumerate().skip(1) {
                if job.priority < inner.jobs[best_index].priority {
                    best_index = index;
                }
            }
            let queued = inner.jobs.remove(best_index);
            let Some(index) = inner
                .index
                .tracks
                .iter()
                .position(|track| track.source_id == queued.source_id)
            else {
                if let Some(db) = inner.db.clone() {
                    let _ = db.remove_analysis_job(&queued.source_id);
                }
                continue;
            };
            let source_result = {
                let track = &inner.index.tracks[index];
                if track.location_kind == LOCATION_TREE {
                    if !track.available {
                        Err("Folder access is unavailable. Pick the folder again to re-authorize it."
                            .to_owned())
                    } else {
                        match (track.tree_uri.clone(), track.document_id.clone()) {
                            (Some(tree_uri), Some(document_id)) => Ok(LocalSource::Tree {
                                tree_uri,
                                document_id,
                                file_name: track.file_name.clone(),
                                file_size: (track.file_size > 0).then_some(track.file_size),
                            }),
                            _ => Err("SAF document reference is missing.".to_owned()),
                        }
                    }
                } else {
                    let path = PathBuf::from(&track.path);
                    if path.is_file() {
                        Ok(LocalSource::Path(path))
                    } else {
                        Err("Audio file is missing from disk.".to_owned())
                    }
                }
            };
            let source = match source_result {
                Ok(source) => source,
                Err(error) => {
                    inner.index.tracks[index].analysis_state = "failed".to_owned();
                    inner.index.tracks[index].analysis_error = Some(error.clone());
                    inner.progress.remove(&queued.source_id);
                    if let Some(db) = inner.db.clone() {
                        let _ = db.fail_collection_analysis(&queued.source_id, &error);
                    }
                    changed = true;
                    continue;
                }
            };
            let Some(store_dir) = inner.store_dir.clone() else {
                inner.jobs.insert(0, queued);
                break;
            };
            let attempts = if let Some(db) = inner.db.clone() {
                db.update_track_analysis_state(&queued.source_id, "analyzing", None, None)
                    .ok();
                db.bump_analysis_job_attempts(&queued.source_id)
                    .unwrap_or(queued.attempts.saturating_add(1))
            } else {
                queued.attempts
            };
            let track = &inner.index.tracks[index];
            let source_id = track.source_id.clone();
            let job = CollectionJob {
                source_id: source_id.clone(),
                source,
                title: track.title.clone(),
                artist: track.artist.clone(),
                force: queued.force,
                store_sidecar: local_sidecar_path(&store_dir, &source_id),
                priority: queued.priority,
                attempts,
            };
            inner.progress.insert(
                source_id,
                CollectionProgressDto {
                    stage: Some("decoding".to_owned()),
                    progress: Some(0.05),
                },
            );
            claimed = Some(job);
            break;
        }
        if changed && inner.db.is_none() {
            let _ = self.persist_locked(&inner);
        }
        if changed {
            self.bump_revision();
        }
        claimed
    }

    pub fn requeue_job(&self, job: CollectionJob) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.progress.remove(&job.source_id);
            inner
                .jobs
                .retain(|queued| queued.source_id != job.source_id);
            requeue_job_ordered(
                &mut inner.jobs,
                job.source_id.clone(),
                job.force,
                job.priority,
                job.attempts,
            );
            let db = inner.db.clone();
            if let Some(db) = db {
                let _ = db.upsert_analysis_job(&AnalysisJobRow {
                    source_id: job.source_id.clone(),
                    priority: job.priority.as_i64(),
                    force: job.force,
                    attempts: job.attempts,
                    enqueued_at_secs: now_secs(),
                });
                let _ = db.update_track_analysis_state(&job.source_id, "pending", None, None);
            } else {
                let _ = self.persist_locked(&inner);
            }
        }
    }

    /// Updates per-track analysis progress. Returns `true` when the visible state changed
    /// enough to warrant emitting a snapshot update.
    pub fn set_progress(
        &self,
        source_id: &str,
        stage: Option<String>,
        progress: Option<f32>,
    ) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        if !inner
            .index
            .tracks
            .iter()
            .any(|track| track.source_id == source_id)
        {
            return false;
        }
        let entry = inner
            .progress
            .entry(source_id.to_owned())
            .or_insert(CollectionProgressDto {
                stage: None,
                progress: None,
            });
        let stage_changed = entry.stage != stage;
        let progress_changed = match (entry.progress, progress) {
            (Some(previous), Some(next)) => (previous - next).abs() >= PROGRESS_EMIT_DELTA,
            (None, Some(_)) => true,
            _ => false,
        };
        entry.stage = stage;
        entry.progress = progress;
        stage_changed || progress_changed
    }

    pub fn clear_progress(&self, source_id: &str) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        let removed = inner.progress.remove(source_id).is_some();
        if removed {
            drop(inner);
            self.bump_revision();
        }
        removed
    }

    pub fn finish_job(
        &self,
        source_id: &str,
        result: Result<TrackAnalysisData, String>,
    ) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        inner.progress.remove(source_id);
        inner.jobs.retain(|job| job.source_id != source_id);
        let db = inner.db.clone();
        let Some(index) = inner
            .index
            .tracks
            .iter()
            .position(|track| track.source_id == source_id)
        else {
            if let Some(dir) = &inner.store_dir {
                let _ = fs::remove_file(local_sidecar_path(dir, source_id));
            }
            if let Some(db) = db {
                let _ = db.remove_analysis_job(source_id);
            }
            return Ok(());
        };
        match result {
            Ok(data) => {
                let track = &mut inner.index.tracks[index];
                if data.duration_secs.is_finite() && data.duration_secs > 0.0 {
                    track.duration_secs = Some(data.duration_secs);
                }
                track.analysis = Some(CollectionAnalysisSummary::from_analysis(&data));
                track.analysis_state = "done".to_owned();
                track.analysis_error = None;
                track.analyzed_at_secs = Some(now_secs());
                if let Some(db) = db {
                    db.finish_collection_analysis(source_id, &data)?;
                } else {
                    self.persist_locked(&inner)?;
                }
            }
            Err(error) => {
                let track = &mut inner.index.tracks[index];
                track.analysis_state = "failed".to_owned();
                track.analysis_error = Some(error.clone());
                if let Some(db) = db {
                    db.fail_collection_analysis(source_id, &error)?;
                } else {
                    self.persist_locked(&inner)?;
                }
            }
        }
        drop(inner);
        self.bump_revision();
        Ok(())
    }

    /// Promotes one track out of the low-priority collection queue for foreground queue/current
    /// analysis, clearing its persisted background job row so it is not duplicated.
    pub fn promote_job_to_foreground(&self, source_id: &str) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        let had_job = inner.jobs.iter().any(|job| job.source_id == source_id);
        inner.jobs.retain(|job| job.source_id != source_id);
        let found = if let Some(track) = inner
            .index
            .tracks
            .iter_mut()
            .find(|track| track.source_id == source_id)
        {
            track.analysis_state = "analyzing".to_owned();
            track.analysis_error = None;
            true
        } else {
            false
        };
        if !found {
            return false;
        }
        let db = inner.db.clone();
        if let Some(db) = db {
            let _ = db.remove_analysis_job(source_id);
            let _ = db.update_track_analysis_state(source_id, "analyzing", None, None);
        } else {
            let _ = self.persist_locked(&inner);
        }
        drop(inner);
        self.bump_revision();
        had_job
    }

    /// Returns a cancelled/obsolete foreground local analysis to the unanalyzed on-demand state.
    pub fn reset_cancelled_foreground(&self, source_id: &str) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.progress.remove(source_id);
        inner.jobs.retain(|job| job.source_id != source_id);
        if let Some(track) = inner
            .index
            .tracks
            .iter_mut()
            .find(|track| track.source_id == source_id)
        {
            track.analysis_state = "unanalyzed".to_owned();
            track.analysis_error = None;
        }
        let db = inner.db.clone();
        if let Some(db) = db {
            let _ = db.remove_analysis_job(source_id);
            let _ = db.update_track_analysis_state(source_id, "unanalyzed", None, None);
        } else {
            let _ = self.persist_locked(&inner);
        }
        drop(inner);
        self.bump_revision();
    }

    /// Stops residual legacy/manual background DJ analysis: clears the persisted job queue,
    /// cancels non-done/non-failed states back to on-demand and preserves completed results.
    /// Returns the number of queued jobs that were discarded.
    pub fn stop_background_analysis(&self) -> Result<usize, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        let queued = inner.jobs.len();
        inner.jobs.clear();
        let inflight: HashSet<String> = inner.progress.keys().cloned().collect();
        for track in &mut inner.index.tracks {
            if matches!(
                track.analysis_state.as_str(),
                "pending" | "analyzing" | "failed"
            ) && !inflight.contains(&track.source_id)
            {
                track.analysis_state = "unanalyzed".to_owned();
                track.analysis_error = None;
            }
        }
        let db = inner.db.clone();
        if let Some(db) = db {
            db.reset_collection_analysis_to_on_demand(false)?;
        } else {
            self.persist_locked(&inner)?;
        }
        drop(inner);
        self.bump_revision();
        Ok(queued)
    }

    pub fn analysis_done(&self, source_id: &str) -> bool {
        let Ok(inner) = self.inner.lock() else {
            return false;
        };
        inner
            .index
            .tracks
            .iter()
            .find(|track| track.source_id == source_id)
            .is_some_and(|track| track.analysis_state == "done" && track.analysis.is_some())
    }

    /// Loads the full persisted DJ analysis record for a completed local track.
    ///
    /// The in-memory `analysis_records` map starts empty after a restart, while the
    /// collection only keeps the lightweight summary. Rehydrating the full record is
    /// required for Up-next insights and Auto-DJ features, and prevents already analyzed
    /// local tracks from being skipped forever by the on-demand window.
    pub fn analysis_record(&self, source_id: &str) -> Option<TrackAnalysisData> {
        let (track, db, store_dir) = {
            let inner = self.inner.lock().ok()?;
            let track = inner
                .index
                .tracks
                .iter()
                .find(|track| track.source_id == source_id)?;
            if track.analysis_state != "done" || track.analysis.is_none() {
                return None;
            }
            (track.clone(), inner.db.clone(), inner.store_dir.clone())
        };
        let expected_size = (track.file_size > 0).then_some(track.file_size);
        if let Some(db) = db {
            if let Ok(Some(data)) = db.load_analysis("local", source_id, expected_size) {
                return Some(data);
            }
            // Legacy rows can omit file size; still validate the stored record against
            // itself so a malformed cache is never applied.
            if expected_size.is_some()
                && let Ok(Some(data)) = db.load_analysis("local", source_id, None)
            {
                return Some(data);
            }
        }
        let store_dir = store_dir?;
        let expected_size = expected_size.unwrap_or(track.file_size);
        party_analysis::AnalysisEngine::read_valid_sidecar_file(
            &local_sidecar_path(&store_dir, source_id),
            expected_size,
        )
    }

    pub fn claim_metadata_batch(&self, limit: usize) -> Vec<(String, LocalSource)> {
        let limit = limit.max(1);
        let Ok(mut inner) = self.inner.lock() else {
            return Vec::new();
        };
        let track_count = inner.index.tracks.len();
        if track_count == 0 {
            return Vec::new();
        }
        let start = inner.metadata_cursor.min(track_count);
        let mut index = start;
        let mut scanned = 0usize;
        let mut claimed: Vec<(String, LocalSource)> = Vec::new();
        let mut new_inflight: Vec<String> = Vec::new();
        while scanned < track_count && claimed.len() < limit {
            if index >= track_count {
                index = 0;
            }
            let track = &inner.index.tracks[index];
            if !track.metadata_probed
                && !inner.metadata_inflight.contains(&track.source_id)
                && let Some(source) = source_for_record(&inner, track)
            {
                new_inflight.push(track.source_id.clone());
                claimed.push((track.source_id.clone(), source));
            }
            index += 1;
            scanned += 1;
        }
        inner.metadata_cursor = if index >= track_count { 0 } else { index };
        let any_unprobed = inner
            .index
            .tracks
            .iter()
            .any(|track| !track.metadata_probed);
        inner.metadata_blocked = claimed.is_empty() && any_unprobed;
        for source_id in new_inflight {
            inner.metadata_inflight.insert(source_id);
        }
        claimed
    }

    /// Persists a metadata batch outside the collection lock, then applies it in memory.
    /// Updates whose source was removed or rescanned while probing are ignored.
    pub fn apply_metadata_batch(&self, updates: Vec<(String, MetadataUpdate)>) -> Vec<String> {
        if updates.is_empty() {
            return Vec::new();
        }
        let mut updates_by_id: HashMap<String, MetadataUpdate> =
            HashMap::with_capacity(updates.len());
        for (source_id, update) in updates {
            updates_by_id.insert(source_id, update);
        }
        let (rows, matched_ids, db) = {
            let Ok(mut inner) = self.inner.lock() else {
                return Vec::new();
            };
            let mut rows = Vec::with_capacity(updates_by_id.len());
            let mut matched_ids = Vec::with_capacity(updates_by_id.len());
            let mut matched_set: HashSet<&str> = HashSet::with_capacity(updates_by_id.len());
            for track in &inner.index.tracks {
                if !updates_by_id.contains_key(&track.source_id)
                    || !inner.metadata_inflight.contains(&track.source_id)
                {
                    continue;
                }
                let Some(update) = updates_by_id.get(&track.source_id) else {
                    continue;
                };
                let mut preview = track.clone();
                apply_metadata_update_to_track(&mut preview, update.clone());
                rows.push(track_to_row(&preview));
                matched_ids.push(track.source_id.clone());
                matched_set.insert(track.source_id.as_str());
            }
            let unmatched_ids: Vec<String> = updates_by_id
                .keys()
                .filter(|id| !matched_set.contains(id.as_str()))
                .cloned()
                .collect();
            for source_id in &unmatched_ids {
                inner.metadata_inflight.remove(source_id);
            }
            (rows, matched_ids, inner.db.clone())
        };
        if rows.is_empty() {
            return Vec::new();
        }
        if let Some(db) = db {
            if let Err(error) = db.update_track_metadata_batch(&rows) {
                eprintln!("metadata batch persist failed: {error}");
                self.release_metadata_inflight(&matched_ids);
                return Vec::new();
            }
        } else {
            // Legacy JSON configuration has no concurrent DB writer; keep its atomic
            // in-memory+file update path.
            let Ok(mut inner) = self.inner.lock() else {
                return Vec::new();
            };
            for source_id in &matched_ids {
                inner.metadata_inflight.remove(source_id);
            }
            let matched_set: HashSet<String> = matched_ids.iter().cloned().collect();
            let mut updated_ids = Vec::new();
            for track in &mut inner.index.tracks {
                if !matched_set.contains(&track.source_id) {
                    continue;
                }
                let Some(update) = updates_by_id.remove(&track.source_id) else {
                    continue;
                };
                apply_metadata_update_to_track(track, update);
                updated_ids.push(track.source_id.clone());
            }
            if updated_ids.is_empty() {
                return Vec::new();
            }
            if let Err(error) = self.persist_locked(&inner) {
                eprintln!("metadata batch persist failed: {error}");
                for source_id in &updated_ids {
                    inner.metadata_inflight.remove(source_id);
                }
                return Vec::new();
            }
            drop(inner);
            self.bump_revision();
            return updated_ids;
        }
        let Ok(mut inner) = self.inner.lock() else {
            return Vec::new();
        };
        let still_inflight: HashSet<String> = matched_ids
            .into_iter()
            .filter(|source_id| inner.metadata_inflight.remove(source_id))
            .collect();
        let mut updated_ids = Vec::with_capacity(still_inflight.len());
        for track in &mut inner.index.tracks {
            if !still_inflight.contains(&track.source_id) {
                continue;
            }
            let Some(update) = updates_by_id.remove(&track.source_id) else {
                continue;
            };
            apply_metadata_update_to_track(track, update);
            updated_ids.push(track.source_id.clone());
        }
        drop(inner);
        if updated_ids.is_empty() {
            return updated_ids;
        }
        self.bump_revision();
        updated_ids
    }

    pub fn summary(&self) -> CollectionSummaryDto {
        let Ok(inner) = self.inner.lock() else {
            let revision = self.revision();
            return CollectionSummaryDto {
                folders: Vec::new(),
                pending_count: 0,
                analyzing_count: 0,
                unanalyzed_count: 0,
                metadata_probed_count: 0,
                metadata_pending_count: 0,
                revision,
            };
        };
        let revision = self.revision();
        collection_summary_locked(&inner, revision)
    }

    pub fn track_dtos_for_ids(&self, source_ids: &[String]) -> (u64, Vec<CollectionTrackDto>) {
        if source_ids.is_empty() {
            return (self.revision(), Vec::new());
        }
        let (revision, mut tracks, db) = {
            let Ok(inner) = self.inner.lock() else {
                return (self.revision(), Vec::new());
            };
            let revision = self.revision();
            let wanted: HashSet<&str> = source_ids.iter().map(String::as_str).collect();
            let folder_map: HashMap<String, (String, bool)> = inner
                .index
                .folders
                .iter()
                .map(|folder| (folder.id.clone(), (folder.name.clone(), folder.available)))
                .collect();
            let mut tracks = Vec::with_capacity(source_ids.len());
            for track in &inner.index.tracks {
                if !wanted.contains(track.source_id.as_str()) {
                    continue;
                }
                let folder_available = folder_map
                    .get(&track.folder_id)
                    .is_some_and(|(_, available)| *available);
                tracks.push(track_record_to_dto(
                    track,
                    Some(&folder_map),
                    inner.progress.get(&track.source_id),
                    folder_available,
                ));
            }
            (revision, tracks, inner.db.clone())
        };
        if let Some(db) = db
            && let Ok((likes, waveforms)) = db.collection_likes_and_waveforms()
        {
            for track in &mut tracks {
                if let Some((liked, count)) = likes.get(&track.source_id) {
                    track.liked = *liked;
                    track.like_count = *count;
                }
                if let Some(file_size) = waveforms.get(&track.source_id) {
                    track.waveform_available =
                        track.file_size.is_some_and(|size| size == *file_size);
                }
            }
        }
        (revision, tracks)
    }

    #[cfg(test)]
    pub fn apply_metadata_update(&self, source_id: &str, update: MetadataUpdate) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        inner.metadata_inflight.remove(source_id);
        let Some(index) = inner
            .index
            .tracks
            .iter()
            .position(|track| track.source_id == source_id)
        else {
            return false;
        };
        apply_metadata_update_to_track(&mut inner.index.tracks[index], update);
        let row = track_to_row(&inner.index.tracks[index]);
        if let Some(db) = inner.db.clone() {
            if let Err(error) = db.update_track_metadata_batch(&[row]) {
                eprintln!("metadata update persist failed for {source_id}: {error}");
            }
        } else if let Err(error) = self.persist_locked(&inner) {
            eprintln!("metadata update persist failed for {source_id}: {error}");
        }
        drop(inner);
        self.bump_revision();
        true
    }

    pub fn release_metadata_inflight(&self, ids: &[String]) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        for source_id in ids {
            inner.metadata_inflight.remove(source_id);
        }
    }

    #[cfg(test)]
    pub fn has_pending_metadata(&self) -> bool {
        let Ok(inner) = self.inner.lock() else {
            return false;
        };
        inner.index.tracks.iter().any(|track| {
            !track.metadata_probed
                && !inner.metadata_inflight.contains(&track.source_id)
                && source_for_record(&inner, track).is_some()
        })
    }

    /// True while metadata probing is in flight or has claimable unprobed tracks.
    pub fn has_metadata_work(&self) -> bool {
        let Ok(inner) = self.inner.lock() else {
            return false;
        };
        if !inner.metadata_inflight.is_empty() {
            return true;
        }
        if inner.metadata_blocked {
            return false;
        }
        inner
            .index
            .tracks
            .iter()
            .any(|track| !track.metadata_probed)
    }

    /// True while a folder scan is queued or running.
    pub fn has_active_scan(&self) -> bool {
        let Ok(inner) = self.inner.lock() else {
            return false;
        };
        !inner.scan_progress.is_empty()
            || inner
                .index
                .folders
                .iter()
                .any(|folder| folder.scan_state != "idle")
    }

    pub fn path_for_source(&self, source_id: &str) -> Option<PathBuf> {
        let inner = self.inner.lock().ok()?;
        let track = inner
            .index
            .tracks
            .iter()
            .find(|track| track.source_id == source_id)?;
        if track.location_kind == LOCATION_TREE || !track.available {
            return None;
        }
        let path = PathBuf::from(&track.path);
        path.is_file().then_some(path)
    }

    /// Resolves either a desktop filesystem path or an Android SAF document reference.
    pub fn local_source_for(&self, source_id: &str) -> Option<LocalSource> {
        let inner = self.inner.lock().ok()?;
        let track = inner
            .index
            .tracks
            .iter()
            .find(|track| track.source_id == source_id)?;
        source_for_record(&inner, track)
    }

    pub fn local_source_available(&self, source_id: &str) -> bool {
        self.local_source_for(source_id).is_some()
    }

    pub fn track_info(&self, source_id: &str) -> Option<CollectionTrackInfo> {
        let inner = self.inner.lock().ok()?;
        let track = inner
            .index
            .tracks
            .iter()
            .find(|track| track.source_id == source_id)?;
        let available = if track.location_kind == LOCATION_TREE {
            track.available
                && inner
                    .index
                    .folders
                    .iter()
                    .find(|folder| folder.id == track.folder_id)
                    .is_some_and(|folder| folder.available)
        } else {
            Path::new(&track.path).is_file()
        };
        Some(CollectionTrackInfo {
            title: track.title.clone(),
            artist: track.artist.clone(),
            available,
        })
    }

    pub fn duration_for_source(&self, source_id: &str) -> Option<f64> {
        let inner = self.inner.lock().ok()?;
        inner
            .index
            .tracks
            .iter()
            .find(|track| track.source_id == source_id)
            .and_then(|track| {
                track
                    .analysis
                    .as_ref()
                    .and_then(|summary| summary.duration_secs)
                    .or(track.duration_secs)
            })
    }

    /// Returns whether the collection already owns an active or queued analysis for this track.
    #[allow(dead_code)]
    pub fn analysis_active(&self, source_id: &str) -> bool {
        let Ok(inner) = self.inner.lock() else {
            return false;
        };
        if inner.progress.contains_key(source_id)
            || inner.jobs.iter().any(|job| job.source_id == source_id)
        {
            return true;
        }
        inner
            .index
            .tracks
            .iter()
            .find(|track| track.source_id == source_id)
            .is_some_and(|track| matches!(track.analysis_state.as_str(), "pending" | "analyzing"))
    }

    /// Paginated, filtered, deterministic folder-origin query. The Master wraps this with cached
    /// provider rows and enforces the combined `origin` filter.
    pub fn query_folder(
        &self,
        query: &CollectionQueryDto,
    ) -> Result<(Vec<CollectionTrackDto>, usize), String> {
        let normalized = normalized_query(query)?;
        if normalized.origin == "cache" {
            return Ok((Vec::new(), 0));
        }
        let (db, folder_map, progress, legacy_tracks) = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| "Collection lock is poisoned.".to_owned())?;
            let folder_map: HashMap<String, (String, bool)> = inner
                .index
                .folders
                .iter()
                .map(|folder| {
                    (
                        folder.id.clone(),
                        (
                            folder.name.clone(),
                            if folder.location_kind == LOCATION_TREE {
                                folder.available
                            } else {
                                Path::new(&folder.path).is_dir()
                            },
                        ),
                    )
                })
                .collect();
            (
                inner.db.clone(),
                folder_map,
                inner.progress.clone(),
                if inner.db.is_none() {
                    inner.index.tracks.clone()
                } else {
                    Vec::new()
                },
            )
        };
        if let Some(db) = db {
            let result = db.query_collection(&normalized.filter)?;
            let items = result
                .items
                .into_iter()
                .map(|row| {
                    let summary = row.summary.as_ref().map(summary_from_row);
                    let record = track_record_from_row(row, summary);
                    let entry = progress.get(&record.source_id);
                    let folder_available = folder_map
                        .get(&record.folder_id)
                        .map(|(_, available)| *available)
                        .unwrap_or(true);
                    track_record_to_dto(&record, Some(&folder_map), entry, folder_available)
                })
                .collect();
            return Ok((items, result.total));
        }
        let folder_names: HashMap<&str, &str> = folder_map
            .iter()
            .map(|(id, (name, _))| (id.as_str(), name.as_str()))
            .collect();
        let mut matching: Vec<CollectionTrackDto> = legacy_tracks
            .iter()
            .filter(|track| legacy_track_matches(track, &normalized.filter))
            .map(|track| {
                let entry = progress.get(&track.source_id);
                let mut dto = track_record_to_dto(track, Some(&folder_map), entry, true);
                dto.folder_name = folder_names
                    .get(track.folder_id.as_str())
                    .map(|name| (*name).to_owned());
                dto
            })
            .collect();
        sort_collection_dtos(&mut matching, &normalized.filter.sort);
        let total = matching.len();
        let start = normalized.filter.offset.min(total);
        let end = (start + normalized.filter.limit).min(total);
        Ok((matching[start..end].to_vec(), total))
    }

    #[allow(dead_code)]
    pub fn filter_options(&self) -> Result<CollectionFilterOptionsDto, String> {
        let (db, legacy) = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| "Collection lock is poisoned.".to_owned())?;
            (
                inner.db.clone(),
                if inner.db.is_none() {
                    inner.index.tracks.clone()
                } else {
                    Vec::new()
                },
            )
        };
        if let Some(db) = db {
            let (artists, albums, genres, years) = db.collection_filter_options()?;
            return Ok(CollectionFilterOptionsDto {
                artists,
                albums,
                genres,
                years,
            });
        }
        let collect = |values: Vec<String>| -> Vec<String> {
            let mut set: Vec<String> = values
                .into_iter()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .collect();
            set.sort_by_key(|value| value.to_lowercase());
            set.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
            set.truncate(500);
            set
        };
        let artists = collect(
            legacy
                .iter()
                .filter_map(|track| track.artist.clone())
                .collect(),
        );
        let albums = collect(
            legacy
                .iter()
                .filter_map(|track| track.album.clone())
                .collect(),
        );
        let genres = collect(
            legacy
                .iter()
                .filter_map(|track| track.genre.clone())
                .collect(),
        );
        let mut years: Vec<u16> = legacy.iter().filter_map(|track| track.year).collect();
        years.sort_unstable();
        years.dedup();
        Ok(CollectionFilterOptionsDto {
            artists,
            albums,
            genres,
            years,
        })
    }

    fn persist_locked(&self, inner: &CollectionInner) -> Result<(), String> {
        if inner.db.is_some() {
            return Ok(());
        }
        let Some(path) = &inner.index_path else {
            return Ok(());
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|error| format!("create collection dir: {error}"))?;
        }
        let bytes = serde_json::to_vec_pretty(&inner.index)
            .map_err(|error| format!("encode collection: {error}"))?;
        let temp = path.with_extension(format!(
            "part-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        fs::write(&temp, bytes).map_err(|error| format!("write collection: {error}"))?;
        if let Err(error) = fs::rename(&temp, path) {
            let _ = fs::remove_file(&temp);
            return Err(format!("rename collection: {error}"));
        }
        Ok(())
    }
}

fn normalized_query(query: &CollectionQueryDto) -> Result<NormalizedQuery, String> {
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
    let limit = query.limit.clamp(1, MAX_QUERY_LIMIT).min(MAX_QUERY_LIMIT);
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
    let non_empty = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    Ok(NormalizedQuery {
        origin,
        filter: CollectionFilter {
            query: query.query.trim().to_owned(),
            liked_only: query.liked_only,
            style: non_empty(&query.style),
            artist: non_empty(&query.artist),
            album: non_empty(&query.album),
            genre: non_empty(&query.genre),
            format: non_empty(&query.format),
            year_from,
            year_to,
            sort: sort.clone(),
            limit: limit as usize,
            offset: query.offset as usize,
        },
    })
}

struct NormalizedQuery {
    origin: String,
    filter: CollectionFilter,
}

fn folder_record_from_row(row: FolderRow) -> CollectionFolderRecord {
    CollectionFolderRecord {
        id: row.id,
        path: row.path,
        name: row.name,
        added_at_secs: row.added_at_secs,
        last_scanned_secs: row.last_scanned_secs,
        location_kind: row.location_kind,
        tree_uri: row.tree_uri,
        available: row.available,
        scan_state: row.scan_state,
        scan_checkpoint: row.scan_checkpoint,
    }
}

fn folder_to_row(folder: &CollectionFolderRecord) -> FolderRow {
    FolderRow {
        id: folder.id.clone(),
        path: folder.path.clone(),
        name: folder.name.clone(),
        added_at_secs: folder.added_at_secs,
        last_scanned_secs: folder.last_scanned_secs,
        scan_state: folder.scan_state.clone(),
        scan_checkpoint: folder.scan_checkpoint.clone(),
        location_kind: folder.location_kind.clone(),
        tree_uri: folder.tree_uri.clone(),
        available: folder.available,
    }
}

fn source_for_record(
    inner: &CollectionInner,
    track: &CollectionTrackRecord,
) -> Option<LocalSource> {
    if track.location_kind == LOCATION_TREE {
        if !track.available {
            return None;
        }
        let folder_available = inner
            .index
            .folders
            .iter()
            .find(|folder| folder.id == track.folder_id)
            .is_some_and(|folder| folder.available && folder.location_kind == LOCATION_TREE);
        if !folder_available {
            return None;
        }
        return Some(LocalSource::Tree {
            tree_uri: track.tree_uri.clone()?,
            document_id: track.document_id.clone()?,
            file_name: track.file_name.clone(),
            file_size: (track.file_size > 0).then_some(track.file_size),
        });
    }
    if !track.available {
        return None;
    }
    let path = PathBuf::from(&track.path);
    path.is_file().then_some(LocalSource::Path(path))
}

fn track_to_row(track: &CollectionTrackRecord) -> TrackRow {
    TrackRow {
        source_id: track.source_id.clone(),
        folder_id: track.folder_id.clone(),
        path: track.path.clone(),
        file_name: track.file_name.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        album_artist: track.album_artist.clone(),
        genre: track.genre.clone(),
        year: track.year,
        track_number: track.track_number,
        disc_number: track.disc_number,
        container_format: track.container_format.clone(),
        bitrate_kbps: track.bitrate_kbps,
        sample_rate_hz: track.sample_rate_hz,
        bit_depth: track.bit_depth,
        channels: track.channels,
        duration_secs: track.duration_secs,
        file_size: track.file_size,
        modified_secs: track.modified_secs,
        added_at_secs: track.added_at_secs,
        analysis_state: track.analysis_state.clone(),
        analysis_error: track.analysis_error.clone(),
        analyzed_at_secs: track.analyzed_at_secs,
        location_kind: track.location_kind.clone(),
        tree_uri: track.tree_uri.clone(),
        document_id: track.document_id.clone(),
        available: track.available,
        metadata_probed: track.metadata_probed,
    }
}

fn track_record_from_row(
    row: crate::db::CollectionTrackRow,
    analysis: Option<CollectionAnalysisSummary>,
) -> CollectionTrackRecord {
    CollectionTrackRecord {
        source_id: row.source_id,
        folder_id: row.folder_id,
        path: row.path,
        file_name: row.file_name,
        title: row.title,
        artist: row.artist,
        album: row.album,
        album_artist: row.album_artist,
        genre: row.genre,
        year: row.year,
        track_number: row.track_number,
        disc_number: row.disc_number,
        container_format: row.container_format,
        bitrate_kbps: row.bitrate_kbps,
        sample_rate_hz: row.sample_rate_hz,
        bit_depth: row.bit_depth,
        channels: row.channels,
        file_size: row.file_size,
        modified_secs: row.modified_secs,
        added_at_secs: row.added_at_secs,
        duration_secs: row
            .duration_secs
            .or(row.summary.as_ref().and_then(|s| s.duration_secs)),
        analysis,
        analysis_state: row.analysis_state,
        analysis_error: row.analysis_error,
        analyzed_at_secs: row.analyzed_at_secs,
        location_kind: row.location_kind,
        tree_uri: row.tree_uri,
        document_id: row.document_id,
        available: row.available,
        metadata_probed: row.metadata_probed,
    }
}

fn summary_from_row(row: &crate::db::AnalysisSummaryRow) -> CollectionAnalysisSummary {
    CollectionAnalysisSummary {
        duration_secs: row.duration_secs,
        bpm: row.bpm,
        bpm_raw: None,
        bpm_confidence: row.bpm.map(|_| 0.0),
        musical_key: row.musical_key.clone(),
        key_camelot: row.key_camelot.clone(),
        intro_energy: None,
        outro_energy: None,
        vocal_score: None,
        rms_dbfs: None,
        peak_dbfs: None,
        style_tags: row.style_tags.clone(),
        confidence: row.confidence,
        source: row.source.clone(),
    }
}

fn upsert_folder_record(index: &mut CollectionIndex, folder: CollectionFolderRecord) {
    if let Some(existing) = index
        .folders
        .iter_mut()
        .find(|existing| existing.id == folder.id)
    {
        *existing = folder;
    } else {
        index.folders.push(folder);
    }
}

fn local_quality_for_record(track: &CollectionTrackRecord) -> Option<QualityInfo> {
    let extension = track
        .container_format
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            Path::new(&track.file_name)
                .extension()
                .and_then(|value| value.to_str())
        })?;
    quality_from_local_properties(
        extension,
        track.bitrate_kbps,
        track.sample_rate_hz,
        track.bit_depth,
        track.channels,
    )
}

fn track_record_to_dto(
    track: &CollectionTrackRecord,
    folder_map: Option<&HashMap<String, (String, bool)>>,
    progress: Option<&CollectionProgressDto>,
    folder_available: bool,
) -> CollectionTrackDto {
    let analysis_state = if progress.is_some() {
        "analyzing"
    } else {
        track.analysis_state.as_str()
    };
    let summary = track.analysis.as_ref();
    let is_tree = track.location_kind == LOCATION_TREE;
    let available = if is_tree {
        track.available && folder_available
    } else {
        Path::new(&track.path).is_file()
    };
    let folder_name = folder_map
        .and_then(|map| map.get(&track.folder_id))
        .map(|(name, _)| name.clone());
    CollectionTrackDto {
        key: format!("local:{}", track.source_id),
        provider: "local".to_owned(),
        source_id: track.source_id.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        album_artist: track.album_artist.clone(),
        genre: track.genre.clone(),
        year: track.year,
        track_number: track.track_number,
        disc_number: track.disc_number,
        format: track.container_format.clone(),
        bitrate_kbps: track.bitrate_kbps,
        sample_rate_hz: track.sample_rate_hz,
        bit_depth: track.bit_depth,
        channels: track.channels,
        quality: local_quality_for_record(track),
        liked: false,
        like_count: 0,
        waveform_available: false,
        duration_secs: summary
            .and_then(|value| value.duration_secs)
            .or(track.duration_secs),
        cached: available,
        origin: "folder".to_owned(),
        folder_id: Some(track.folder_id.clone()),
        folder_name,
        file_name: Some(track.file_name.clone()),
        added_at_secs: Some(track.added_at_secs),
        file_size: Some(track.file_size),
        analysis_state: analysis_state.to_owned(),
        analysis_stage: progress.and_then(|value| value.stage.clone()),
        analysis_progress: progress.and_then(|value| value.progress),
        analysis_error: (analysis_state == "failed").then(|| {
            track.analysis_error.clone().unwrap_or_else(|| {
                if is_tree {
                    "Audio analysis is not available for SAF folders yet.".to_owned()
                } else {
                    "Analysis failed. Try reanalyzing this track.".to_owned()
                }
            })
        }),
        metadata_probed: track.metadata_probed,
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
        analyzed_at_secs: track.analyzed_at_secs,
    }
}

fn collection_summary_locked(inner: &CollectionInner, revision: u64) -> CollectionSummaryDto {
    let mut analyzed_by_folder: HashMap<&str, usize> = HashMap::new();
    let mut pending_by_folder: HashMap<&str, usize> = HashMap::new();
    let mut failed_by_folder: HashMap<&str, usize> = HashMap::new();
    let mut unanalyzed_by_folder: HashMap<&str, usize> = HashMap::new();
    let mut metadata_probed_by_folder: HashMap<&str, usize> = HashMap::new();
    let mut metadata_pending_by_folder: HashMap<&str, usize> = HashMap::new();
    let mut total_by_folder: HashMap<&str, usize> = HashMap::new();
    let mut pending_count = 0usize;
    let mut analyzing_count = 0usize;
    let mut unanalyzed_count = 0usize;
    let mut metadata_probed_count = 0usize;
    for track in &inner.index.tracks {
        let analysis_state = if inner.progress.contains_key(&track.source_id) {
            "analyzing"
        } else {
            track.analysis_state.as_str()
        };
        *total_by_folder.entry(&track.folder_id).or_default() += 1;
        match analysis_state {
            "done" => *analyzed_by_folder.entry(&track.folder_id).or_default() += 1,
            "failed" => *failed_by_folder.entry(&track.folder_id).or_default() += 1,
            "pending" => {
                *pending_by_folder.entry(&track.folder_id).or_default() += 1;
                pending_count += 1;
            }
            "unanalyzed" => {
                *unanalyzed_by_folder.entry(&track.folder_id).or_default() += 1;
                unanalyzed_count += 1;
            }
            "analyzing" => analyzing_count += 1,
            _ => {}
        }
        if track.metadata_probed {
            metadata_probed_count += 1;
            *metadata_probed_by_folder
                .entry(&track.folder_id)
                .or_default() += 1;
        } else {
            *metadata_pending_by_folder
                .entry(&track.folder_id)
                .or_default() += 1;
        }
    }
    let metadata_pending_count = inner
        .index
        .tracks
        .len()
        .saturating_sub(metadata_probed_count);
    let folders = inner
        .index
        .folders
        .iter()
        .map(|folder| {
            let is_tree = folder.location_kind == LOCATION_TREE;
            CollectionFolderDto {
                id: folder.id.clone(),
                name: folder.name.clone(),
                path: if is_tree {
                    folder.tree_uri.clone().unwrap_or_default()
                } else {
                    folder.path.clone()
                },
                location_kind: folder.location_kind.clone(),
                track_count: *total_by_folder.get(folder.id.as_str()).unwrap_or(&0),
                analyzed_count: *analyzed_by_folder.get(folder.id.as_str()).unwrap_or(&0),
                pending_count: *pending_by_folder.get(folder.id.as_str()).unwrap_or(&0),
                failed_count: *failed_by_folder.get(folder.id.as_str()).unwrap_or(&0),
                unanalyzed_count: *unanalyzed_by_folder.get(folder.id.as_str()).unwrap_or(&0),
                metadata_probed_count: *metadata_probed_by_folder
                    .get(folder.id.as_str())
                    .unwrap_or(&0),
                metadata_pending_count: *metadata_pending_by_folder
                    .get(folder.id.as_str())
                    .unwrap_or(&0),
                scan_discovered_count: inner.scan_found.get(folder.id.as_str()).copied(),
                available: if is_tree {
                    folder.available
                } else {
                    Path::new(&folder.path).is_dir()
                },
                added_at_secs: folder.added_at_secs,
                last_scanned_secs: folder.last_scanned_secs,
                scan_state: folder.scan_state.clone(),
                scan_progress: inner.scan_progress.get(folder.id.as_str()).copied(),
            }
        })
        .collect();
    CollectionSummaryDto {
        folders,
        pending_count,
        analyzing_count,
        unanalyzed_count,
        metadata_probed_count,
        metadata_pending_count,
        revision,
    }
}

fn legacy_track_matches(track: &CollectionTrackRecord, filter: &CollectionFilter) -> bool {
    if filter.liked_only {
        return false;
    }
    if let Some(style) = filter.style.as_deref() {
        let style = style.to_lowercase();
        if !track.analysis.as_ref().is_some_and(|summary| {
            summary
                .style_tags
                .iter()
                .any(|tag| tag.to_lowercase().contains(&style))
        }) {
            return false;
        }
    }
    if filter.artist.as_deref().is_some_and(|artist| {
        !track
            .artist
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(artist))
    }) {
        return false;
    }
    if filter.album.as_deref().is_some_and(|album| {
        !track
            .album
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(album))
    }) {
        return false;
    }
    if filter.genre.as_deref().is_some_and(|genre| {
        !track
            .genre
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(genre))
    }) {
        return false;
    }
    if filter.format.as_deref().is_some_and(|format| {
        !track
            .container_format
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(format))
    }) {
        return false;
    }
    if filter
        .year_from
        .is_some_and(|from| track.year.is_none_or(|year| year < from))
        || filter
            .year_to
            .is_some_and(|to| track.year.is_none_or(|year| year > to))
    {
        return false;
    }
    let query = filter.query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let summary_tags = track
        .analysis
        .as_ref()
        .map(|summary| summary.style_tags.join(" "))
        .unwrap_or_default();
    let year_text = track.year.map(|year| year.to_string()).unwrap_or_default();
    [
        track.title.as_str(),
        track.artist.as_deref().unwrap_or(""),
        track.album.as_deref().unwrap_or(""),
        track.album_artist.as_deref().unwrap_or(""),
        track.genre.as_deref().unwrap_or(""),
        track.file_name.as_str(),
        summary_tags.as_str(),
        year_text.as_str(),
    ]
    .iter()
    .any(|value| value.to_lowercase().contains(&query))
}

fn sort_collection_dtos(items: &mut [CollectionTrackDto], sort: &str) {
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
                .then_with(|| {
                    left.disc_number
                        .unwrap_or(0)
                        .cmp(&right.disc_number.unwrap_or(0))
                })
                .then_with(|| {
                    left.track_number
                        .unwrap_or(0)
                        .cmp(&right.track_number.unwrap_or(0))
                })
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

fn existing_job_attempts(jobs: &[QueuedJob], source_id: &str) -> u32 {
    jobs.iter()
        .find(|job| job.source_id == source_id)
        .map(|job| job.attempts)
        .unwrap_or(0)
}

fn insert_job_ordered(
    jobs: &mut Vec<QueuedJob>,
    source_id: String,
    force: bool,
    priority: AnalysisPriority,
    attempts: u32,
) {
    if let Some(existing) = jobs.iter_mut().find(|job| job.source_id == source_id) {
        existing.force |= force;
        existing.priority = existing.priority.min(priority);
        return;
    }
    let position = jobs
        .iter()
        .position(|job| job.priority > priority)
        .unwrap_or(jobs.len());
    jobs.insert(
        position,
        QueuedJob {
            source_id,
            force,
            priority,
            attempts,
        },
    );
}

fn requeue_job_ordered(
    jobs: &mut Vec<QueuedJob>,
    source_id: String,
    force: bool,
    priority: AnalysisPriority,
    attempts: u32,
) {
    let position = jobs
        .iter()
        .position(|job| job.priority >= priority)
        .unwrap_or(jobs.len());
    jobs.insert(
        position,
        QueuedJob {
            source_id,
            force,
            priority,
            attempts,
        },
    );
}

fn parse_scan_checkpoint_last_path(checkpoint: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(checkpoint)
        .ok()
        .and_then(|value| {
            value
                .get("last_path")
                .and_then(|value| value.as_str())
                .map(str::to_owned)
        })
}

fn format_scan_checkpoint(last_path: &str, processed: usize) -> String {
    serde_json::json!({
        "phase": "scan",
        "last_path": last_path,
        "processed": processed,
    })
    .to_string()
}

fn hash_id(prefix: &str, value: &str, hex_chars: usize) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prefix.as_bytes());
    hasher.update(b":");
    hasher.update(value.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(hex_chars / 2 * 2);
    for byte in digest.iter().take(hex_chars.div_ceil(2)) {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex.truncate(hex_chars);
    hex
}

fn local_sidecar_path(store_dir: &Path, source_id: &str) -> PathBuf {
    store_dir.join(format!("local-{source_id}.analysis.v1"))
}

#[derive(Clone, Debug, Default)]
struct TrackTags {
    title: String,
    artist: Option<String>,
    album: Option<String>,
    album_artist: Option<String>,
    genre: Option<String>,
    year: Option<u16>,
    track_number: Option<u32>,
    disc_number: Option<u32>,
    duration_secs: Option<f64>,
    container_format: Option<String>,
    bitrate_kbps: Option<u32>,
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    channels: Option<u8>,
    metadata_probed: bool,
}

impl TrackTags {
    fn from_filename(path: &Path) -> Self {
        let (title, artist) = metadata_from_filename(path);
        Self {
            title,
            artist,
            metadata_probed: true,
            ..Self::default()
        }
    }
}

fn container_format_from_extension(path: &Path) -> Option<String> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    (!extension.is_empty()).then_some(extension)
}

fn container_format_from_lofty(file_type: lofty::file::FileType) -> String {
    use lofty::file::FileType;
    match file_type {
        FileType::Mpeg => "mp3",
        FileType::Mp4 => "m4a",
        FileType::Aac => "aac",
        FileType::Flac => "flac",
        FileType::Opus => "opus",
        FileType::Vorbis => "ogg",
        FileType::Wav => "wav",
        FileType::Aiff => "aiff",
        FileType::Ape => "ape",
        FileType::Mpc => "mpc",
        FileType::Speex => "spx",
        FileType::WavPack => "wv",
        FileType::Dff => "dff",
        FileType::Dsf => "dsf",
        FileType::Custom(name) => name,
        _ => "audio",
    }
    .to_owned()
}

#[cfg(test)]
thread_local! {
    static PROBE_COUNT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn metadata_update_from_lofty(tagged: &lofty::file::TaggedFile) -> MetadataUpdate {
    use lofty::file::{AudioFile, TaggedFileExt};
    use lofty::tag::{Accessor, ItemKey};
    let properties = tagged.properties();
    let mut update = MetadataUpdate {
        container_format: Some(container_format_from_lofty(tagged.file_type())),
        ..MetadataUpdate::default()
    };
    let seconds = properties.duration().as_secs_f64();
    if seconds.is_finite() && seconds > 0.0 {
        update.duration_secs = Some(seconds);
    }
    update.bitrate_kbps = properties
        .audio_bitrate()
        .filter(|value| *value > 0)
        .or_else(|| properties.overall_bitrate().filter(|value| *value > 0));
    update.sample_rate_hz = properties.sample_rate().filter(|value| *value > 0);
    update.bit_depth = properties.bit_depth().filter(|value| *value > 0);
    update.channels = properties.channels().filter(|value| *value > 0);
    if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
        update.title = tag
            .title()
            .as_deref()
            .and_then(|text| clean_metadata_text(text, MAX_TITLE_CHARS));
        update.artist = tag
            .artist()
            .as_deref()
            .and_then(|text| clean_metadata_text(text, MAX_ARTIST_CHARS));
        update.album = tag
            .album()
            .as_deref()
            .and_then(|text| clean_metadata_text(text, MAX_ARTIST_CHARS));
        update.album_artist = tag
            .get_string(ItemKey::AlbumArtist)
            .and_then(|text| clean_metadata_text(text, MAX_ARTIST_CHARS));
        update.genre = tag
            .genre()
            .as_deref()
            .and_then(|text| clean_metadata_text(text, MAX_GENRE_CHARS));
        if let Some(date) = tag.date()
            && (1000..=2999).contains(&date.year)
        {
            update.year = Some(date.year);
        }
        if let Some(track) = tag.track()
            && (1..=9999).contains(&track)
        {
            update.track_number = Some(track);
        }
        if let Some(disc) = tag.disk()
            && (1..=9999).contains(&disc)
        {
            update.disc_number = Some(disc);
        }
    }
    update
}

pub(crate) fn probe_metadata_for_source(source: &LocalSource) -> MetadataUpdate {
    let (file_name, opened) = match source {
        LocalSource::Path(path) => {
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Untitled")
                .to_owned();
            let opened = std::fs::File::open(path).map_err(|error| error.to_string());
            (file_name, opened)
        }
        LocalSource::Tree {
            tree_uri,
            document_id,
            file_name,
            ..
        } => {
            #[cfg(target_os = "android")]
            let opened = crate::android_saf::open_document_fd(tree_uri, document_id);
            #[cfg(not(target_os = "android"))]
            let opened = {
                let _ = (tree_uri, document_id);
                Err("Android SAF metadata probing is only available on Android.".to_owned())
            };
            (file_name.clone(), opened)
        }
    };
    let mut file = match opened {
        Ok(file) => file,
        Err(error) => {
            eprintln!("metadata probe open failed for {file_name}: {error}");
            return MetadataUpdate::default();
        }
    };
    let parsed =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lofty::read_from(&mut file)));
    let Ok(Ok(tagged)) = parsed else {
        eprintln!("metadata probe failed for {file_name}");
        return MetadataUpdate::default();
    };
    metadata_update_from_lofty(&tagged)
}

fn probe_audio_metadata(path: &Path) -> TrackTags {
    #[cfg(test)]
    PROBE_COUNT.with(|count| count.set(count.get() + 1));
    let mut tags = TrackTags::from_filename(path);
    tags.metadata_probed = true;
    tags.container_format = container_format_from_extension(path);
    let parsed = std::panic::catch_unwind(|| lofty::read_from_path(path));
    let Ok(Ok(tagged)) = parsed else {
        return tags;
    };
    let update = metadata_update_from_lofty(&tagged);
    if let Some(title) = update.title {
        tags.title = title;
    }
    if let Some(artist) = update.artist {
        tags.artist = Some(artist);
    }
    tags.album = update.album;
    tags.album_artist = update.album_artist;
    tags.genre = update.genre;
    tags.year = update.year;
    tags.track_number = update.track_number;
    tags.disc_number = update.disc_number;
    tags.duration_secs = update.duration_secs;
    if let Some(container_format) = update.container_format {
        tags.container_format = Some(container_format);
    }
    tags.bitrate_kbps = update.bitrate_kbps;
    tags.sample_rate_hz = update.sample_rate_hz;
    tags.bit_depth = update.bit_depth;
    tags.channels = update.channels;
    tags
}

#[derive(Clone)]
struct ScannedPath {
    source_id: String,
    path_text: String,
    file_name: String,
    file_size: u64,
    modified_secs: u64,
    path: PathBuf,
}

fn walk_audio_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut directories = vec![root.to_path_buf()];
    let mut seen_directories = HashSet::new();
    let mut seen_files = HashSet::new();
    while let Some(directory) = directories.pop() {
        if !seen_directories.insert(directory.clone()) {
            continue;
        }
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if directory == root => {
                return Err(format!("Folder could not be read: {error}"));
            }
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if file_type.is_dir() {
                if name.starts_with('.')
                    || matches!(
                        name.as_str(),
                        "node_modules" | "@eaDir" | "System Volume Information"
                    )
                {
                    continue;
                }
                directories.push(path);
                continue;
            }
            if !file_type.is_file() || name.starts_with('.') {
                continue;
            }
            let lower_name = name.to_ascii_lowercase();
            if lower_name.ends_with(".part")
                || lower_name.ends_with(".tmp")
                || lower_name.ends_with(".analysis.v1")
                || lower_name.contains(".waveform")
                || lower_name.ends_with(".duration")
            {
                continue;
            }
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !AUDIO_EXTENSIONS.contains(&extension.as_str()) {
                continue;
            }
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            if metadata.len() == 0 || metadata.len() > MAX_COLLECTION_FILE_BYTES {
                continue;
            }
            let canonical = fs::canonicalize(&path).unwrap_or(path);
            if seen_files.insert(canonical.clone()) {
                files.push(canonical);
            }
        }
    }
    files.sort();
    Ok(files)
}

#[allow(dead_code)]
fn scan_audio_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    walk_audio_files(root)
}

#[allow(dead_code)]
fn is_tree_audio_entry(display_name: &str, mime_type: &str) -> bool {
    let name = display_name.trim();
    if name.is_empty() || name.starts_with('.') {
        return false;
    }
    let lower_name = name.to_ascii_lowercase();
    if lower_name.contains('/')
        || lower_name.ends_with(".part")
        || lower_name.ends_with(".tmp")
        || lower_name.ends_with(".analysis.v1")
        || lower_name.contains(".waveform")
        || lower_name.ends_with(".duration")
    {
        return false;
    }
    let extension = Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        return true;
    }
    let mime = mime_type.trim().to_ascii_lowercase();
    mime.starts_with("audio/")
        && !mime.contains("playlist")
        && !lower_name.ends_with(".txt")
        && !lower_name.ends_with(".json")
}

fn metadata_from_filename(path: &Path) -> (String, Option<String>) {
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Untitled");
    let stem = clean_metadata_text(stem, MAX_TITLE_CHARS).unwrap_or_else(|| "Untitled".to_owned());
    for separator in [" - ", " – ", " — "] {
        if let Some((left, right)) = stem.split_once(separator) {
            let artist = clean_metadata_text(left, MAX_ARTIST_CHARS);
            let title = clean_metadata_text(right, MAX_TITLE_CHARS);
            if let (Some(artist), Some(title)) = (artist, title) {
                return (title, Some(artist));
            }
        }
    }
    (stem, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "party-collection-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&root).expect("create temp root");
        root
    }

    fn fixture_audio() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/party-analysis/tests/fixtures/tone.wav")
    }

    #[test]
    fn filename_metadata_splits_artist_and_title() {
        assert_eq!(
            metadata_from_filename(Path::new("/music/Artist Name - Song Title.mp3")),
            ("Song Title".to_owned(), Some("Artist Name".to_owned()))
        );
        assert_eq!(
            metadata_from_filename(Path::new("/music/Just A Title.flac")),
            ("Just A Title".to_owned(), None)
        );
    }

    #[test]
    fn hash_ids_are_opaque_hex_strings() {
        let id = hash_id("file", "/tmp/example.mp3", 32);
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|character| character.is_ascii_hexdigit()));
        assert_ne!(id, hash_id("file", "/tmp/other.mp3", 32));
        assert!(!id.contains("tmp"));
    }

    #[test]
    fn extended_audio_extensions_include_m4b_mp4_caf_and_oga() {
        for extension in [
            "mp3", "m4a", "m4b", "mp4", "aac", "flac", "wav", "caf", "ogg", "oga", "opus", "webm",
            "mkv",
        ] {
            assert!(AUDIO_EXTENSIONS.contains(&extension), "missing {extension}");
        }
    }

    #[test]
    fn scan_audio_files_ignores_sidecars_and_non_audio() {
        let root = temp_root("scan");
        let nested = root.join("Album");
        fs::create_dir_all(&nested).expect("create nested dir");
        fs::write(nested.join("Artist - Track.mp3"), b"audio").expect("write mp3");
        fs::write(nested.join("Artist - Track.mp3.analysis.v1"), b"{}").expect("write sidecar");
        fs::write(nested.join("notes.txt"), b"notes").expect("write text");
        let files = scan_audio_files(&root).expect("scan");
        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("Artist - Track.mp3"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_sanitizes_malformed_file_and_falls_back_to_filename() {
        let root = temp_root("malformed");
        let path = root.join("Demo Artist - Broken Song.mp3");
        fs::write(&path, b"not really audio").expect("write malformed");
        let tags = probe_audio_metadata(&path);
        assert_eq!(tags.title, "Broken Song");
        assert_eq!(tags.artist.as_deref(), Some("Demo Artist"));
        assert!(tags.metadata_probed);
        assert_eq!(tags.container_format.as_deref(), Some("mp3"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn incremental_rescan_does_not_reprobe_unchanged_files() {
        let root = temp_root("incremental");
        let folder = root.join("Music");
        fs::create_dir_all(&folder).expect("create folder");
        let fixture = fixture_audio();
        if !fixture.is_file() {
            return;
        }
        fs::copy(&fixture, folder.join("Tone Artist - Tone Song.wav")).expect("copy fixture");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        manager
            .add_folder(folder.to_str().expect("folder path"))
            .expect("first scan");
        let before = PROBE_COUNT.with(|count| count.get());
        manager
            .add_folder(folder.to_str().expect("folder path"))
            .expect("second scan");
        let after = PROBE_COUNT.with(|count| count.get());
        assert_eq!(before, after, "unchanged files must not be re-probed");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn collection_add_persist_reanalyze_and_remove_roundtrip() {
        let root = temp_root("roundtrip");
        let folder = root.join("Music");
        fs::create_dir_all(&folder).expect("create folder");
        fs::write(folder.join("Demo Artist - Demo Song.mp3"), b"audio").expect("write audio");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        manager
            .add_folder(folder.to_str().expect("folder path"))
            .expect("add");
        let snapshot = manager.snapshot();
        assert_eq!(snapshot.folders.len(), 1);
        assert_eq!(snapshot.tracks.len(), 1);
        assert_eq!(snapshot.tracks[0].title, "Demo Song");
        assert_eq!(snapshot.tracks[0].artist.as_deref(), Some("Demo Artist"));
        assert_eq!(snapshot.tracks[0].provider, "local");
        assert_eq!(snapshot.tracks[0].source_id.len(), 32);
        assert!(
            !snapshot.tracks[0]
                .source_id
                .contains(&root.to_string_lossy().to_string())
        );
        let source_id = snapshot.tracks[0].source_id.clone();
        let folder_id = snapshot.folders[0].id.clone();
        assert!(manager.path_for_source(&source_id).is_some());
        assert_eq!(snapshot.tracks[0].analysis_state, "unanalyzed");
        assert_eq!(snapshot.pending_count, 0);
        assert!(manager.claim_next_job().is_none());

        manager
            .reanalyze(Some(vec![source_id.clone()]))
            .expect("reanalyze");
        let job = manager.claim_next_job().expect("pending job");
        assert_eq!(job.source_id, source_id);
        assert_eq!(manager.snapshot().tracks[0].analysis_state, "analyzing");
        let mut analysis = TrackAnalysisData {
            duration_secs: 123.0,
            bpm: Some(124.0),
            style_tags: vec!["Electronic".to_owned()],
            confidence: 0.8,
            source: "local".to_owned(),
            ..TrackAnalysisData::default()
        };
        let LocalSource::Path(job_path) = &job.source else {
            panic!("expected path job");
        };
        analysis.file_size = job_path.metadata().expect("metadata").len();
        manager
            .finish_job(&source_id, Ok(analysis))
            .expect("finish job");
        let done = manager.snapshot();
        assert_eq!(done.tracks[0].analysis_state, "done");
        assert_eq!(done.tracks[0].bpm, Some(124.0));
        assert_eq!(done.tracks[0].style_tags, vec!["Electronic".to_owned()]);

        let reopened = CollectionManager::new();
        reopened
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("reconfigure");
        let persisted = reopened.snapshot();
        assert_eq!(persisted.tracks.len(), 1);
        assert_eq!(persisted.tracks[0].analysis_state, "done");
        assert_eq!(persisted.tracks[0].bpm, Some(124.0));
        assert!(reopened.claim_next_job().is_none());

        reopened
            .reanalyze(Some(vec![source_id.clone()]))
            .expect("reanalyze");
        assert_eq!(reopened.snapshot().tracks[0].analysis_state, "pending");
        let forced = reopened.claim_next_job().expect("forced job");
        assert!(forced.force);
        assert_eq!(forced.priority, AnalysisPriority::ManualReanalysis);

        reopened.remove_folder(&folder_id).expect("remove");
        assert!(reopened.snapshot().folders.is_empty());
        assert!(reopened.snapshot().tracks.is_empty());
        assert!(folder.join("Demo Artist - Demo Song.mp3").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn saf_tree_collection_hashes_entries_and_preserves_metadata_on_revoke() {
        let root = temp_root("saf-tree");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        let entries = vec![
            TreeDocumentEntry {
                document_id: "primary:Music/Artist - Song.mp3".to_owned(),
                display_name: "Artist - Song.mp3".to_owned(),
                mime_type: "audio/mpeg".to_owned(),
                file_size: 2048,
                modified_secs: 1234,
                title: Some("Tagged Song".to_owned()),
                artist: Some("Tagged Artist".to_owned()),
                duration_secs: Some(180.0),
            },
            TreeDocumentEntry {
                document_id: "primary:Music/notes.txt".to_owned(),
                display_name: "notes.txt".to_owned(),
                mime_type: "text/plain".to_owned(),
                file_size: 10,
                modified_secs: 1234,
                title: None,
                artist: None,
                duration_secs: None,
            },
        ];
        manager
            .add_tree_folder(tree_uri, "Music", entries)
            .expect("add tree");
        let snapshot = manager.snapshot();
        assert_eq!(snapshot.folders.len(), 1);
        assert_eq!(snapshot.folders[0].location_kind, "tree");
        assert_eq!(snapshot.folders[0].name, "Music");
        assert!(snapshot.folders[0].available);
        assert_eq!(snapshot.tracks.len(), 1);
        let track = &snapshot.tracks[0];
        assert_eq!(track.title, "Tagged Song");
        assert_eq!(track.artist.as_deref(), Some("Tagged Artist"));
        assert!(track.cached);
        assert_eq!(track.analysis_state, "unanalyzed");
        assert!(!track.metadata_probed);
        assert_eq!(track.source_id.len(), 32);
        assert_eq!(
            track.source_id,
            hash_id(
                "tree",
                &format!("{tree_uri}\0primary:Music/Artist - Song.mp3"),
                32
            )
        );
        assert!(matches!(
            manager.local_source_for(&track.source_id),
            Some(LocalSource::Tree { .. })
        ));
        assert!(manager.path_for_source(&track.source_id).is_none());
        assert!(manager.claim_next_job().is_none());
        manager
            .reanalyze(Some(vec![track.source_id.clone()]))
            .expect("reanalyze SAF track");
        let job = manager.claim_next_job().expect("SAF analysis job");
        assert_eq!(job.source_id, track.source_id);
        assert!(matches!(job.source, LocalSource::Tree { .. }));
        manager
            .finish_job(
                &track.source_id,
                Ok(TrackAnalysisData {
                    duration_secs: 12.0,
                    bpm: Some(120.0),
                    source: "local".to_owned(),
                    ..TrackAnalysisData::default()
                }),
            )
            .expect("finish SAF job");
        assert_eq!(manager.snapshot().tracks[0].analysis_state, "done");
        manager
            .reanalyze(Some(vec![track.source_id.clone()]))
            .expect("reanalyze SAF track");
        assert_eq!(manager.snapshot().tracks[0].analysis_state, "pending");
        let _ = manager.claim_next_job().expect("forced SAF job");
        manager
            .finish_job(
                &track.source_id,
                Ok(TrackAnalysisData {
                    duration_secs: 12.0,
                    bpm: Some(120.0),
                    source: "local".to_owned(),
                    ..TrackAnalysisData::default()
                }),
            )
            .expect("finish forced SAF job");

        let folder_id = snapshot.folders[0].id.clone();
        assert_eq!(
            manager.folder_tree_uri(&folder_id).as_deref(),
            Some(tree_uri)
        );
        manager
            .set_tree_folder_available(&folder_id, false)
            .expect("revoke");
        let revoked = manager.snapshot();
        assert!(!revoked.folders[0].available);
        assert!(!revoked.tracks[0].cached);
        assert!(manager.local_source_for(&track.source_id).is_none());
        assert_eq!(
            manager.tree_folders(),
            vec![(folder_id.clone(), tree_uri.to_owned())]
        );

        manager
            .set_tree_folder_available(&folder_id, true)
            .expect("restore");
        assert!(manager.local_source_for(&track.source_id).is_some());
        manager.remove_folder(&folder_id).expect("remove");
        assert!(manager.snapshot().folders.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_failed_saf_tracks_are_reset_to_unanalyzed_on_reopen() {
        let root = temp_root("saf-heal");
        let db = crate::db::PartyDb::open_quarantine(&root.join("party-player.db"))
            .expect("open db")
            .db;
        let manager = CollectionManager::new();
        manager
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        manager
            .add_tree_folder(
                tree_uri,
                "Music",
                vec![TreeDocumentEntry {
                    document_id: "primary:Music/Song.mp3".to_owned(),
                    display_name: "Song.mp3".to_owned(),
                    mime_type: "audio/mpeg".to_owned(),
                    file_size: 4096,
                    modified_secs: 10,
                    title: Some("Song".to_owned()),
                    artist: Some("Artist".to_owned()),
                    duration_secs: Some(100.0),
                }],
            )
            .expect("add tree");
        let source_id = manager.snapshot().tracks[0].source_id.clone();
        db.fail_collection_analysis(&source_id, LEGACY_SAF_ANALYSIS_ERROR)
            .expect("simulate legacy failure");
        let mut old_row = db
            .load_tracks()
            .expect("tracks")
            .into_iter()
            .find(|row| row.source_id == source_id)
            .expect("legacy track");
        old_row.metadata_probed = true;
        db.update_track_metadata_batch(&[old_row])
            .expect("simulate old probed metadata");
        db.set_meta("saf_metadata_reset_v1", "0")
            .expect("simulate missing reset flag");
        drop(manager);

        let reopened = CollectionManager::new();
        reopened
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("reopen");
        let healed = reopened.snapshot();
        assert_eq!(healed.tracks.len(), 1);
        assert_eq!(healed.tracks[0].source_id, source_id);
        assert_eq!(healed.tracks[0].analysis_state, "unanalyzed");
        assert_eq!(healed.tracks[0].analysis_error, None);
        assert!(!healed.tracks[0].metadata_probed);
        assert_eq!(
            db.get_meta("saf_metadata_reset_v1")
                .expect("meta")
                .as_deref(),
            Some("1")
        );
        assert!(reopened.claim_next_job().is_none());
        assert!(db.load_analysis_jobs().expect("jobs").is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn folder_registration_exposes_queued_state_and_scan_progress() {
        let root = temp_root("scan-progress");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        let folder = root.join("Music");
        fs::create_dir_all(&folder).expect("create folder");
        let folder_id = manager
            .register_path_folder(folder.to_str().expect("path"))
            .expect("register");
        let queued = manager.snapshot();
        assert_eq!(queued.folders[0].scan_state, "queued");
        assert_eq!(queued.folders[0].scan_progress, None);
        assert!(manager.mark_folder_scanning(&folder_id).expect("mark"));
        assert!(manager.set_scan_progress(&folder_id, Some(0.5)));
        let scanning = manager.snapshot();
        assert_eq!(scanning.folders[0].scan_state, "scanning");
        assert_eq!(scanning.folders[0].scan_progress, Some(0.5));
        assert!(!manager.set_scan_progress(&folder_id, Some(0.51)));
        assert!(manager.set_scan_progress(&folder_id, None));
        assert!(
            manager
                .finish_folder_scan_state(&folder_id, None)
                .expect("finish")
        );
        let idle = manager.snapshot();
        assert_eq!(idle.folders[0].scan_state, "idle");
        assert_eq!(idle.folders[0].scan_progress, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migrates_v1_collection_index_to_v2_path_locations() {
        let root = temp_root("migrate-v1");
        let index_path = root.join("collection.json");
        fs::write(
            &index_path,
            r#"{
                "version": 1,
                "folders": [{"id":"folder","path":"/music","name":"Music","added_at_secs":1}],
                "tracks": [{
                    "source_id":"abc","folder_id":"folder","path":"/music/a.mp3",
                    "file_name":"a.mp3","title":"A","file_size":1,"modified_secs":1,
                    "added_at_secs":1,"analysis_state":"done"
                }]
            }"#,
        )
        .expect("write v1 index");
        let manager = CollectionManager::new();
        manager
            .configure(index_path, root.join("analysis"))
            .expect("configure");
        let snapshot = manager.snapshot();
        assert_eq!(snapshot.folders.len(), 1);
        assert_eq!(snapshot.folders[0].location_kind, "path");
        assert_eq!(snapshot.tracks.len(), 1);
        assert_eq!(snapshot.tracks[0].analysis_state, "done");
        let persisted: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(root.join("collection.json")).expect("read"))
                .expect("parse");
        assert_eq!(persisted["version"], 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn query_filters_tags_and_paginates_deterministically() {
        let root = temp_root("query");
        let folder = root.join("Music");
        fs::create_dir_all(&folder).expect("create folder");
        fs::write(folder.join("Alpha - First.mp3"), b"audio").expect("write first");
        fs::write(folder.join("Beta - Second.mp3"), b"audio").expect("write second");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        manager
            .add_folder(folder.to_str().expect("folder path"))
            .expect("add");
        {
            let mut inner = manager.inner.lock().expect("lock");
            for track in &mut inner.index.tracks {
                if track.title == "First" {
                    track.album = Some("Album One".to_owned());
                    track.genre = Some("House".to_owned());
                    track.year = Some(2020);
                } else {
                    track.artist = Some("Alpha".to_owned());
                    track.album = Some("Album Two".to_owned());
                    track.genre = Some("Techno".to_owned());
                    track.year = Some(2023);
                }
            }
            manager.persist_locked(&inner).expect("persist");
        }
        let page = manager
            .query_folder(&CollectionQueryDto {
                query: "house".to_owned(),
                origin: "folder".to_owned(),
                genre: Some("House".to_owned()),
                limit: 10,
                ..CollectionQueryDto::default()
            })
            .expect("query");
        assert_eq!(page.1, 1);
        assert_eq!(page.0[0].title, "First");
        assert_eq!(page.0[0].year, Some(2020));
        let all = manager
            .query_folder(&CollectionQueryDto {
                origin: "folder".to_owned(),
                sort: "artist".to_owned(),
                limit: 1,
                offset: 0,
                ..CollectionQueryDto::default()
            })
            .expect("first page");
        assert_eq!(all.1, 2);
        assert_eq!(all.0.len(), 1);
        assert_eq!(all.0[0].artist.as_deref(), Some("Alpha"));
        let options = manager.filter_options().expect("options");
        assert_eq!(
            options.genres,
            vec!["House".to_owned(), "Techno".to_owned()]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn db_backed_collection_scans_persists_and_queries() {
        let root = temp_root("db");
        let db = crate::db::PartyDb::open_quarantine(&root.join("party-player.db"))
            .expect("open db")
            .db;
        let folder = root.join("Music");
        fs::create_dir_all(&folder).expect("create folder");
        let fixture = fixture_audio();
        if fixture.is_file() {
            fs::copy(&fixture, folder.join("Tone Artist - Tone Song.wav")).expect("copy");
        } else {
            fs::write(folder.join("Tone Artist - Tone Song.wav"), b"audio").expect("write");
        }
        let manager = CollectionManager::new();
        manager
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("configure db");
        manager
            .add_folder(folder.to_str().expect("folder path"))
            .expect("scan");
        assert_eq!(db.load_tracks().expect("tracks").len(), 1);
        let mut folders = db.load_folders().expect("folders");
        let folder_row = folders.remove(0);
        assert_eq!(folder_row.scan_state, "idle");
        assert!(folder_row.last_scanned_secs.is_some());
        let page = manager
            .query_folder(&CollectionQueryDto {
                origin: "folder".to_owned(),
                limit: 10,
                ..CollectionQueryDto::default()
            })
            .expect("query");
        assert_eq!(page.1, 1);
        assert_eq!(page.0[0].analysis_state, "unanalyzed");
        assert_eq!(manager.snapshot().pending_count, 0);
        assert!(manager.claim_next_job().is_none());
        if fixture.is_file() {
            assert_eq!(page.0[0].sample_rate_hz, Some(22_050));
            assert_eq!(page.0[0].bit_depth, Some(16));
            assert_eq!(page.0[0].channels, Some(1));
            assert_eq!(
                page.0[0].quality.as_ref().map(|quality| quality.tier),
                Some(party_media::QualityTier::Lossless)
            );
        }
        manager
            .reanalyze(Some(vec![page.0[0].source_id.clone()]))
            .expect("reanalyze");
        let job = manager.claim_next_job().expect("job");
        let mut data = TrackAnalysisData {
            duration_secs: 42.0,
            bpm: Some(128.0),
            style_tags: vec!["House".to_owned()],
            confidence: 0.9,
            source: "local+test".to_owned(),
            ..TrackAnalysisData::default()
        };
        let LocalSource::Path(job_path) = &job.source else {
            panic!("expected path job");
        };
        data.file_size = fs::metadata(job_path).expect("metadata").len();
        manager
            .finish_job(&job.source_id, Ok(data))
            .expect("finish");
        let reopened = CollectionManager::new();
        reopened
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("reopen");
        let snapshot = reopened.snapshot();
        assert_eq!(snapshot.tracks.len(), 1);
        assert_eq!(snapshot.tracks[0].analysis_state, "done");
        assert_eq!(snapshot.tracks[0].bpm, Some(128.0));
        if fixture.is_file() {
            assert_eq!(snapshot.tracks[0].sample_rate_hz, Some(22_050));
            assert_eq!(snapshot.tracks[0].bit_depth, Some(16));
            assert_eq!(snapshot.tracks[0].channels, Some(1));
        }
        reopened.remove_folder(&folder_row.id).expect("remove");
        assert!(db.load_folders().expect("folders").is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn probes_and_exposes_local_quality_metadata_from_fixture() {
        let fixture = fixture_audio();
        if !fixture.is_file() {
            return;
        }
        let tags = probe_audio_metadata(&fixture);
        assert_eq!(tags.container_format.as_deref(), Some("wav"));
        assert_eq!(tags.sample_rate_hz, Some(22_050));
        assert_eq!(tags.bit_depth, Some(16));
        assert_eq!(tags.channels, Some(1));
        assert!(
            tags.bitrate_kbps
                .is_some_and(|value| (350..=356).contains(&value)),
            "unexpected fixture bitrate: {:?}",
            tags.bitrate_kbps
        );

        let root = temp_root("quality");
        let folder = root.join("Music");
        fs::create_dir_all(&folder).expect("create folder");
        fs::copy(&fixture, folder.join("Tone Artist - Tone Song.wav")).expect("copy fixture");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        manager
            .add_folder(folder.to_str().expect("folder path"))
            .expect("scan");
        let snapshot = manager.snapshot();
        assert_eq!(snapshot.tracks.len(), 1);
        let track = &snapshot.tracks[0];
        assert_eq!(track.format.as_deref(), Some("wav"));
        assert_eq!(track.sample_rate_hz, Some(22_050));
        assert_eq!(track.bit_depth, Some(16));
        assert_eq!(track.channels, Some(1));
        assert!(
            track
                .bitrate_kbps
                .is_some_and(|value| (350..=356).contains(&value))
        );
        let quality = track.quality.as_ref().expect("local quality");
        assert_eq!(quality.tier, party_media::QualityTier::Lossless);
        assert_eq!(quality.codec.as_deref(), Some("pcm"));
        assert_eq!(quality.container.as_deref(), Some("wav"));
        assert_eq!(quality.sample_rate_hz, Some(22_050));
        assert_eq!(quality.bit_depth, Some(16));
        assert_eq!(quality.channels, Some(1));
        assert!(quality.bitrate_kbps.is_some());

        // Legacy JSON index persistence keeps the additive quality fields.
        let reopened = CollectionManager::new();
        reopened
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("reopen");
        let persisted = reopened.snapshot();
        assert_eq!(persisted.tracks[0].sample_rate_hz, Some(22_050));
        assert_eq!(persisted.tracks[0].bit_depth, Some(16));
        assert_eq!(persisted.tracks[0].channels, Some(1));
        assert!(persisted.tracks[0].quality.is_some());

        // Unreadable files still fall back to filename metadata with unknown quality details.
        let broken = probe_audio_metadata(&root.join("Broken.wav"));
        assert_eq!(broken.sample_rate_hz, None);
        assert_eq!(broken.bit_depth, None);
        assert_eq!(broken.channels, None);
        assert_eq!(broken.bitrate_kbps, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn tree_scan_imports_more_than_ten_thousand_entries_without_jobs() {
        let root = temp_root("tree-large");
        let db = crate::db::PartyDb::open_quarantine(&root.join("party-player.db"))
            .expect("open db")
            .db;
        let manager = CollectionManager::new();
        manager
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3ALarge";
        let entries: Vec<TreeDocumentEntry> = (0..10_050)
            .map(|index| TreeDocumentEntry {
                document_id: format!("primary:Large/Track {index}.mp3"),
                display_name: format!("Artist - Track {index}.mp3"),
                mime_type: "audio/mpeg".to_owned(),
                file_size: 1024,
                modified_secs: 100 + index as u64,
                title: None,
                artist: None,
                duration_secs: None,
            })
            .collect();
        manager
            .add_tree_folder(tree_uri, "Large", entries)
            .expect("add large tree");
        let snapshot = manager.snapshot();
        assert_eq!(snapshot.tracks.len(), 10_050);
        assert_eq!(snapshot.folders.len(), 1);
        assert_eq!(snapshot.pending_count, 0);
        assert_eq!(snapshot.analyzing_count, 0);
        assert_eq!(snapshot.unanalyzed_count, 10_050);
        assert_eq!(snapshot.metadata_probed_count, 0);
        assert_eq!(snapshot.metadata_pending_count, 10_050);
        assert_eq!(snapshot.folders[0].unanalyzed_count, 10_050);
        assert_eq!(snapshot.folders[0].metadata_pending_count, 10_050);
        assert_eq!(snapshot.folders[0].scan_discovered_count, None);
        assert!(
            snapshot
                .tracks
                .iter()
                .all(|track| track.analysis_state == "unanalyzed" && !track.metadata_probed)
        );
        assert_eq!(snapshot.tracks[0].title, "Track 0");
        assert_eq!(snapshot.tracks[0].artist.as_deref(), Some("Artist"));
        assert!(manager.claim_next_job().is_none());
        assert!(db.load_analysis_jobs().expect("jobs").is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_discovered_count_is_exposed_and_cleared() {
        let root = temp_root("scan-found");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        let folder_id = manager
            .register_tree_folder(tree_uri, "Music")
            .expect("register");
        assert_eq!(manager.snapshot().folders[0].scan_discovered_count, None);
        assert!(manager.set_scan_found(&folder_id, 123));
        assert!(!manager.set_scan_found(&folder_id, 123));
        assert_eq!(
            manager.snapshot().folders[0].scan_discovered_count,
            Some(123)
        );
        assert!(manager.mark_folder_scanning(&folder_id).expect("mark"));
        assert_eq!(manager.snapshot().folders[0].scan_discovered_count, None);
        assert!(manager.set_scan_found(&folder_id, 50));
        manager
            .add_tree_folder(tree_uri, "Music", Vec::new())
            .expect("add tree");
        assert_eq!(manager.snapshot().folders[0].scan_discovered_count, None);
        assert!(manager.set_scan_found(&folder_id, 7));
        assert!(manager.set_scan_found(&folder_id, 0));
        assert!(!manager.set_scan_found(&folder_id, 0));
        assert!(manager.set_scan_found(&folder_id, 7));
        assert!(
            manager
                .finish_folder_scan_state(&folder_id, None)
                .expect("finish")
        );
        assert_eq!(manager.snapshot().folders[0].scan_discovered_count, None);
        assert!(manager.set_scan_found(&folder_id, 9));
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("reconfigure");
        assert_eq!(manager.snapshot().folders[0].scan_discovered_count, None);
        assert!(manager.set_scan_found(&folder_id, 4));
        manager.remove_folder(&folder_id).expect("remove");
        assert!(manager.snapshot().folders.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn metadata_updates_are_claimed_applied_and_persisted() {
        let root = temp_root("metadata-worker");
        let db = crate::db::PartyDb::open_quarantine(&root.join("party-player.db"))
            .expect("open db")
            .db;
        let manager = CollectionManager::new();
        manager
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        manager
            .add_tree_folder(
                tree_uri,
                "Music",
                vec![
                    TreeDocumentEntry {
                        document_id: "primary:Music/One - First.mp3".to_owned(),
                        display_name: "One - First.mp3".to_owned(),
                        mime_type: "audio/mpeg".to_owned(),
                        file_size: 1024,
                        modified_secs: 1,
                        title: None,
                        artist: None,
                        duration_secs: None,
                    },
                    TreeDocumentEntry {
                        document_id: "primary:Music/Two - Second.mp3".to_owned(),
                        display_name: "Two - Second.mp3".to_owned(),
                        mime_type: "audio/mpeg".to_owned(),
                        file_size: 2048,
                        modified_secs: 2,
                        title: None,
                        artist: None,
                        duration_secs: None,
                    },
                ],
            )
            .expect("add tree");
        let before = manager.snapshot();
        assert_eq!(before.metadata_pending_count, 2);
        assert_eq!(before.metadata_probed_count, 0);
        let batch = manager.claim_metadata_batch(4);
        assert_eq!(batch.len(), 2);
        assert!(manager.claim_metadata_batch(4).is_empty());
        let first_id = batch[0].0.clone();
        let second_id = batch[1].0.clone();
        assert!(matches!(&batch[0].1, LocalSource::Tree { .. }));
        manager.release_metadata_inflight(std::slice::from_ref(&first_id));
        let reclaimed = manager.claim_metadata_batch(4);
        assert_eq!(reclaimed.len(), 1);
        assert_eq!(reclaimed[0].0, first_id);

        let update = MetadataUpdate {
            title: Some("Tagged Title".to_owned()),
            artist: Some("Tagged Artist".to_owned()),
            album: Some("Tagged Album".to_owned()),
            album_artist: Some("Tagged Album Artist".to_owned()),
            genre: Some("House".to_owned()),
            year: Some(2020),
            track_number: Some(3),
            disc_number: Some(1),
            duration_secs: Some(123.5),
            container_format: Some("flac".to_owned()),
            bitrate_kbps: Some(900),
            sample_rate_hz: Some(44_100),
            bit_depth: Some(16),
            channels: Some(2),
        };
        assert!(manager.apply_metadata_update(&second_id, update));
        let tagged = manager
            .snapshot()
            .tracks
            .into_iter()
            .find(|track| track.source_id == second_id)
            .expect("tagged track");
        assert_eq!(tagged.title, "Tagged Title");
        assert_eq!(tagged.artist.as_deref(), Some("Tagged Artist"));
        assert_eq!(tagged.album.as_deref(), Some("Tagged Album"));
        assert_eq!(tagged.album_artist.as_deref(), Some("Tagged Album Artist"));
        assert_eq!(tagged.genre.as_deref(), Some("House"));
        assert_eq!(tagged.year, Some(2020));
        assert_eq!(tagged.track_number, Some(3));
        assert_eq!(tagged.disc_number, Some(1));
        assert_eq!(tagged.duration_secs, Some(123.5));
        assert_eq!(tagged.format.as_deref(), Some("flac"));
        assert_eq!(tagged.bitrate_kbps, Some(900));
        assert_eq!(tagged.sample_rate_hz, Some(44_100));
        assert_eq!(tagged.bit_depth, Some(16));
        assert_eq!(tagged.channels, Some(2));
        assert!(tagged.metadata_probed);

        // Partial updates preserve existing fields and a failed probe still marks the track probed.
        assert!(manager.apply_metadata_update(
            &second_id,
            MetadataUpdate {
                title: Some("Renamed Title".to_owned()),
                ..MetadataUpdate::default()
            }
        ));
        assert!(manager.apply_metadata_update(&first_id, MetadataUpdate::default()));
        let after = manager.snapshot();
        assert_eq!(after.metadata_probed_count, 2);
        assert_eq!(after.metadata_pending_count, 0);
        let renamed = after
            .tracks
            .iter()
            .find(|track| track.source_id == second_id)
            .expect("renamed track");
        assert_eq!(renamed.title, "Renamed Title");
        assert_eq!(renamed.artist.as_deref(), Some("Tagged Artist"));
        assert_eq!(renamed.album.as_deref(), Some("Tagged Album"));
        assert!(!manager.has_pending_metadata());

        let persisted = db
            .load_tracks()
            .expect("tracks")
            .into_iter()
            .find(|row| row.source_id == second_id)
            .expect("persisted track");
        assert_eq!(persisted.title, "Renamed Title");
        assert_eq!(persisted.artist.as_deref(), Some("Tagged Artist"));
        assert!(persisted.metadata_probed);

        let reopened = CollectionManager::new();
        reopened
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("reopen");
        let reloaded = reopened
            .snapshot()
            .tracks
            .into_iter()
            .find(|track| track.source_id == second_id)
            .expect("reloaded track");
        assert_eq!(reloaded.title, "Renamed Title");
        assert!(reloaded.metadata_probed);
        assert_eq!(reloaded.analysis_state, "unanalyzed");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn metadata_batch_apply_cursor_and_lightweight_summary_delta() {
        let root = temp_root("metadata-batch");
        let db = crate::db::PartyDb::open_quarantine(&root.join("party-player.db"))
            .expect("open db")
            .db;
        let manager = CollectionManager::new();
        manager
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        let entries: Vec<TreeDocumentEntry> = (1..=5)
            .map(|index| TreeDocumentEntry {
                document_id: format!("primary:Music/Track {index}.mp3"),
                display_name: format!("Track {index}.mp3"),
                mime_type: "audio/mpeg".to_owned(),
                file_size: 1024,
                modified_secs: index,
                title: None,
                artist: None,
                duration_secs: None,
            })
            .collect();
        manager
            .add_tree_folder(tree_uri, "Music", entries)
            .expect("add tree");
        let before = manager.summary();
        assert_eq!(before.metadata_probed_count, 0);
        assert_eq!(before.metadata_pending_count, 5);
        assert_eq!(before.folders[0].metadata_pending_count, 5);

        let first_batch = manager.claim_metadata_batch(2);
        assert_eq!(first_batch.len(), 2);
        let second_batch = manager.claim_metadata_batch(2);
        assert_eq!(second_batch.len(), 2);
        let ids: Vec<String> = first_batch
            .iter()
            .chain(second_batch.iter())
            .map(|(id, _)| id.clone())
            .collect();
        assert_eq!(
            ids.iter().collect::<HashSet<_>>().len(),
            4,
            "cursor must not reclaim inflight rows"
        );
        let update = |title: &str| MetadataUpdate {
            title: Some(title.to_owned()),
            artist: Some("Batch Artist".to_owned()),
            ..MetadataUpdate::default()
        };
        let batch: Vec<(String, MetadataUpdate)> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.clone(), update(&format!("Batch {index}"))))
            .collect();
        let revision_before = manager.revision();
        let updated_ids = manager.apply_metadata_batch(batch);
        assert_eq!(updated_ids.len(), 4);
        assert_eq!(manager.revision(), revision_before + 1);

        let after = manager.summary();
        assert_eq!(after.metadata_probed_count, 4);
        assert_eq!(after.metadata_pending_count, 1);
        assert_eq!(after.folders[0].metadata_probed_count, 4);
        assert_eq!(after.folders[0].metadata_pending_count, 1);
        let remaining = manager.claim_metadata_batch(4);
        assert_eq!(remaining.len(), 1);
        assert!(!ids.contains(&remaining[0].0));
        assert!(manager.claim_metadata_batch(4).is_empty());
        manager.release_metadata_inflight(std::slice::from_ref(&remaining[0].0));
        assert!(
            manager
                .apply_metadata_batch(vec![(remaining[0].0.clone(), update("Stale"))])
                .is_empty(),
            "an update whose claim was cleared must not be applied"
        );
        let reclaimed = manager.claim_metadata_batch(4);
        assert_eq!(reclaimed.len(), 1);
        assert_eq!(reclaimed[0].0, remaining[0].0);
        manager.release_metadata_inflight(std::slice::from_ref(&reclaimed[0].0));

        let (delta_revision, delta_tracks) = manager.track_dtos_for_ids(&updated_ids);
        assert_eq!(delta_revision, manager.revision());
        assert_eq!(delta_tracks.len(), 4);
        assert!(delta_tracks.iter().all(|track| track.metadata_probed));
        assert!(
            delta_tracks
                .iter()
                .all(|track| track.artist.as_deref() == Some("Batch Artist"))
        );

        let persisted = db.load_tracks().expect("persisted tracks");
        assert_eq!(
            persisted
                .iter()
                .filter(|row| row.metadata_probed && row.title.starts_with("Batch "))
                .count(),
            4
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hydrate_resets_non_done_analysis_and_preserves_done() {
        let root = temp_root("hydrate-on-demand");
        let db = crate::db::PartyDb::open_quarantine(&root.join("party-player.db"))
            .expect("open db")
            .db;
        let manager = CollectionManager::new();
        manager
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        manager
            .add_tree_folder(
                tree_uri,
                "Music",
                vec![
                    TreeDocumentEntry {
                        document_id: "primary:Music/Done.mp3".to_owned(),
                        display_name: "Artist - Done.mp3".to_owned(),
                        mime_type: "audio/mpeg".to_owned(),
                        file_size: 1024,
                        modified_secs: 1,
                        title: None,
                        artist: None,
                        duration_secs: None,
                    },
                    TreeDocumentEntry {
                        document_id: "primary:Music/Failed.mp3".to_owned(),
                        display_name: "Artist - Failed.mp3".to_owned(),
                        mime_type: "audio/mpeg".to_owned(),
                        file_size: 1024,
                        modified_secs: 2,
                        title: None,
                        artist: None,
                        duration_secs: None,
                    },
                    TreeDocumentEntry {
                        document_id: "primary:Music/Pending.mp3".to_owned(),
                        display_name: "Artist - Pending.mp3".to_owned(),
                        mime_type: "audio/mpeg".to_owned(),
                        file_size: 1024,
                        modified_secs: 3,
                        title: None,
                        artist: None,
                        duration_secs: None,
                    },
                ],
            )
            .expect("add tree");
        let snapshot = manager.snapshot();
        let done_id = snapshot
            .tracks
            .iter()
            .find(|track| track.title == "Done")
            .expect("done track")
            .source_id
            .clone();
        let failed_id = snapshot
            .tracks
            .iter()
            .find(|track| track.title == "Failed")
            .expect("failed track")
            .source_id
            .clone();
        let pending_id = snapshot
            .tracks
            .iter()
            .find(|track| track.title == "Pending")
            .expect("pending track")
            .source_id
            .clone();
        manager
            .finish_job(
                &done_id,
                Ok(TrackAnalysisData {
                    duration_secs: 100.0,
                    bpm: Some(122.0),
                    source: "local".to_owned(),
                    ..TrackAnalysisData::default()
                }),
            )
            .expect("finish done track");
        db.update_track_analysis_state(&failed_id, "failed", Some("boom"), None)
            .expect("mark failed");
        db.update_track_analysis_state(&pending_id, "pending", None, None)
            .expect("mark pending");
        db.upsert_analysis_job(&AnalysisJobRow {
            source_id: pending_id.clone(),
            priority: AnalysisPriority::ManualReanalysis.as_i64(),
            force: true,
            attempts: 1,
            enqueued_at_secs: 1,
        })
        .expect("queue job");

        let reopened = CollectionManager::new();
        reopened
            .configure_with_db(db.clone(), root.join("analysis"), None)
            .expect("reopen");
        let healed = reopened.snapshot();
        assert_eq!(healed.pending_count, 0);
        assert_eq!(healed.analyzing_count, 0);
        assert_eq!(healed.unanalyzed_count, 2);
        let done = healed
            .tracks
            .iter()
            .find(|track| track.source_id == done_id)
            .expect("done track after reopen");
        assert_eq!(done.analysis_state, "done");
        assert_eq!(done.bpm, Some(122.0));
        let loaded = reopened
            .analysis_record(&done_id)
            .expect("reload full local analysis record");
        assert_eq!(loaded.bpm, Some(122.0));
        assert_eq!(loaded.duration_secs, 100.0);
        assert!(reopened.analysis_record(&failed_id).is_none());
        let failed = healed
            .tracks
            .iter()
            .find(|track| track.source_id == failed_id)
            .expect("failed track after reopen");
        assert_eq!(failed.analysis_state, "unanalyzed");
        assert_eq!(failed.analysis_error, None);
        let pending = healed
            .tracks
            .iter()
            .find(|track| track.source_id == pending_id)
            .expect("pending track after reopen");
        assert_eq!(pending.analysis_state, "unanalyzed");
        assert_eq!(pending.analysis_error, None);
        assert!(reopened.claim_next_job().is_none());
        assert!(db.load_analysis_jobs().expect("jobs").is_empty());

        reopened
            .reanalyze(Some(vec![failed_id.clone()]))
            .expect("manual reanalyze");
        assert_eq!(
            reopened
                .snapshot()
                .tracks
                .iter()
                .find(|track| track.source_id == failed_id)
                .expect("reanalyzed track")
                .analysis_state,
            "pending"
        );
        let job = reopened.claim_next_job().expect("manual job");
        assert_eq!(job.source_id, failed_id);
        assert_eq!(job.priority, AnalysisPriority::ManualReanalysis);
        assert!(job.force);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn foreground_analysis_transitions_and_done_query() {
        let root = temp_root("foreground-state");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        manager
            .add_tree_folder(
                tree_uri,
                "Music",
                vec![TreeDocumentEntry {
                    document_id: "primary:Music/Song.mp3".to_owned(),
                    display_name: "Artist - Song.mp3".to_owned(),
                    mime_type: "audio/mpeg".to_owned(),
                    file_size: 1024,
                    modified_secs: 1,
                    title: None,
                    artist: None,
                    duration_secs: None,
                }],
            )
            .expect("add tree");
        let source_id = manager.snapshot().tracks[0].source_id.clone();
        assert!(!manager.analysis_done(&source_id));
        assert!(!manager.promote_job_to_foreground(&source_id));
        let analyzing = manager.snapshot();
        assert_eq!(analyzing.tracks[0].analysis_state, "analyzing");
        assert_eq!(analyzing.tracks[0].analysis_error, None);
        assert!(!analyzing.tracks[0].metadata_probed);
        assert!(manager.set_progress(&source_id, Some("decoding".to_owned()), Some(0.42)));
        let progressing = manager.snapshot();
        assert_eq!(progressing.tracks[0].analysis_state, "analyzing");
        assert_eq!(
            progressing.tracks[0].analysis_stage.as_deref(),
            Some("decoding")
        );
        assert_eq!(progressing.tracks[0].analysis_progress, Some(0.42));
        assert!(manager.clear_progress(&source_id));
        assert_eq!(manager.snapshot().tracks[0].analysis_progress, None);
        assert!(manager.set_progress(&source_id, Some("decoding".to_owned()), Some(0.42)));
        manager.reset_cancelled_foreground(&source_id);
        let reset = manager.snapshot();
        assert_eq!(reset.tracks[0].analysis_state, "unanalyzed");
        assert_eq!(reset.tracks[0].analysis_error, None);
        assert_eq!(reset.tracks[0].analysis_stage, None);
        assert_eq!(reset.tracks[0].analysis_progress, None);
        assert!(manager.claim_next_job().is_none());

        manager
            .finish_job(
                &source_id,
                Ok(TrackAnalysisData {
                    duration_secs: 60.0,
                    bpm: Some(120.0),
                    source: "local".to_owned(),
                    ..TrackAnalysisData::default()
                }),
            )
            .expect("finish");
        assert!(manager.analysis_done(&source_id));
        assert_eq!(manager.snapshot().tracks[0].analysis_state, "done");

        manager
            .finish_job(&source_id, Err("decode failed".to_owned()))
            .expect("fail");
        assert!(!manager.analysis_done(&source_id));
        let failed = manager.snapshot();
        assert_eq!(failed.tracks[0].analysis_state, "failed");
        assert_eq!(
            failed.tracks[0].analysis_error.as_deref(),
            Some("decode failed")
        );
        assert!(manager.claim_next_job().is_none());

        manager
            .reanalyze(Some(vec![source_id.clone()]))
            .expect("reanalyze");
        let job = manager.claim_next_job().expect("manual job before promote");
        manager.requeue_job(job);
        assert!(manager.promote_job_to_foreground(&source_id));
        assert_eq!(manager.snapshot().tracks[0].analysis_state, "analyzing");
        assert!(manager.claim_next_job().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stop_background_analysis_clears_residual_jobs_and_preserves_done() {
        let root = temp_root("stop-background");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        let entry = |document_id: &str| TreeDocumentEntry {
            document_id: document_id.to_owned(),
            display_name: format!("Artist - {document_id}.mp3"),
            mime_type: "audio/mpeg".to_owned(),
            file_size: 1024,
            modified_secs: 1,
            title: None,
            artist: None,
            duration_secs: None,
        };
        manager
            .add_tree_folder(tree_uri, "Music", vec![entry("a"), entry("b")])
            .expect("add tree");
        let ids: Vec<String> = manager
            .snapshot()
            .tracks
            .iter()
            .map(|track| track.source_id.clone())
            .collect();
        assert_eq!(ids.len(), 2);
        manager.reanalyze(None).expect("legacy reanalyze");
        assert_eq!(manager.snapshot().pending_count, 2);
        manager
            .finish_job(
                &ids[0],
                Ok(TrackAnalysisData {
                    duration_secs: 60.0,
                    bpm: Some(120.0),
                    source: "local".to_owned(),
                    ..TrackAnalysisData::default()
                }),
            )
            .expect("finish one");
        let stopped = manager.stop_background_analysis().expect("stop");
        assert_eq!(stopped, 1);
        let snapshot = manager.snapshot();
        assert_eq!(snapshot.pending_count, 0);
        assert_eq!(snapshot.analyzing_count, 0);
        assert!(manager.claim_next_job().is_none());
        let done = snapshot
            .tracks
            .iter()
            .find(|track| track.source_id == ids[0])
            .expect("done track");
        assert_eq!(done.analysis_state, "done");
        let reset = snapshot
            .tracks
            .iter()
            .find(|track| track.source_id == ids[1])
            .expect("reset track");
        assert_eq!(reset.analysis_state, "unanalyzed");
        assert_eq!(reset.analysis_error, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn metadata_timeout_fallback_marks_probed_without_overwriting_filename_title() {
        let root = temp_root("metadata-fallback");
        let manager = CollectionManager::new();
        manager
            .configure(root.join("collection.json"), root.join("analysis"))
            .expect("configure");
        let tree_uri = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        manager
            .add_tree_folder(
                tree_uri,
                "Music",
                vec![TreeDocumentEntry {
                    document_id: "primary:Music/Artist - Song.mp3".to_owned(),
                    display_name: "Artist - Song.mp3".to_owned(),
                    mime_type: "audio/mpeg".to_owned(),
                    file_size: 1024,
                    modified_secs: 1,
                    title: None,
                    artist: None,
                    duration_secs: None,
                }],
            )
            .expect("add tree");
        let before = manager.snapshot();
        let source_id = before.tracks[0].source_id.clone();
        assert!(!before.tracks[0].metadata_probed);
        let title_before = before.tracks[0].title.clone();
        assert!(manager.apply_metadata_update(&source_id, MetadataUpdate::default()));
        let after = manager.snapshot();
        assert!(after.tracks[0].metadata_probed);
        assert_eq!(after.tracks[0].title, title_before);
        assert_eq!(after.metadata_pending_count, 0);
        let _ = fs::remove_dir_all(&root);
    }
}
