//! SQLite storage layer for the Master app (spec 022).
//!
//! One app-data SQLite database (`party-player.db`) opened in WAL mode is the canonical store
//! for collection folders/tracks, history, likes, notifications, analyses, waveforms, analysis
//! jobs and the inference cache. Legacy JSON files are imported once, transactionally, and left
//! on disk as backups. All text search goes through explicit FTS5 tables (unicode61 with
//! diacritic removal) with a bounded LIKE fallback.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use party_analysis::{ANALYSIS_VERSION, TrackAnalysisData};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde::{Deserialize, Serialize};

pub const DB_FILE_NAME: &str = "party-player.db";
pub const SCHEMA_VERSION: i64 = 2;
pub const MAX_HISTORY_ENTRIES: usize = 500;
pub const MAX_NOTIFICATION_ENTRIES: usize = 100;
pub const MAX_LEGACY_FILE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_IMPORT_FILE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_EXPORT_ROWS: usize = 250_000;
pub const MAX_INFERENCE_CACHE_BYTES: i64 = 64 * 1024 * 1024;
pub const WAVEFORM_BLOB_VERSION: u8 = 1;
pub const MAX_TITLE_CHARS: usize = 300;
pub const MAX_ARTIST_CHARS: usize = 200;
pub const MAX_GENRE_CHARS: usize = 120;
const BATCH_FLUSH_ROWS: usize = 200;
const BATCH_FLUSH_DELAY: Duration = Duration::from_millis(250);
const MAX_LEGACY_SIDECAR_BYTES: u64 = 16 * 1024 * 1024;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn default_history_outcome() -> String {
    "completed".to_owned()
}

fn default_pending_state() -> String {
    "pending".to_owned()
}

fn default_location_kind() -> String {
    "path".to_owned()
}

fn default_available() -> bool {
    true
}

fn default_scalar_f32() -> f32 {
    0.0
}

/// Persistent playback history row (JSON contract identical to the Master DTO).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryDto {
    pub id: String,
    pub played_at_secs: u64,
    pub playback_id: String,
    pub round: u32,
    pub participant: String,
    pub display_name: Option<String>,
    pub title: String,
    pub provider: String,
    pub source_id: String,
    #[serde(default)]
    pub artist: Option<String>,
    pub cached: bool,
    #[serde(default = "default_history_outcome")]
    pub outcome: String,
    #[serde(default)]
    pub liked: bool,
    #[serde(default)]
    pub like_count: u32,
    #[serde(default)]
    pub skip_yes: Option<u32>,
    #[serde(default)]
    pub skip_no: Option<u32>,
    #[serde(default)]
    pub skip_eligible: Option<u32>,
    #[serde(default)]
    pub origin: Option<String>,
}

/// Persistent notification row (JSON contract identical to the Master DTO).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationDto {
    pub id: String,
    pub event_id: u64,
    pub category: String,
    pub kind: String,
    pub group_key: String,
    pub title: String,
    pub detail: String,
    pub tone: String,
    pub timestamp_secs: u64,
    pub read: bool,
    pub count: u32,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderRow {
    pub id: String,
    pub path: String,
    pub name: String,
    pub added_at_secs: u64,
    pub last_scanned_secs: Option<u64>,
    pub scan_state: String,
    pub scan_checkpoint: Option<String>,
    pub location_kind: String,
    pub tree_uri: Option<String>,
    pub available: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackRow {
    pub source_id: String,
    pub folder_id: String,
    pub path: String,
    pub file_name: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub year: Option<u16>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub container_format: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub duration_secs: Option<f64>,
    pub file_size: u64,
    pub modified_secs: u64,
    pub added_at_secs: u64,
    pub analysis_state: String,
    pub analysis_error: Option<String>,
    pub analyzed_at_secs: Option<u64>,
    pub location_kind: String,
    pub tree_uri: Option<String>,
    pub document_id: Option<String>,
    pub available: bool,
    pub metadata_probed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnalysisSummaryRow {
    pub duration_secs: Option<f64>,
    pub bpm: Option<f64>,
    pub key_camelot: Option<String>,
    pub musical_key: Option<String>,
    pub confidence: f32,
    pub source: String,
    pub style_tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CollectionTrackRow {
    pub source_id: String,
    pub folder_id: String,
    pub folder_name: String,
    /// Host-only filesystem path (empty for SAF document tracks).
    pub path: String,
    pub file_name: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub year: Option<u16>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub container_format: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub duration_secs: Option<f64>,
    pub file_size: u64,
    pub modified_secs: u64,
    pub added_at_secs: u64,
    pub location_kind: String,
    pub tree_uri: Option<String>,
    pub document_id: Option<String>,
    pub available: bool,
    pub metadata_probed: bool,
    pub analysis_state: String,
    pub analysis_error: Option<String>,
    pub analyzed_at_secs: Option<u64>,
    pub summary: Option<AnalysisSummaryRow>,
    pub liked: bool,
    pub like_count: u32,
    pub waveform_available: bool,
}

#[derive(Clone, Debug)]
pub struct CollectionFilter {
    pub query: String,
    pub liked_only: bool,
    pub style: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub format: Option<String>,
    pub year_from: Option<u16>,
    pub year_to: Option<u16>,
    pub sort: String,
    pub limit: usize,
    pub offset: usize,
}

impl Default for CollectionFilter {
    fn default() -> Self {
        Self {
            query: String::new(),
            liked_only: false,
            style: None,
            artist: None,
            album: None,
            genre: None,
            format: None,
            year_from: None,
            year_to: None,
            sort: "title".to_owned(),
            limit: 100,
            offset: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollectionQueryResult {
    pub items: Vec<CollectionTrackRow>,
    pub total: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnalysisJobRow {
    pub source_id: String,
    pub priority: i64,
    pub force: bool,
    pub attempts: u32,
    pub enqueued_at_secs: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DecodedWaveform {
    pub peaks: Vec<f32>,
    pub duration_secs: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct StorageStats {
    pub database_bytes: u64,
    pub wal_bytes: u64,
    pub audio_cache_bytes: u64,
    pub thumbnail_bytes: u64,
    pub lyrics_bytes: u64,
    pub models_bytes: u64,
    pub analyses_bytes: u64,
    pub waveforms_bytes: u64,
    pub inference_cache_bytes: u64,
    pub legacy_sidecars_bytes: u64,
    pub total_bytes: u64,
    /// `None` when the platform cannot report free space without unsafe code.
    pub free_space_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportSummary {
    pub mode: String,
    pub folders: usize,
    pub tracks: usize,
    pub analyses: usize,
    pub history: usize,
    pub likes: usize,
    pub notifications: usize,
}

#[derive(Clone, Debug)]
pub struct LegacyImportPaths {
    pub app_data_dir: PathBuf,
    pub analysis_dir: Option<PathBuf>,
    pub cache_audio_dir: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct StoragePaths {
    pub database_path: PathBuf,
    pub audio_dir: PathBuf,
    pub thumbnail_dir: PathBuf,
    pub lyrics_dir: PathBuf,
    pub models_dir: PathBuf,
    pub analysis_dir: PathBuf,
}

pub struct DbOpenOutcome {
    pub db: Arc<PartyDb>,
    pub notice: Option<String>,
}

#[derive(Default)]
struct PendingWrites {
    history: Option<Vec<HistoryDto>>,
    likes: Option<BTreeMap<String, Vec<String>>>,
    notifications: Option<Vec<NotificationDto>>,
    rows: usize,
    queued_at: Option<Instant>,
}

/// Thread-safe handle around one writer connection and one WAL reader connection.
pub struct PartyDb {
    path: PathBuf,
    writer: Mutex<Connection>,
    reader: Mutex<Connection>,
    pending: Mutex<PendingWrites>,
}

impl PartyDb {
    fn lock_writer(&self) -> MutexGuard<'_, Connection> {
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_reader(&self) -> MutexGuard<'_, Connection> {
        self.reader.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn open_quarantine(path: &Path) -> Result<DbOpenOutcome, String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|error| format!("create database directory: {error}"))?;
        }
        match Self::open_inner(path) {
            Ok(db) => Ok(DbOpenOutcome { db, notice: None }),
            Err(open_error) => {
                let timestamp = now_secs();
                let file_name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(DB_FILE_NAME);
                let quarantine_name = format!("{file_name}.corrupt-{timestamp}");
                let quarantine = path.with_file_name(quarantine_name.clone());
                let _ = fs::rename(path, &quarantine);
                for suffix in ["-wal", "-shm"] {
                    let source = path.with_file_name(format!("{file_name}{suffix}"));
                    if source.exists() {
                        let dest = path.with_file_name(format!("{quarantine_name}{suffix}"));
                        let _ = fs::rename(source, dest);
                    }
                }
                match Self::open_inner(path) {
                    Ok(db) => Ok(DbOpenOutcome {
                        db,
                        notice: Some(format!(
                            "The library database was unreadable ({open_error}) and a fresh one was created after keeping the old file as {quarantine_name}."
                        )),
                    }),
                    Err(error) => Err(format!(
                        "open library database failed after quarantine: {error}"
                    )),
                }
            }
        }
    }

    fn open_inner(path: &Path) -> Result<Arc<PartyDb>, String> {
        let writer = Connection::open(path).map_err(|error| format!("open database: {error}"))?;
        configure_connection(&writer, true)?;
        let existing_version: i64 = writer
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|error| format!("read schema version: {error}"))?;
        if existing_version > SCHEMA_VERSION {
            return Err(format!(
                "database schema v{existing_version} is newer than supported v{SCHEMA_VERSION}"
            ));
        }
        if existing_version < SCHEMA_VERSION {
            let file_size = fs::metadata(path)
                .map(|metadata| metadata.len())
                .unwrap_or(0);
            if file_size > 0 {
                let backup = path.with_file_name(format!(
                    "party-player.db.backup-v{existing_version}-{}",
                    now_secs()
                ));
                let _ = writer.execute_batch("PRAGMA wal_checkpoint(FULL);");
                let _ = fs::copy(path, backup);
            }
            run_migrations(&writer, existing_version)?;
        }
        let reader = Connection::open(path).map_err(|error| format!("open reader: {error}"))?;
        configure_connection(&reader, false)?;
        verify_integrity(&writer)?;
        Ok(Arc::new(PartyDb {
            path: path.to_path_buf(),
            writer: Mutex::new(writer),
            reader: Mutex::new(reader),
            pending: Mutex::new(PendingWrites::default()),
        }))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    #[allow(dead_code)]
    pub fn compile_options(&self) -> Result<Vec<String>, String> {
        let conn = self.lock_reader();
        let mut statement = conn
            .prepare("PRAGMA compile_options")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|error| error.to_string())?;
        let mut options = Vec::new();
        for row in rows {
            options.push(row.map_err(|error| error.to_string())?);
        }
        Ok(options)
    }

    #[allow(dead_code)]
    pub fn has_fts5(&self) -> bool {
        self.compile_options()
            .map(|options| options.iter().any(|option| option.contains("FTS5")))
            .unwrap_or(false)
    }

    pub fn flush_pending(&self) -> Result<(), String> {
        let pending = {
            let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *guard)
        };
        if pending.history.is_none() && pending.likes.is_none() && pending.notifications.is_none() {
            return Ok(());
        }
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        if let Some(rows) = pending.history.as_ref() {
            replace_history_tx(&tx, rows)?;
        }
        if let Some(likes) = pending.likes.as_ref() {
            replace_likes_tx(&tx, likes)?;
        }
        if let Some(rows) = pending.notifications.as_ref() {
            replace_notifications_tx(&tx, rows)?;
        }
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn flush_pending_if_due(&self) -> Result<bool, String> {
        let due = {
            let guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .queued_at
                .is_some_and(|at| at.elapsed() >= BATCH_FLUSH_DELAY)
                || guard.rows >= BATCH_FLUSH_ROWS
        };
        if due {
            self.flush_pending()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn flush_and_checkpoint(&self) -> Result<(), String> {
        self.flush_pending()?;
        let conn = self.lock_writer();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|error| error.to_string())
    }

    fn queue_rows(&self, rows: usize) -> bool {
        let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        guard.rows = guard.rows.saturating_add(rows);
        guard.queued_at.get_or_insert_with(Instant::now);
        guard.rows >= BATCH_FLUSH_ROWS
    }

    pub fn queue_history(&self, rows: Vec<HistoryDto>) -> Result<(), String> {
        let len = rows.len();
        {
            let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            guard.history = Some(rows);
        }
        if self.queue_rows(len) {
            self.flush_pending()?;
        }
        Ok(())
    }

    pub fn queue_likes(&self, likes: BTreeMap<String, Vec<String>>) -> Result<(), String> {
        let len = likes.values().map(Vec::len).sum::<usize>();
        {
            let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            guard.likes = Some(likes);
        }
        if self.queue_rows(len) {
            self.flush_pending()?;
        }
        Ok(())
    }

    pub fn queue_notifications(&self, rows: Vec<NotificationDto>) -> Result<(), String> {
        let len = rows.len();
        {
            let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            guard.notifications = Some(rows);
        }
        if self.queue_rows(len) {
            self.flush_pending()?;
        }
        Ok(())
    }

    pub fn load_history(&self) -> Result<Vec<HistoryDto>, String> {
        let conn = self.lock_reader();
        let mut statement = conn
            .prepare(
                "SELECT id, played_at_secs, playback_id, round, participant, display_name,
                        title, provider, source_id, artist, cached, outcome, liked, like_count,
                        skip_yes, skip_no, skip_eligible, origin
                 FROM history
                 ORDER BY played_at_secs DESC, rowid ASC
                 LIMIT ?1",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(params![MAX_HISTORY_ENTRIES as i64], history_from_row)
            .map_err(|error| error.to_string())?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row.map_err(|error| error.to_string())?);
        }
        Ok(entries)
    }

    #[allow(dead_code)]
    pub fn save_likes_now(&self, likes: &BTreeMap<String, Vec<String>>) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        replace_likes_tx(&tx, likes)?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn load_likes(&self) -> Result<BTreeMap<String, Vec<String>>, String> {
        let conn = self.lock_reader();
        let mut statement = conn
            .prepare(
                "SELECT provider, source_id, participant
                 FROM likes
                 ORDER BY provider, source_id, participant",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        let mut likes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in rows {
            let (provider, source_id, participant) = row.map_err(|error| error.to_string())?;
            likes
                .entry(format!("{provider}:{source_id}"))
                .or_default()
                .push(participant);
        }
        Ok(likes)
    }

    pub fn load_notifications(&self) -> Result<Vec<NotificationDto>, String> {
        let conn = self.lock_reader();
        let mut statement = conn
            .prepare(
                "SELECT id, event_id, category, kind, group_key, title, detail, tone,
                        timestamp_secs, read, count, muted
                 FROM notifications
                 ORDER BY timestamp_secs DESC, rowid ASC
                 LIMIT ?1",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(
                params![MAX_NOTIFICATION_ENTRIES as i64],
                notification_from_row,
            )
            .map_err(|error| error.to_string())?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row.map_err(|error| error.to_string())?);
        }
        Ok(entries)
    }

    // ------------------------------------------------------------------------------------
    // Collection persistence
    // ------------------------------------------------------------------------------------

    pub fn load_folders(&self) -> Result<Vec<FolderRow>, String> {
        let conn = self.lock_reader();
        let mut statement = conn
            .prepare(
                "SELECT id, path, name, added_at_secs, last_scanned_secs, scan_state,
                        scan_checkpoint, location_kind, tree_uri, available
                 FROM folders
                 ORDER BY added_at_secs ASC, id ASC",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok(FolderRow {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    name: row.get(2)?,
                    added_at_secs: u64_from_i64(row.get::<_, i64>(3)?),
                    last_scanned_secs: row.get::<_, Option<i64>>(4)?.map(u64_from_i64),
                    scan_state: row.get(5)?,
                    scan_checkpoint: row.get(6)?,
                    location_kind: row.get(7)?,
                    tree_uri: row.get(8)?,
                    available: row.get::<_, i64>(9)? != 0,
                })
            })
            .map_err(|error| error.to_string())?;
        let mut folders = Vec::new();
        for row in rows {
            folders.push(row.map_err(|error| error.to_string())?);
        }
        Ok(folders)
    }

    pub fn upsert_folder(&self, folder: &FolderRow) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        upsert_folder_tx(&tx, folder)?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn delete_folder(&self, folder_id: &str) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        delete_folder_tx(&tx, folder_id)?;
        tx.commit().map_err(|error| error.to_string())
    }

    #[allow(dead_code)]
    pub fn load_tracks(&self) -> Result<Vec<TrackRow>, String> {
        let conn = self.lock_reader();
        let mut statement = conn
            .prepare(
                "SELECT source_id, folder_id, path, file_name, title, artist, album,
                        album_artist, genre, year, track_number, disc_number, container_format,
                        duration_secs, file_size, modified_secs, added_at_secs, analysis_state,
                        analysis_error, analyzed_at_secs, location_kind, tree_uri, document_id,
                        available, metadata_probed, bitrate_kbps, sample_rate_hz, bit_depth,
                        channels
                 FROM tracks
                 ORDER BY folder_id ASC, path ASC, source_id ASC",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], track_row_from_row)
            .map_err(|error| error.to_string())?;
        let mut tracks = Vec::new();
        for row in rows {
            tracks.push(row.map_err(|error| error.to_string())?);
        }
        Ok(tracks)
    }

    /// Loads tracks joined with analysis summaries so the in-memory collection mirror can be
    /// rebuilt after restart/import/cache clear.
    pub fn load_collection_tracks(&self) -> Result<Vec<CollectionTrackRow>, String> {
        let conn = self.lock_reader();
        let filter = CollectionFilter {
            limit: MAX_EXPORT_ROWS,
            ..CollectionFilter::default()
        };
        Ok(collection_query_with_conn(&conn, None, &filter, false)?.items)
    }

    pub fn load_local_analyses(&self) -> Result<HashMap<String, TrackAnalysisData>, String> {
        let conn = self.lock_reader();
        let mut statement = conn
            .prepare("SELECT source_id, data_json FROM analyses WHERE provider = 'local'")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| error.to_string())?;
        let mut out = HashMap::new();
        for row in rows {
            let (source_id, data_json) = row.map_err(|error| error.to_string())?;
            if data_json.len() > 8 * 1024 * 1024 {
                continue;
            }
            if let Ok(data) = serde_json::from_str::<TrackAnalysisData>(&data_json)
                && data.version == ANALYSIS_VERSION
            {
                out.insert(source_id, data);
            }
        }
        Ok(out)
    }

    #[allow(clippy::type_complexity)]
    pub fn collection_likes_and_waveforms(
        &self,
    ) -> Result<(HashMap<String, (bool, u32)>, HashMap<String, u64>), String> {
        let conn = self.lock_reader();
        let mut likes_map = HashMap::new();
        {
            let mut statement = conn
                .prepare(
                    "SELECT source_id, COUNT(*) FROM likes
                     WHERE provider = 'local' GROUP BY source_id",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })
                .map_err(|error| error.to_string())?;
            for row in rows {
                let (source_id, count) = row.map_err(|error| error.to_string())?;
                let count = u32::try_from(count).unwrap_or(u32::MAX);
                likes_map.insert(source_id, (count > 0, count));
            }
        }
        let mut waveform_map = HashMap::new();
        {
            let mut statement = conn
                .prepare("SELECT source_id, file_size FROM waveforms WHERE provider = 'local'")
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        u64_from_i64(row.get::<_, i64>(1)?),
                    ))
                })
                .map_err(|error| error.to_string())?;
            for row in rows {
                let (source_id, file_size) = row.map_err(|error| error.to_string())?;
                waveform_map.insert(source_id, file_size);
            }
        }
        Ok((likes_map, waveform_map))
    }

    pub fn invalidate_track_analysis(&self, source_id: &str) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        tx.execute(
            "DELETE FROM analyses WHERE provider = 'local' AND source_id = ?1",
            params![source_id],
        )
        .map_err(|error| error.to_string())?;
        tx.execute(
            "DELETE FROM analysis_fts WHERE provider = 'local' AND source_id = ?1",
            params![source_id],
        )
        .map_err(|error| error.to_string())?;
        tx.execute(
            "DELETE FROM waveforms WHERE provider = 'local' AND source_id = ?1",
            params![source_id],
        )
        .map_err(|error| error.to_string())?;
        tx.execute(
            "UPDATE tracks
             SET analysis_state = 'pending', analysis_error = NULL, analyzed_at_secs = NULL
             WHERE source_id = ?1",
            params![source_id],
        )
        .map_err(|error| error.to_string())?;
        sync_collection_fts_for_source_tx(&tx, source_id)?;
        tx.commit().map_err(|error| error.to_string())
    }

    /// Applies one scan batch (<= 250 files) in a single transaction: folder upsert, track
    /// upserts, removed-track cleanup, job changes, FTS synchronization and checkpoint update.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_scan_batch(
        &self,
        folder: &FolderRow,
        upserts: &[TrackRow],
        removed_source_ids: &[String],
        jobs_to_add: &[AnalysisJobRow],
        jobs_to_remove: &[String],
        invalidated_source_ids: &[String],
        scan_state: &str,
        checkpoint: Option<&str>,
        last_scanned_secs: Option<u64>,
    ) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        let mut folder = folder.clone();
        folder.scan_state = scan_state.to_owned();
        folder.scan_checkpoint = checkpoint.map(str::to_owned);
        folder.last_scanned_secs = last_scanned_secs;
        upsert_folder_tx(&tx, &folder)?;
        for row in upserts {
            upsert_track_tx(&tx, row)?;
            if invalidated_source_ids.contains(&row.source_id) {
                clear_track_derived_tx(&tx, &row.source_id)?;
            }
            sync_collection_fts_for_source_tx(&tx, &row.source_id)?;
        }
        for source_id in removed_source_ids {
            delete_track_tx(&tx, source_id)?;
        }
        for source_id in jobs_to_remove {
            tx.execute(
                "DELETE FROM analysis_jobs WHERE source_id = ?1",
                params![source_id],
            )
            .map_err(|error| error.to_string())?;
        }
        for job in jobs_to_add {
            upsert_analysis_job_tx(&tx, job)?;
        }
        if let Some(checkpoint) = checkpoint {
            tx.execute(
                "INSERT INTO scan_jobs(folder_id, checkpoint, updated_at_secs)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(folder_id) DO UPDATE SET
                   checkpoint = excluded.checkpoint,
                   updated_at_secs = excluded.updated_at_secs",
                params![folder.id, checkpoint, now_secs() as i64],
            )
            .map_err(|error| error.to_string())?;
        } else if scan_state == "idle" {
            tx.execute(
                "DELETE FROM scan_jobs WHERE folder_id = ?1",
                params![folder.id],
            )
            .map_err(|error| error.to_string())?;
        }
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn update_track_metadata_batch(&self, rows: &[TrackRow]) -> Result<(), String> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        for row in rows {
            // Metadata probes only update existing collection rows. Avoid re-inserting a track
            // that may have been removed concurrently while the batch was being persisted.
            let updated = tx
                .execute(
                    "UPDATE tracks
                     SET title = ?2, artist = ?3, album = ?4, album_artist = ?5, genre = ?6,
                         year = ?7, track_number = ?8, disc_number = ?9,
                         duration_secs = CASE WHEN analysis_state = 'done' THEN duration_secs ELSE ?10 END,
                         container_format = ?11, bitrate_kbps = ?12, sample_rate_hz = ?13,
                         bit_depth = ?14, channels = ?15, metadata_probed = ?16
                     WHERE source_id = ?1",
                    params![
                        row.source_id,
                        row.title,
                        row.artist,
                        row.album,
                        row.album_artist,
                        row.genre,
                        row.year.map(i64::from),
                        row.track_number.map(i64::from),
                        row.disc_number.map(i64::from),
                        row.duration_secs,
                        row.container_format,
                        row.bitrate_kbps.map(i64::from),
                        row.sample_rate_hz.map(i64::from),
                        row.bit_depth.map(i64::from),
                        row.channels.map(i64::from),
                        int_bool(row.metadata_probed),
                    ],
                )
                .map_err(|error| format!("update track metadata {}: {error}", row.source_id))?;
            if updated > 0 {
                sync_collection_fts_for_source_tx(&tx, &row.source_id)?;
            }
        }
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn update_track_analysis_state(
        &self,
        source_id: &str,
        state: &str,
        error: Option<&str>,
        analyzed_at_secs: Option<u64>,
    ) -> Result<(), String> {
        let conn = self.lock_writer();
        conn.execute(
            "UPDATE tracks
             SET analysis_state = ?2, analysis_error = ?3,
                 analyzed_at_secs = COALESCE(?4, analyzed_at_secs)
             WHERE source_id = ?1",
            params![
                source_id,
                state,
                error,
                analyzed_at_secs.map(|value| i64::try_from(value).unwrap_or(i64::MAX))
            ],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Persists a completed collection track analysis (row + FTS style tags + duration/state)
    /// atomically and clears its pending job.
    pub fn finish_collection_analysis(
        &self,
        source_id: &str,
        data: &TrackAnalysisData,
    ) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        let updated = tx
            .execute(
                "UPDATE tracks
                 SET analysis_state = 'done', analysis_error = NULL,
                     analyzed_at_secs = ?2,
                     duration_secs = CASE WHEN ?3 > 0 THEN ?3 ELSE duration_secs END
                 WHERE source_id = ?1",
                params![
                    source_id,
                    now_secs() as i64,
                    if data.duration_secs.is_finite() && data.duration_secs > 0.0 {
                        Some(data.duration_secs)
                    } else {
                        None
                    }
                ],
            )
            .map_err(|error| error.to_string())?;
        if updated > 0 {
            upsert_analysis_tx(&tx, "local", source_id, data, None)?;
            sync_collection_fts_for_source_tx(&tx, source_id)?;
        }
        tx.execute(
            "DELETE FROM analysis_jobs WHERE source_id = ?1",
            params![source_id],
        )
        .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn fail_collection_analysis(&self, source_id: &str, error: &str) -> Result<(), String> {
        let conn = self.lock_writer();
        conn.execute(
            "UPDATE tracks
             SET analysis_state = 'failed', analysis_error = ?2
             WHERE source_id = ?1",
            params![source_id, error],
        )
        .map_err(|error| error.to_string())?;
        conn.execute(
            "DELETE FROM analysis_jobs WHERE source_id = ?1",
            params![source_id],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn query_collection(
        &self,
        filter: &CollectionFilter,
    ) -> Result<CollectionQueryResult, String> {
        let conn = self.lock_reader();
        match collection_query_with_conn(&conn, None, filter, true) {
            Ok(result) => Ok(result),
            Err(error)
                if error.contains("fts") || error.contains("MATCH") || error.contains("syntax") =>
            {
                // FTS5 unavailable or rejected the query: deterministic LIKE fallback.
                collection_query_with_conn(&conn, None, filter, false)
            }
            Err(error) => Err(error),
        }
    }

    /// Returns bounded distinct tag options for the library filter controls.
    #[allow(clippy::type_complexity)]
    pub fn collection_filter_options(
        &self,
    ) -> Result<(Vec<String>, Vec<String>, Vec<String>, Vec<u16>), String> {
        let conn = self.lock_reader();
        let collect = |sql: &str| -> Result<Vec<String>, String> {
            let mut statement = conn.prepare(sql).map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|error| error.to_string())?;
            let mut values = Vec::new();
            for row in rows {
                values.push(row.map_err(|error| error.to_string())?);
            }
            Ok(values)
        };
        let artists = collect(
            "SELECT DISTINCT artist FROM tracks WHERE artist IS NOT NULL AND artist <> '' ORDER BY LOWER(artist) LIMIT 500",
        )?;
        let albums = collect(
            "SELECT DISTINCT album FROM tracks WHERE album IS NOT NULL AND album <> '' ORDER BY LOWER(album) LIMIT 500",
        )?;
        let genres = collect(
            "SELECT DISTINCT genre FROM tracks WHERE genre IS NOT NULL AND genre <> '' ORDER BY LOWER(genre) LIMIT 500",
        )?;
        let mut statement = conn
            .prepare("SELECT DISTINCT year FROM tracks WHERE year IS NOT NULL ORDER BY year ASC LIMIT 500")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|error| error.to_string())?;
        let mut years = Vec::new();
        for year in rows.flatten() {
            if let Ok(value) = u16::try_from(year) {
                years.push(value);
            }
        }
        Ok((artists, albums, genres, years))
    }

    // ------------------------------------------------------------------------------------
    // Metadata / analysis jobs / scans
    // ------------------------------------------------------------------------------------

    pub fn get_meta(&self, key: &str) -> Result<Option<String>, String> {
        let conn = self.lock_reader();
        conn.query_row(
            "SELECT value FROM meta WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())
    }

    #[allow(dead_code)]
    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self.lock_writer();
        conn.execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Switches the collection to on-demand analysis: clears queued jobs, resets non-done
    /// states to `unanalyzed`, and optionally performs the one-time SAF metadata reset.
    pub fn reset_collection_analysis_to_on_demand(
        &self,
        reset_saf_metadata: bool,
    ) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        tx.execute("DELETE FROM analysis_jobs", [])
            .map_err(|error| error.to_string())?;
        tx.execute(
            "UPDATE tracks
             SET analysis_state = 'unanalyzed', analysis_error = NULL
             WHERE analysis_state IN ('pending', 'analyzing', 'failed')",
            [],
        )
        .map_err(|error| error.to_string())?;
        if reset_saf_metadata {
            tx.execute(
                "UPDATE tracks
                 SET metadata_probed = 0
                 WHERE location_kind = 'tree' AND analysis_state <> 'done'",
                [],
            )
            .map_err(|error| error.to_string())?;
            tx.execute(
                "INSERT INTO meta(key, value) VALUES ('saf_metadata_reset_v1', '1')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [],
            )
            .map_err(|error| error.to_string())?;
        }
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn upsert_analysis_job(&self, job: &AnalysisJobRow) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        upsert_analysis_job_tx(&tx, job)?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn remove_analysis_job(&self, source_id: &str) -> Result<(), String> {
        let conn = self.lock_writer();
        conn.execute(
            "DELETE FROM analysis_jobs WHERE source_id = ?1",
            params![source_id],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn bump_analysis_job_attempts(&self, source_id: &str) -> Result<u32, String> {
        let conn = self.lock_writer();
        conn.execute(
            "UPDATE analysis_jobs SET attempts = attempts + 1 WHERE source_id = ?1",
            params![source_id],
        )
        .map_err(|error| error.to_string())?;
        let attempts: Option<i64> = conn
            .query_row(
                "SELECT attempts FROM analysis_jobs WHERE source_id = ?1",
                params![source_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        Ok(attempts
            .map(|value| u32::try_from(value).unwrap_or(u32::MAX))
            .unwrap_or(0))
    }

    #[allow(dead_code)]
    pub fn load_analysis_jobs(&self) -> Result<Vec<AnalysisJobRow>, String> {
        let conn = self.lock_reader();
        let mut statement = conn
            .prepare(
                "SELECT source_id, priority, force, attempts, enqueued_at_secs
                 FROM analysis_jobs
                 ORDER BY priority DESC, enqueued_at_secs ASC, source_id ASC",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok(AnalysisJobRow {
                    source_id: row.get(0)?,
                    priority: row.get(1)?,
                    force: row.get::<_, i64>(2)? != 0,
                    attempts: u32::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                    enqueued_at_secs: u64_from_i64(row.get::<_, i64>(4)?),
                })
            })
            .map_err(|error| error.to_string())?;
        let mut jobs = Vec::new();
        for row in rows {
            jobs.push(row.map_err(|error| error.to_string())?);
        }
        Ok(jobs)
    }

    // ------------------------------------------------------------------------------------
    // Analyses / waveforms / inference cache
    // ------------------------------------------------------------------------------------

    pub fn store_analysis(
        &self,
        provider: &str,
        source_id: &str,
        data: &TrackAnalysisData,
        fingerprint: Option<&str>,
    ) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        upsert_analysis_tx(&tx, provider, source_id, data, fingerprint)?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn load_analysis(
        &self,
        provider: &str,
        source_id: &str,
        expected_file_size: Option<u64>,
    ) -> Result<Option<TrackAnalysisData>, String> {
        let conn = self.lock_reader();
        let row: Option<(i64, String, String)> = conn
            .query_row(
                "SELECT file_size, models_version, data_json
                 FROM analyses WHERE provider = ?1 AND source_id = ?2",
                params![provider, source_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        let Some((file_size, models_version, data_json)) = row else {
            return Ok(None);
        };
        if data_json.len() > 8 * 1024 * 1024 {
            return Ok(None);
        }
        let Ok(data) = serde_json::from_str::<TrackAnalysisData>(&data_json) else {
            return Ok(None);
        };
        let stored_size = u64_from_i64(file_size);
        if data.version != ANALYSIS_VERSION
            || stored_size != data.file_size
            || models_version.trim().is_empty()
            || data.models_version != models_version
            || expected_file_size.is_some_and(|expected| expected != stored_size)
        {
            return Ok(None);
        }
        Ok(Some(data))
    }

    pub fn store_waveform(
        &self,
        provider: &str,
        source_id: &str,
        file_size: u64,
        peaks: &[f32],
        duration_secs: f64,
    ) -> Result<(), String> {
        let blob = encode_waveform_blob(peaks, duration_secs)?;
        let bins = peaks.len();
        let duration_ms = (duration_secs * 1000.0).round().clamp(0.0, u32::MAX as f64) as u32;
        let conn = self.lock_writer();
        conn.execute(
            "INSERT INTO waveforms(provider, source_id, file_size, waveform_version, bins,
                                   duration_ms, peaks, updated_at_secs)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(provider, source_id) DO UPDATE SET
               file_size = excluded.file_size,
               waveform_version = excluded.waveform_version,
               bins = excluded.bins,
               duration_ms = excluded.duration_ms,
               peaks = excluded.peaks,
               updated_at_secs = excluded.updated_at_secs",
            params![
                provider,
                source_id,
                i64::try_from(file_size).unwrap_or(i64::MAX),
                i64::from(WAVEFORM_BLOB_VERSION),
                bins as i64,
                i64::from(duration_ms),
                blob,
                now_secs() as i64
            ],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn load_waveform(
        &self,
        provider: &str,
        source_id: &str,
        expected_file_size: u64,
    ) -> Result<Option<DecodedWaveform>, String> {
        let conn = self.lock_reader();
        let row: Option<(i64, i64, Vec<u8>)> = conn
            .query_row(
                "SELECT file_size, waveform_version, peaks
                 FROM waveforms WHERE provider = ?1 AND source_id = ?2",
                params![provider, source_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        let Some((file_size, version, blob)) = row else {
            return Ok(None);
        };
        if u64_from_i64(file_size) != expected_file_size
            || version != i64::from(WAVEFORM_BLOB_VERSION)
        {
            return Ok(None);
        }
        Ok(decode_waveform_blob(&blob, expected_file_size))
    }

    pub fn waveform_available(&self, provider: &str, source_id: &str, file_size: u64) -> bool {
        let conn = self.lock_reader();
        conn.query_row(
            "SELECT 1 FROM waveforms
             WHERE provider = ?1 AND source_id = ?2 AND file_size = ?3
               AND waveform_version = ?4",
            params![
                provider,
                source_id,
                i64::try_from(file_size).unwrap_or(i64::MAX),
                i64::from(WAVEFORM_BLOB_VERSION)
            ],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
    }

    pub fn get_inference_cache(
        &self,
        fingerprint: &str,
        stage: &str,
        model_version: &str,
        params_hash: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        let blob: Option<Vec<u8>> = tx
            .query_row(
                "SELECT output_blob FROM inference_cache
                 WHERE fingerprint = ?1 AND stage = ?2 AND model_version = ?3
                   AND params_hash = ?4",
                params![fingerprint, stage, model_version, params_hash],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        if blob.is_some() {
            tx.execute(
                "UPDATE inference_cache SET last_used_secs = ?5
                 WHERE fingerprint = ?1 AND stage = ?2 AND model_version = ?3
                   AND params_hash = ?4",
                params![
                    fingerprint,
                    stage,
                    model_version,
                    params_hash,
                    now_secs() as i64
                ],
            )
            .map_err(|error| error.to_string())?;
        }
        tx.commit().map_err(|error| error.to_string())?;
        Ok(blob)
    }

    pub fn put_inference_cache(
        &self,
        fingerprint: &str,
        stage: &str,
        model_version: &str,
        params_hash: &str,
        output_blob: &[u8],
    ) -> Result<(), String> {
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        let now = now_secs() as i64;
        tx.execute(
            "INSERT INTO inference_cache(fingerprint, stage, model_version, params_hash,
                                         output_blob, size_bytes, created_at_secs, last_used_secs)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
             ON CONFLICT(fingerprint, stage, model_version, params_hash) DO UPDATE SET
               output_blob = excluded.output_blob,
               size_bytes = excluded.size_bytes,
               last_used_secs = excluded.last_used_secs",
            params![
                fingerprint,
                stage,
                model_version,
                params_hash,
                output_blob,
                output_blob.len() as i64,
                now
            ],
        )
        .map_err(|error| error.to_string())?;
        prune_inference_cache_tx(&tx, MAX_INFERENCE_CACHE_BYTES)?;
        tx.commit().map_err(|error| error.to_string())
    }

    // ------------------------------------------------------------------------------------
    // Legacy import
    // ------------------------------------------------------------------------------------

    /// Imports legacy JSON files and app-managed sidecars once, transactionally, and records
    /// the `legacy_imported_v1` marker. Legacy files remain untouched as backups.
    pub fn import_legacy_files(&self, paths: &LegacyImportPaths) -> Result<bool, String> {
        {
            let conn = self.lock_reader();
            let marker: Option<String> = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'legacy_imported_v1'",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|error| error.to_string())?;
            if marker.as_deref() == Some("1") {
                return Ok(false);
            }
        }
        let mut folders = Vec::new();
        let mut tracks = Vec::new();
        let mut collection_analyses = Vec::new();
        if let Some(collection) =
            read_legacy_collection(&paths.app_data_dir.join("collection.json"))
        {
            folders = collection.folders;
            tracks = collection.tracks;
            collection_analyses = collection.analyses;
        }
        let history = read_legacy_history(&paths.app_data_dir.join("history.json"));
        let likes = read_legacy_likes(&paths.app_data_dir.join("likes.json"));
        let notifications =
            read_legacy_notifications(&paths.app_data_dir.join("notifications.json"));
        let sidecar_analyses = paths
            .analysis_dir
            .as_deref()
            .map(read_legacy_analysis_sidecars)
            .unwrap_or_default();
        let waveform_rows = paths
            .cache_audio_dir
            .as_deref()
            .map(scan_legacy_waveform_sidecars)
            .unwrap_or_default();

        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        for folder in &folders {
            upsert_folder_tx(&tx, folder)?;
        }
        for track in &tracks {
            upsert_track_tx(&tx, track)?;
            sync_collection_fts_for_source_tx(&tx, &track.source_id)?;
        }
        for (provider, source_id, data) in collection_analyses.iter().chain(sidecar_analyses.iter())
        {
            upsert_analysis_tx(&tx, provider, source_id, data, None)?;
        }
        if !history.is_empty() {
            replace_history_tx(&tx, &history)?;
        }
        if !likes.is_empty() {
            replace_likes_tx(&tx, &likes)?;
        }
        if !notifications.is_empty() {
            replace_notifications_tx(&tx, &notifications)?;
        }
        for row in &waveform_rows {
            tx.execute(
                "INSERT INTO waveforms(provider, source_id, file_size, waveform_version, bins,
                                       duration_ms, peaks, updated_at_secs)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(provider, source_id) DO UPDATE SET
                   file_size = excluded.file_size,
                   waveform_version = excluded.waveform_version,
                   bins = excluded.bins,
                   duration_ms = excluded.duration_ms,
                   peaks = excluded.peaks,
                   updated_at_secs = excluded.updated_at_secs",
                params![
                    row.provider,
                    row.source_id,
                    row.file_size as i64,
                    i64::from(WAVEFORM_BLOB_VERSION),
                    row.bins as i64,
                    row.duration_ms as i64,
                    row.blob,
                    now_secs() as i64
                ],
            )
            .map_err(|error| error.to_string())?;
        }
        tx.execute(
            "INSERT INTO meta(key, value) VALUES ('legacy_imported_v1', '1')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [],
        )
        .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())?;
        // Only remove app-managed legacy waveform sidecars after a successful import.
        if let Some(cache_audio_dir) = paths.cache_audio_dir.as_deref() {
            remove_imported_waveform_sidecars(cache_audio_dir);
        }
        Ok(true)
    }

    // ------------------------------------------------------------------------------------
    // Storage stats / cache clearing / export / import
    // ------------------------------------------------------------------------------------

    pub fn storage_stats(&self, paths: &StoragePaths) -> Result<StorageStats, String> {
        let conn = self.lock_reader();
        let mut stats = StorageStats::default();
        let db_path = if paths.database_path.as_os_str().is_empty() {
            self.path.clone()
        } else {
            paths.database_path.clone()
        };
        stats.database_bytes = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        let wal_path = PathBuf::from(format!("{}-wal", db_path.display()));
        stats.wal_bytes = fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
        stats.audio_cache_bytes = directory_size(&paths.audio_dir, 2);
        stats.thumbnail_bytes = directory_size(&paths.thumbnail_dir, 2);
        stats.lyrics_bytes = directory_size(&paths.lyrics_dir, 2);
        stats.models_bytes = directory_size(&paths.models_dir, 2);
        stats.legacy_sidecars_bytes = directory_size(&paths.analysis_dir, 2);
        let analyses_bytes: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(data_json)), 0) FROM analyses",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let waveform_bytes: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(peaks)), 0) FROM waveforms",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let inference_bytes: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(size_bytes), 0) FROM inference_cache",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        stats.analyses_bytes = u64_from_i64(analyses_bytes);
        stats.waveforms_bytes = u64_from_i64(waveform_bytes);
        stats.inference_cache_bytes = u64_from_i64(inference_bytes);
        stats.total_bytes = stats
            .database_bytes
            .saturating_add(stats.wal_bytes)
            .saturating_add(stats.audio_cache_bytes)
            .saturating_add(stats.thumbnail_bytes)
            .saturating_add(stats.lyrics_bytes)
            .saturating_add(stats.models_bytes)
            .saturating_add(stats.analyses_bytes)
            .saturating_add(stats.waveforms_bytes)
            .saturating_add(stats.inference_cache_bytes)
            .saturating_add(stats.legacy_sidecars_bytes);
        Ok(stats)
    }

    /// Clears one derived cache scope. Local music folders and user files are never touched;
    /// only app-managed cache directories and DB-derived rows are modified.
    pub fn clear_cache(&self, scope: &str, paths: &StoragePaths) -> Result<(), String> {
        let scope = scope.trim().to_ascii_lowercase();
        let valid = matches!(
            scope.as_str(),
            "audio"
                | "thumbnails"
                | "lyrics"
                | "models"
                | "analyses"
                | "waveforms"
                | "inference_cache"
                | "all_derived"
        );
        if !valid {
            return Err(format!("unknown cache scope: {scope}"));
        }
        let all = scope == "all_derived";
        if all || scope == "audio" {
            remove_directory_files(&paths.audio_dir);
            let conn = self.lock_writer();
            conn.execute(
                "UPDATE history SET cached = 0, origin = NULL WHERE provider <> 'local'",
                [],
            )
            .map_err(|error| error.to_string())?;
        }
        if all || scope == "thumbnails" {
            remove_directory_files(&paths.thumbnail_dir);
        }
        if all || scope == "lyrics" {
            remove_directory_files(&paths.lyrics_dir);
        }
        if all || scope == "models" {
            remove_directory_files(&paths.models_dir);
        }
        if all || scope == "analyses" {
            let mut conn = self.lock_writer();
            let tx = conn.transaction().map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM analyses", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM analysis_fts", [])
                .map_err(|error| error.to_string())?;
            tx.execute(
                "UPDATE tracks
                 SET analysis_state = 'unanalyzed', analysis_error = NULL, analyzed_at_secs = NULL",
                [],
            )
            .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM analysis_jobs", [])
                .map_err(|error| error.to_string())?;
            reindex_collection_fts_tx(&tx)?;
            tx.commit().map_err(|error| error.to_string())?;
            let _ =
                remove_matching_files(&paths.analysis_dir, |name| name.ends_with(".analysis.v1"));
        }
        if all || scope == "waveforms" {
            let conn = self.lock_writer();
            conn.execute("DELETE FROM waveforms", [])
                .map_err(|error| error.to_string())?;
            let _ = remove_matching_files(&paths.audio_dir, |name| name.contains(".waveform"));
        }
        if all || scope == "inference_cache" {
            let conn = self.lock_writer();
            conn.execute("DELETE FROM inference_cache", [])
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub fn export_library(
        &self,
        include_paths: bool,
        app_version: &str,
    ) -> Result<LibraryExportV1, String> {
        let conn = self.lock_reader();
        let folders = conn
            .prepare(
                "SELECT id, path, name, added_at_secs, last_scanned_secs, scan_state,
                        scan_checkpoint, location_kind, tree_uri, available
                 FROM folders ORDER BY added_at_secs ASC, id ASC LIMIT ?1",
            )
            .map_err(|error| error.to_string())?
            .query_map(params![MAX_EXPORT_ROWS as i64], |row| {
                Ok(ExportFolder {
                    id: row.get(0)?,
                    path: include_paths.then(|| row.get::<_, String>(1)).transpose()?,
                    name: row.get(2)?,
                    added_at_secs: u64_from_i64(row.get::<_, i64>(3)?),
                    last_scanned_secs: row.get::<_, Option<i64>>(4)?.map(u64_from_i64),
                    scan_state: row.get(5).unwrap_or_else(|_| "idle".to_owned()),
                    location_kind: row.get(7).unwrap_or_else(|_| default_location_kind()),
                    tree_uri: if include_paths { row.get(8)? } else { None },
                    available: row.get::<_, i64>(9)? != 0,
                })
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        let tracks = conn
            .prepare(
                "SELECT source_id, folder_id, path, file_name, title, artist, album,
                        album_artist, genre, year, track_number, disc_number, container_format,
                        duration_secs, file_size, modified_secs, added_at_secs, analysis_state,
                        analysis_error, analyzed_at_secs, location_kind, tree_uri, document_id,
                        available, metadata_probed, bitrate_kbps, sample_rate_hz, bit_depth,
                        channels
                 FROM tracks ORDER BY folder_id ASC, path ASC, source_id ASC LIMIT ?1",
            )
            .map_err(|error| error.to_string())?
            .query_map(params![MAX_EXPORT_ROWS as i64], |row| {
                let track = track_row_from_row(row)?;
                Ok(ExportTrack {
                    source_id: track.source_id,
                    folder_id: track.folder_id,
                    path: include_paths.then_some(track.path),
                    file_name: include_paths.then_some(track.file_name),
                    title: track.title,
                    artist: track.artist,
                    album: track.album,
                    album_artist: track.album_artist,
                    genre: track.genre,
                    year: track.year,
                    track_number: track.track_number,
                    disc_number: track.disc_number,
                    container_format: track.container_format,
                    bitrate_kbps: track.bitrate_kbps,
                    sample_rate_hz: track.sample_rate_hz,
                    bit_depth: track.bit_depth,
                    channels: track.channels,
                    duration_secs: track.duration_secs,
                    file_size: track.file_size,
                    modified_secs: track.modified_secs,
                    added_at_secs: track.added_at_secs,
                    analysis_state: track.analysis_state,
                    analyzed_at_secs: track.analyzed_at_secs,
                    location_kind: track.location_kind,
                    tree_uri: if include_paths { track.tree_uri } else { None },
                    document_id: if include_paths {
                        track.document_id
                    } else {
                        None
                    },
                    available: track.available,
                })
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        let analyses = conn
            .prepare(
                "SELECT provider, source_id, file_size, models_version, fingerprint,
                        duration_secs, bpm, key_camelot, musical_key, confidence, source,
                        style_tags, data_json, updated_at_secs
                 FROM analyses ORDER BY provider ASC, source_id ASC LIMIT ?1",
            )
            .map_err(|error| error.to_string())?
            .query_map(params![MAX_EXPORT_ROWS as i64], |row| {
                let data_json: String = row.get(12)?;
                let data =
                    serde_json::from_str::<serde_json::Value>(&data_json).map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })?;
                let style_tags: String = row.get::<_, String>(11).unwrap_or_default();
                Ok(ExportAnalysis {
                    provider: row.get(0)?,
                    source_id: row.get(1)?,
                    file_size: u64_from_i64(row.get(2)?),
                    models_version: row.get(3)?,
                    fingerprint: row.get(4)?,
                    duration_secs: row.get(5)?,
                    bpm: row.get(6)?,
                    key_camelot: row.get(7)?,
                    musical_key: row.get(8)?,
                    confidence: row.get::<_, f64>(9).unwrap_or(0.0) as f32,
                    source: row.get(10).unwrap_or_default(),
                    style_tags: split_style_tags(&style_tags),
                    data,
                    updated_at_secs: u64_from_i64(row.get(13)?),
                })
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        drop(conn);
        let history = self.load_history()?;
        let likes_map = self.load_likes()?;
        let mut likes = Vec::new();
        for (key, participants) in likes_map {
            let Some((provider, source_id)) = key.split_once(':') else {
                continue;
            };
            for participant in participants {
                likes.push(ExportLike {
                    provider: provider.to_owned(),
                    source_id: source_id.to_owned(),
                    participant,
                });
            }
        }
        let notifications = self.load_notifications()?;
        Ok(LibraryExportV1 {
            format_version: 1,
            exported_at_secs: now_secs(),
            app_version: app_version.to_owned(),
            include_paths,
            collection: ExportCollection { folders, tracks },
            analyses,
            history,
            likes,
            notifications,
        })
    }

    pub fn import_library(
        &self,
        payload: &LibraryExportV1,
        mode: &str,
    ) -> Result<ImportSummary, String> {
        let mode = mode.trim().to_ascii_lowercase();
        if mode != "merge" && mode != "replace" {
            return Err("import mode must be 'merge' or 'replace'".to_owned());
        }
        if payload.format_version != 1 {
            return Err("unsupported library export version".to_owned());
        }
        validate_export(payload)?;
        let mut conn = self.lock_writer();
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        if mode == "replace" {
            tx.execute("DELETE FROM collection_fts", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM analysis_fts", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM tracks", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM folders", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM analyses", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM history_fts", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM history", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM likes", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM notifications", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM notifications_fts", [])
                .map_err(|error| error.to_string())?;
            tx.execute("DELETE FROM analysis_jobs", [])
                .map_err(|error| error.to_string())?;
        }
        let mut summary = ImportSummary {
            mode: mode.clone(),
            ..ImportSummary::default()
        };
        let mut folder_id_map: HashMap<String, String> = HashMap::new();
        for folder in &payload.collection.folders {
            let revalidated_path = if payload.include_paths {
                folder.path.clone()
            } else {
                None
            };
            let path_exists = revalidated_path
                .as_deref()
                .is_some_and(|path| !path.trim().is_empty() && Path::new(path).is_dir());
            let stored_path = if path_exists {
                folder.path.clone().unwrap_or_default()
            } else {
                format!("imported://{}", folder.id)
            };
            let target_id: String = {
                // Reuse an existing folder with the same canonical path when merging.
                let existing = if path_exists && mode == "merge" {
                    tx.query_row(
                        "SELECT id FROM folders WHERE path = ?1",
                        params![stored_path],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()
                    .map_err(|error| error.to_string())?
                } else {
                    None
                };
                existing.unwrap_or_else(|| folder.id.clone())
            };
            folder_id_map.insert(folder.id.clone(), target_id.clone());
            let available = if payload.include_paths {
                path_exists
            } else {
                folder.available
            };
            let row = FolderRow {
                id: target_id,
                path: stored_path,
                name: folder.name.clone(),
                added_at_secs: folder.added_at_secs,
                last_scanned_secs: folder.last_scanned_secs,
                scan_state: "idle".to_owned(),
                scan_checkpoint: None,
                location_kind: folder.location_kind.clone(),
                tree_uri: if payload.include_paths {
                    folder.tree_uri.clone()
                } else {
                    None
                },
                available,
            };
            upsert_folder_tx(&tx, &row)?;
            summary.folders += 1;
        }
        for track in &payload.collection.tracks {
            let folder_id = folder_id_map
                .get(&track.folder_id)
                .cloned()
                .unwrap_or_else(|| track.folder_id.clone());
            if !folder_id_map.values().any(|value| value == &folder_id) {
                // Imported track references a folder not present in this export.
                upsert_folder_tx(
                    &tx,
                    &FolderRow {
                        id: folder_id.clone(),
                        path: format!("imported://{folder_id}"),
                        name: "Imported folder".to_owned(),
                        added_at_secs: track.added_at_secs,
                        last_scanned_secs: None,
                        scan_state: "idle".to_owned(),
                        scan_checkpoint: None,
                        location_kind: default_location_kind(),
                        tree_uri: None,
                        available: false,
                    },
                )?;
            }
            let (path, file_name, available) = if payload.include_paths {
                (
                    track.path.clone().unwrap_or_default(),
                    track
                        .file_name
                        .clone()
                        .unwrap_or_else(|| track.title.clone()),
                    track
                        .path
                        .as_deref()
                        .is_some_and(|path| !path.trim().is_empty() && Path::new(path).is_file()),
                )
            } else {
                (
                    String::new(),
                    track.title.clone(),
                    track.available && track.location_kind == "tree",
                )
            };
            let row = TrackRow {
                source_id: track.source_id.clone(),
                folder_id,
                path,
                file_name,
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
                analysis_error: None,
                analyzed_at_secs: track.analyzed_at_secs,
                location_kind: track.location_kind.clone(),
                tree_uri: if payload.include_paths {
                    track.tree_uri.clone()
                } else {
                    None
                },
                document_id: if payload.include_paths {
                    track.document_id.clone()
                } else {
                    None
                },
                available,
                metadata_probed: true,
            };
            upsert_track_tx(&tx, &row)?;
            sync_collection_fts_for_source_tx(&tx, &row.source_id)?;
            summary.tracks += 1;
        }
        for analysis in &payload.analyses {
            let Ok(data) = serde_json::from_value::<TrackAnalysisData>(analysis.data.clone())
            else {
                return Err(format!(
                    "invalid analysis data for {}:{}",
                    analysis.provider, analysis.source_id
                ));
            };
            if data.version != ANALYSIS_VERSION
                || data.file_size != analysis.file_size
                || analysis.models_version.trim().is_empty()
                || data.models_version != analysis.models_version
                || data.file_size != analysis.file_size
            {
                return Err(format!(
                    "invalid analysis metadata for {}:{}",
                    analysis.provider, analysis.source_id
                ));
            }
            upsert_analysis_tx_with_fingerprint(
                &tx,
                &analysis.provider,
                &analysis.source_id,
                &data,
                analysis.fingerprint.as_deref(),
            )?;
            summary.analyses += 1;
        }
        for entry in &payload.history {
            insert_history_row_tx(&tx, entry)?;
            summary.history += 1;
        }
        trim_history_tx(&tx)?;
        let mut imported_likes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for like in &payload.likes {
            imported_likes
                .entry(format!("{}:{}", like.provider, like.source_id))
                .or_default()
                .push(like.participant.clone());
        }
        for (key, participants) in imported_likes {
            let Some((provider, source_id)) = key.split_once(':') else {
                continue;
            };
            for participant in participants {
                tx.execute(
                    "INSERT OR IGNORE INTO likes(provider, source_id, participant, created_at_secs)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![provider, source_id, participant, now_secs() as i64],
                )
                .map_err(|error| error.to_string())?;
                summary.likes += 1;
            }
        }
        for entry in &payload.notifications {
            tx.execute(
                "INSERT INTO notifications(id, event_id, category, kind, group_key, title, detail,
                                            tone, timestamp_secs, read, count, muted)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                   event_id = excluded.event_id, category = excluded.category,
                   kind = excluded.kind, group_key = excluded.group_key,
                   title = excluded.title, detail = excluded.detail, tone = excluded.tone,
                   timestamp_secs = excluded.timestamp_secs, read = excluded.read,
                   count = excluded.count, muted = excluded.muted",
                params![
                    entry.id,
                    entry.event_id as i64,
                    entry.category,
                    entry.kind,
                    entry.group_key,
                    entry.title,
                    entry.detail,
                    entry.tone,
                    entry.timestamp_secs as i64,
                    i64::from(entry.read),
                    entry.count as i64,
                    i64::from(entry.muted)
                ],
            )
            .map_err(|error| error.to_string())?;
            summary.notifications += 1;
        }
        trim_notifications_tx(&tx)?;
        trim_history_tx(&tx)?;
        reindex_fts_tx(&tx)?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok(summary)
    }
}

// ---------------------------------------------------------------------------------------------
// Export/import DTOs
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryExportV1 {
    pub format_version: u32,
    pub exported_at_secs: u64,
    pub app_version: String,
    pub include_paths: bool,
    pub collection: ExportCollection,
    pub analyses: Vec<ExportAnalysis>,
    pub history: Vec<HistoryDto>,
    pub likes: Vec<ExportLike>,
    pub notifications: Vec<NotificationDto>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ExportCollection {
    pub folders: Vec<ExportFolder>,
    pub tracks: Vec<ExportTrack>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportFolder {
    pub id: String,
    #[serde(default)]
    pub path: Option<String>,
    pub name: String,
    pub added_at_secs: u64,
    #[serde(default)]
    pub last_scanned_secs: Option<u64>,
    #[serde(default = "default_scan_state")]
    pub scan_state: String,
    #[serde(default = "default_location_kind")]
    pub location_kind: String,
    #[serde(default)]
    pub tree_uri: Option<String>,
    #[serde(default = "default_available")]
    pub available: bool,
}

fn default_scan_state() -> String {
    "idle".to_owned()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportTrack {
    pub source_id: String,
    pub folder_id: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    pub title: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_artist: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub year: Option<u16>,
    #[serde(default)]
    pub track_number: Option<u32>,
    #[serde(default)]
    pub disc_number: Option<u32>,
    #[serde(default)]
    pub container_format: Option<String>,
    #[serde(default)]
    pub bitrate_kbps: Option<u32>,
    #[serde(default)]
    pub sample_rate_hz: Option<u32>,
    #[serde(default)]
    pub bit_depth: Option<u8>,
    #[serde(default)]
    pub channels: Option<u8>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub file_size: u64,
    #[serde(default)]
    pub modified_secs: u64,
    #[serde(default)]
    pub added_at_secs: u64,
    #[serde(default = "default_pending_state")]
    pub analysis_state: String,
    #[serde(default)]
    pub analyzed_at_secs: Option<u64>,
    #[serde(default = "default_location_kind")]
    pub location_kind: String,
    #[serde(default)]
    pub tree_uri: Option<String>,
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default = "default_available")]
    pub available: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportAnalysis {
    pub provider: String,
    pub source_id: String,
    pub file_size: u64,
    pub models_version: String,
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub key_camelot: Option<String>,
    #[serde(default)]
    pub musical_key: Option<String>,
    #[serde(default = "default_scalar_f32")]
    pub confidence: f32,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub style_tags: Vec<String>,
    pub data: serde_json::Value,
    #[serde(default)]
    pub updated_at_secs: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportLike {
    pub provider: String,
    pub source_id: String,
    pub participant: String,
}

fn validate_export(payload: &LibraryExportV1) -> Result<(), String> {
    if payload.collection.folders.len() > MAX_EXPORT_ROWS
        || payload.collection.tracks.len() > MAX_EXPORT_ROWS
        || payload.analyses.len() > MAX_EXPORT_ROWS
        || payload.likes.len() > MAX_EXPORT_ROWS
    {
        return Err("library export exceeds bounded row limits".to_owned());
    }
    if payload.history.len() > MAX_HISTORY_ENTRIES * 4
        || payload.notifications.len() > MAX_NOTIFICATION_ENTRIES * 4
    {
        return Err("library export exceeds history/notification limits".to_owned());
    }
    let valid_text =
        |value: &str, max: usize| !value.contains('\0') && value.chars().count() <= max;
    for folder in &payload.collection.folders {
        if folder.id.trim().is_empty()
            || folder.id.chars().count() > 128
            || folder.name.trim().is_empty()
            || !valid_text(&folder.name, MAX_TITLE_CHARS)
            || folder
                .path
                .as_deref()
                .is_some_and(|path| path.chars().count() > 4096 || path.contains('\0'))
        {
            return Err("library export contains an invalid folder".to_owned());
        }
    }
    for track in &payload.collection.tracks {
        if track.source_id.trim().is_empty()
            || track.source_id.chars().count() > 256
            || track.folder_id.trim().is_empty()
            || track.title.trim().is_empty()
            || !valid_text(&track.title, MAX_TITLE_CHARS)
            || track
                .artist
                .as_deref()
                .is_some_and(|value| !valid_text(value, MAX_ARTIST_CHARS))
            || track
                .album
                .as_deref()
                .is_some_and(|value| !valid_text(value, MAX_ARTIST_CHARS))
            || track
                .album_artist
                .as_deref()
                .is_some_and(|value| !valid_text(value, MAX_ARTIST_CHARS))
            || track
                .genre
                .as_deref()
                .is_some_and(|value| !valid_text(value, MAX_GENRE_CHARS))
            || track
                .year
                .is_some_and(|year| !(1000..=2999).contains(&year))
            || track
                .duration_secs
                .is_some_and(|value| !value.is_finite() || value < 0.0)
            || track
                .bitrate_kbps
                .is_some_and(|value| value == 0 || value > 10_000)
            || track
                .sample_rate_hz
                .is_some_and(|value| value == 0 || value > 1_000_000)
            || track
                .bit_depth
                .is_some_and(|value| value == 0 || value > 64)
            || track.channels.is_some_and(|value| value == 0 || value > 32)
        {
            return Err("library export contains an invalid track".to_owned());
        }
    }
    for analysis in &payload.analyses {
        if analysis.provider.trim().is_empty()
            || analysis.source_id.trim().is_empty()
            || analysis.models_version.trim().is_empty()
            || analysis.file_size == 0
            || analysis.data.to_string().len() > 4 * 1024 * 1024
        {
            return Err("library export contains an invalid analysis".to_owned());
        }
    }
    for like in &payload.likes {
        if like.provider.trim().is_empty()
            || like.source_id.trim().is_empty()
            || like.participant.trim().is_empty()
        {
            return Err("library export contains an invalid like".to_owned());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Waveform BLOB codec (spec 022 FR-022)
// ---------------------------------------------------------------------------------------------

pub fn encode_waveform_blob(peaks: &[f32], duration_secs: f64) -> Result<Vec<u8>, String> {
    party_analysis::encode_waveform_blob(peaks, duration_secs)
}

#[allow(dead_code)]
pub fn decode_waveform_blob(blob: &[u8], expected_file_size: u64) -> Option<DecodedWaveform> {
    let _ = expected_file_size;
    let decoded = party_analysis::decode_waveform_blob(blob)?;
    Some(DecodedWaveform {
        peaks: decoded.peaks,
        duration_secs: decoded.duration_secs,
    })
}

/// SQLite-backed inference cache shared by the Master analysis lanes.
pub struct DbInferenceCache {
    db: Arc<PartyDb>,
}

impl DbInferenceCache {
    pub fn new(db: Arc<PartyDb>) -> Self {
        Self { db }
    }
}

impl party_analysis::InferenceCache for DbInferenceCache {
    fn get(&self, key: &party_analysis::InferenceCacheKey) -> Option<Vec<u8>> {
        self.db
            .get_inference_cache(
                &key.fingerprint,
                key.stage.as_str(),
                &key.model_version,
                &key.params_hash,
            )
            .ok()
            .flatten()
    }

    fn put(&self, key: &party_analysis::InferenceCacheKey, output: &[u8]) {
        let _ = self.db.put_inference_cache(
            &key.fingerprint,
            key.stage.as_str(),
            &key.model_version,
            &key.params_hash,
            output,
        );
    }
}

// ---------------------------------------------------------------------------------------------
// SQL schema and helpers
// ---------------------------------------------------------------------------------------------

fn configure_connection(conn: &Connection, writer: bool) -> Result<(), String> {
    conn.busy_timeout(Duration::from_millis(5000))
        .map_err(|error| format!("busy timeout: {error}"))?;
    let pragmas = if writer {
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA foreign_keys=ON;
         PRAGMA wal_autocheckpoint=1000;"
    } else {
        "PRAGMA foreign_keys=ON;
         PRAGMA query_only=ON;"
    };
    conn.execute_batch(pragmas)
        .map_err(|error| format!("configure database: {error}"))?;
    Ok(())
}

fn verify_integrity(conn: &Connection) -> Result<(), String> {
    let result: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|error| format!("quick_check: {error}"))?;
    if result.eq_ignore_ascii_case("ok") {
        Ok(())
    } else {
        Err(format!("integrity check failed: {result}"))
    }
}

fn run_migrations(conn: &Connection, existing_version: i64) -> Result<(), String> {
    if existing_version < 1 {
        migrate_v1(conn)?;
    }
    if existing_version < 2 {
        migrate_v2(conn)?;
    }
    Ok(())
}

fn migrate_v1(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("BEGIN IMMEDIATE;")
        .map_err(|error| error.to_string())?;
    let result = (|| -> Result<(), String> {
        conn.execute_batch(SCHEMA_V1)
            .map_err(|error| error.to_string())?;
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations(version, applied_at_secs) VALUES (?1, ?2)",
            params![1, now_secs() as i64],
        )
        .map_err(|error| error.to_string())?;
        conn.execute_batch("PRAGMA user_version = 1;")
            .map_err(|error| error.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT;")
                .map_err(|error| error.to_string())?;
            Ok(())
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(format!("database migration v1 failed: {error}"))
        }
    }
}

fn migrate_v2(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("BEGIN IMMEDIATE;")
        .map_err(|error| error.to_string())?;
    let result = (|| -> Result<(), String> {
        for column in ["bitrate_kbps", "sample_rate_hz", "bit_depth", "channels"] {
            if !column_exists(conn, "tracks", column)? {
                conn.execute_batch(&format!(
                    "ALTER TABLE tracks ADD COLUMN {column} INTEGER DEFAULT NULL;"
                ))
                .map_err(|error| error.to_string())?;
            }
        }
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations(version, applied_at_secs) VALUES (?1, ?2)",
            params![2, now_secs() as i64],
        )
        .map_err(|error| error.to_string())?;
        conn.execute_batch("PRAGMA user_version = 2;")
            .map_err(|error| error.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT;")
                .map_err(|error| error.to_string())?;
            Ok(())
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(format!("database migration v2 failed: {error}"))
        }
    }
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool, String> {
    let mut statement = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|error| error.to_string())?;
    for row in rows {
        if row.map_err(|error| error.to_string())? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

const SCHEMA_V1: &str = r#"
CREATE TABLE IF NOT EXISTS schema_migrations(
    version INTEGER PRIMARY KEY,
    applied_at_secs INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS meta(
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS folders(
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    added_at_secs INTEGER NOT NULL,
    last_scanned_secs INTEGER,
    scan_state TEXT NOT NULL DEFAULT 'idle',
    scan_checkpoint TEXT,
    location_kind TEXT NOT NULL DEFAULT 'path',
    tree_uri TEXT,
    available INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS tracks(
    source_id TEXT PRIMARY KEY,
    folder_id TEXT NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    file_name TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT,
    album TEXT,
    album_artist TEXT,
    genre TEXT,
    year INTEGER,
    track_number INTEGER,
    disc_number INTEGER,
    container_format TEXT,
    duration_secs REAL,
    file_size INTEGER NOT NULL,
    modified_secs INTEGER NOT NULL,
    added_at_secs INTEGER NOT NULL,
    analysis_state TEXT NOT NULL DEFAULT 'pending',
    analysis_error TEXT,
    analyzed_at_secs INTEGER,
    location_kind TEXT NOT NULL DEFAULT 'path',
    tree_uri TEXT,
    document_id TEXT,
    available INTEGER NOT NULL DEFAULT 1,
    metadata_probed INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS idx_tracks_folder ON tracks(folder_id);
CREATE INDEX IF NOT EXISTS idx_tracks_artist ON tracks(artist);
CREATE INDEX IF NOT EXISTS idx_tracks_album ON tracks(album);
CREATE INDEX IF NOT EXISTS idx_tracks_genre ON tracks(genre);
CREATE INDEX IF NOT EXISTS idx_tracks_year ON tracks(year);
CREATE INDEX IF NOT EXISTS idx_tracks_analysis_state ON tracks(analysis_state);

CREATE TABLE IF NOT EXISTS history(
    id TEXT PRIMARY KEY,
    played_at_secs INTEGER NOT NULL,
    playback_id TEXT NOT NULL,
    round INTEGER NOT NULL,
    participant TEXT NOT NULL,
    display_name TEXT,
    title TEXT NOT NULL,
    provider TEXT NOT NULL,
    source_id TEXT NOT NULL,
    artist TEXT,
    cached INTEGER NOT NULL DEFAULT 0,
    outcome TEXT NOT NULL DEFAULT 'completed',
    liked INTEGER NOT NULL DEFAULT 0,
    like_count INTEGER NOT NULL DEFAULT 0,
    skip_yes INTEGER,
    skip_no INTEGER,
    skip_eligible INTEGER,
    origin TEXT
);
CREATE INDEX IF NOT EXISTS idx_history_played_at ON history(played_at_secs DESC);
CREATE INDEX IF NOT EXISTS idx_history_track ON history(provider, source_id);

CREATE TABLE IF NOT EXISTS likes(
    provider TEXT NOT NULL,
    source_id TEXT NOT NULL,
    participant TEXT NOT NULL,
    created_at_secs INTEGER NOT NULL,
    PRIMARY KEY(provider, source_id, participant)
);

CREATE TABLE IF NOT EXISTS notifications(
    id TEXT PRIMARY KEY,
    event_id INTEGER NOT NULL,
    category TEXT NOT NULL,
    kind TEXT NOT NULL,
    group_key TEXT NOT NULL,
    title TEXT NOT NULL,
    detail TEXT NOT NULL,
    tone TEXT NOT NULL,
    timestamp_secs INTEGER NOT NULL,
    read INTEGER NOT NULL DEFAULT 0,
    count INTEGER NOT NULL DEFAULT 1,
    muted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_notifications_timestamp ON notifications(timestamp_secs DESC);

CREATE TABLE IF NOT EXISTS analyses(
    provider TEXT NOT NULL,
    source_id TEXT NOT NULL,
    file_size INTEGER NOT NULL,
    models_version TEXT NOT NULL,
    fingerprint TEXT,
    duration_secs REAL,
    bpm REAL,
    key_camelot TEXT,
    musical_key TEXT,
    confidence REAL NOT NULL DEFAULT 0,
    source TEXT,
    style_tags TEXT NOT NULL DEFAULT '',
    data_json TEXT NOT NULL,
    updated_at_secs INTEGER NOT NULL,
    PRIMARY KEY(provider, source_id)
);

CREATE TABLE IF NOT EXISTS waveforms(
    provider TEXT NOT NULL,
    source_id TEXT NOT NULL,
    file_size INTEGER NOT NULL,
    waveform_version INTEGER NOT NULL,
    bins INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    peaks BLOB NOT NULL,
    updated_at_secs INTEGER NOT NULL,
    PRIMARY KEY(provider, source_id)
);

CREATE TABLE IF NOT EXISTS inference_cache(
    fingerprint TEXT NOT NULL,
    stage TEXT NOT NULL,
    model_version TEXT NOT NULL,
    params_hash TEXT NOT NULL,
    output_blob BLOB NOT NULL,
    size_bytes INTEGER NOT NULL,
    created_at_secs INTEGER NOT NULL,
    last_used_secs INTEGER NOT NULL,
    PRIMARY KEY(fingerprint, stage, model_version, params_hash)
);
CREATE INDEX IF NOT EXISTS idx_inference_lru ON inference_cache(last_used_secs);

CREATE TABLE IF NOT EXISTS analysis_jobs(
    source_id TEXT PRIMARY KEY,
    priority INTEGER NOT NULL,
    force INTEGER NOT NULL DEFAULT 0,
    attempts INTEGER NOT NULL DEFAULT 0,
    enqueued_at_secs INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS scan_jobs(
    folder_id TEXT PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
    checkpoint TEXT,
    updated_at_secs INTEGER NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS collection_fts USING fts5(
    source_id UNINDEXED,
    title,
    artist,
    album,
    album_artist,
    genre,
    year,
    file_name,
    folder_name,
    style_tags,
    tokenize='unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE IF NOT EXISTS history_fts USING fts5(
    id UNINDEXED,
    title,
    artist,
    display_name,
    outcome,
    tokenize='unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE IF NOT EXISTS notifications_fts USING fts5(
    id UNINDEXED,
    title,
    detail,
    tokenize='unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE IF NOT EXISTS analysis_fts USING fts5(
    provider UNINDEXED,
    source_id UNINDEXED,
    style_tags,
    source,
    tokenize='unicode61 remove_diacritics 2'
);
"#;

fn u64_from_i64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn int_bool(value: bool) -> i64 {
    i64::from(value)
}

fn normalized_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn split_style_tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

fn join_style_tags(tags: &[String]) -> String {
    tags.iter()
        .map(|tag| tag.trim())
        .filter(|tag| !tag.is_empty())
        .collect::<Vec<_>>()
        .join(",")
}

fn row_to_history(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryDto> {
    Ok(HistoryDto {
        id: row.get(0)?,
        played_at_secs: u64_from_i64(row.get(1)?),
        playback_id: row.get(2)?,
        round: u32::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
        participant: row.get(4)?,
        display_name: row.get(5)?,
        title: row.get(6)?,
        provider: row.get(7)?,
        source_id: row.get(8)?,
        artist: row.get(9)?,
        cached: row.get::<_, i64>(10)? != 0,
        outcome: row.get(11)?,
        liked: row.get::<_, i64>(12)? != 0,
        like_count: u32::try_from(row.get::<_, i64>(13)?).unwrap_or(0),
        skip_yes: row
            .get::<_, Option<i64>>(14)?
            .and_then(|v| u32::try_from(v).ok()),
        skip_no: row
            .get::<_, Option<i64>>(15)?
            .and_then(|v| u32::try_from(v).ok()),
        skip_eligible: row
            .get::<_, Option<i64>>(16)?
            .and_then(|v| u32::try_from(v).ok()),
        origin: row.get(17)?,
    })
}

fn history_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryDto> {
    row_to_history(row)
}

fn notification_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<NotificationDto> {
    Ok(NotificationDto {
        id: row.get(0)?,
        event_id: u64_from_i64(row.get::<_, i64>(1)?),
        category: row.get(2)?,
        kind: row.get(3)?,
        group_key: row.get(4)?,
        title: row.get(5)?,
        detail: row.get(6)?,
        tone: row.get(7)?,
        timestamp_secs: u64_from_i64(row.get::<_, i64>(8)?),
        read: row.get::<_, i64>(9)? != 0,
        count: u32::try_from(row.get::<_, i64>(10)?).unwrap_or(1),
        muted: row.get::<_, i64>(11)? != 0,
    })
}

fn track_row_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TrackRow> {
    Ok(TrackRow {
        source_id: row.get(0)?,
        folder_id: row.get(1)?,
        path: row.get(2)?,
        file_name: row.get(3)?,
        title: row.get(4)?,
        artist: row.get(5)?,
        album: row.get(6)?,
        album_artist: row.get(7)?,
        genre: row.get(8)?,
        year: row
            .get::<_, Option<i64>>(9)?
            .and_then(|value| u16::try_from(value).ok()),
        track_number: row
            .get::<_, Option<i64>>(10)?
            .and_then(|value| u32::try_from(value).ok()),
        disc_number: row
            .get::<_, Option<i64>>(11)?
            .and_then(|value| u32::try_from(value).ok()),
        container_format: row.get(12)?,
        duration_secs: row.get(13)?,
        file_size: u64_from_i64(row.get::<_, i64>(14)?),
        modified_secs: u64_from_i64(row.get::<_, i64>(15)?),
        added_at_secs: u64_from_i64(row.get::<_, i64>(16)?),
        analysis_state: row.get(17)?,
        analysis_error: row.get(18)?,
        analyzed_at_secs: row.get::<_, Option<i64>>(19)?.map(u64_from_i64),
        location_kind: row.get(20)?,
        tree_uri: row.get(21)?,
        document_id: row.get(22)?,
        available: row.get::<_, i64>(23)? != 0,
        metadata_probed: row.get::<_, i64>(24)? != 0,
        bitrate_kbps: row
            .get::<_, Option<i64>>(25)?
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| *value > 0),
        sample_rate_hz: row
            .get::<_, Option<i64>>(26)?
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| *value > 0),
        bit_depth: row
            .get::<_, Option<i64>>(27)?
            .and_then(|value| u8::try_from(value).ok())
            .filter(|value| *value > 0),
        channels: row
            .get::<_, Option<i64>>(28)?
            .and_then(|value| u8::try_from(value).ok())
            .filter(|value| *value > 0),
    })
}

fn upsert_folder_tx(tx: &Transaction<'_>, folder: &FolderRow) -> Result<(), String> {
    tx.execute(
        "INSERT INTO folders(id, path, name, added_at_secs, last_scanned_secs, scan_state,
                             scan_checkpoint, location_kind, tree_uri, available)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(id) DO UPDATE SET
           path = excluded.path,
           name = excluded.name,
           last_scanned_secs = excluded.last_scanned_secs,
           scan_state = excluded.scan_state,
           scan_checkpoint = excluded.scan_checkpoint,
           location_kind = excluded.location_kind,
           tree_uri = excluded.tree_uri,
           available = excluded.available",
        params![
            folder.id,
            folder.path,
            folder.name,
            folder.added_at_secs as i64,
            folder.last_scanned_secs.map(|value| value as i64),
            folder.scan_state,
            folder.scan_checkpoint,
            folder.location_kind,
            folder.tree_uri,
            int_bool(folder.available)
        ],
    )
    .map_err(|error| format!("upsert folder {}: {error}", folder.id))?;
    Ok(())
}

fn upsert_track_tx(tx: &Transaction<'_>, track: &TrackRow) -> Result<(), String> {
    tx.execute(
        "INSERT INTO tracks(source_id, folder_id, path, file_name, title, artist, album,
                            album_artist, genre, year, track_number, disc_number, container_format,
                            duration_secs, file_size, modified_secs, added_at_secs, analysis_state,
                            analysis_error, analyzed_at_secs, location_kind, tree_uri, document_id,
                            available, metadata_probed, bitrate_kbps, sample_rate_hz, bit_depth,
                            channels)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                 ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29)
         ON CONFLICT(source_id) DO UPDATE SET
           folder_id = excluded.folder_id,
           path = excluded.path,
           file_name = excluded.file_name,
           title = excluded.title,
           artist = excluded.artist,
           album = excluded.album,
           album_artist = excluded.album_artist,
           genre = excluded.genre,
           year = excluded.year,
           track_number = excluded.track_number,
           disc_number = excluded.disc_number,
           container_format = excluded.container_format,
           bitrate_kbps = excluded.bitrate_kbps,
           sample_rate_hz = excluded.sample_rate_hz,
           bit_depth = excluded.bit_depth,
           channels = excluded.channels,
           duration_secs = excluded.duration_secs,
           file_size = excluded.file_size,
           modified_secs = excluded.modified_secs,
           analysis_state = excluded.analysis_state,
           analysis_error = excluded.analysis_error,
           analyzed_at_secs = excluded.analyzed_at_secs,
           location_kind = excluded.location_kind,
           tree_uri = excluded.tree_uri,
           document_id = excluded.document_id,
           available = excluded.available,
           metadata_probed = excluded.metadata_probed",
        params![
            track.source_id,
            track.folder_id,
            track.path,
            track.file_name,
            track.title,
            track.artist,
            track.album,
            track.album_artist,
            track.genre,
            track.year.map(i64::from),
            track.track_number.map(i64::from),
            track.disc_number.map(i64::from),
            track.container_format,
            track.duration_secs,
            track.file_size as i64,
            track.modified_secs as i64,
            track.added_at_secs as i64,
            track.analysis_state,
            track.analysis_error,
            track.analyzed_at_secs.map(|value| value as i64),
            track.location_kind,
            track.tree_uri,
            track.document_id,
            int_bool(track.available),
            int_bool(track.metadata_probed),
            track.bitrate_kbps.map(i64::from),
            track.sample_rate_hz.map(i64::from),
            track.bit_depth.map(i64::from),
            track.channels.map(i64::from)
        ],
    )
    .map_err(|error| format!("upsert track {}: {error}", track.source_id))?;
    Ok(())
}

fn delete_track_tx(tx: &Transaction<'_>, source_id: &str) -> Result<(), String> {
    tx.execute(
        "DELETE FROM collection_fts WHERE source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "DELETE FROM analyses WHERE provider = 'local' AND source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "DELETE FROM analysis_fts WHERE provider = 'local' AND source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "DELETE FROM waveforms WHERE provider = 'local' AND source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "DELETE FROM analysis_jobs WHERE source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "DELETE FROM tracks WHERE source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn clear_track_derived_tx(tx: &Transaction<'_>, source_id: &str) -> Result<(), String> {
    tx.execute(
        "DELETE FROM analyses WHERE provider = 'local' AND source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "DELETE FROM analysis_fts WHERE provider = 'local' AND source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "DELETE FROM waveforms WHERE provider = 'local' AND source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn delete_folder_tx(tx: &Transaction<'_>, folder_id: &str) -> Result<(), String> {
    let source_ids: Vec<String> = {
        let mut statement = tx
            .prepare("SELECT source_id FROM tracks WHERE folder_id = ?1")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(params![folder_id], |row| row.get::<_, String>(0))
            .map_err(|error| error.to_string())?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(|error| error.to_string())?);
        }
        ids
    };
    for source_id in source_ids {
        delete_track_tx(tx, &source_id)?;
    }
    tx.execute(
        "DELETE FROM scan_jobs WHERE folder_id = ?1",
        params![folder_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM folders WHERE id = ?1", params![folder_id])
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn upsert_analysis_job_tx(tx: &Transaction<'_>, job: &AnalysisJobRow) -> Result<(), String> {
    tx.execute(
        "INSERT INTO analysis_jobs(source_id, priority, force, attempts, enqueued_at_secs)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(source_id) DO UPDATE SET
           priority = MAX(analysis_jobs.priority, excluded.priority),
           force = MAX(analysis_jobs.force, excluded.force)",
        params![
            job.source_id,
            job.priority,
            int_bool(job.force),
            job.attempts as i64,
            job.enqueued_at_secs as i64
        ],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn replace_history_tx(tx: &Transaction<'_>, rows: &[HistoryDto]) -> Result<(), String> {
    tx.execute("DELETE FROM history", [])
        .map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM history_fts", [])
        .map_err(|error| error.to_string())?;
    let capped = rows.iter().take(MAX_HISTORY_ENTRIES);
    for entry in capped {
        insert_history_row_tx(tx, entry)?;
    }
    Ok(())
}

fn insert_history_row_tx(tx: &Transaction<'_>, entry: &HistoryDto) -> Result<(), String> {
    tx.execute(
        "INSERT INTO history(id, played_at_secs, playback_id, round, participant, display_name,
                             title, provider, source_id, artist, cached, outcome, liked, like_count,
                             skip_yes, skip_no, skip_eligible, origin)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
         ON CONFLICT(id) DO UPDATE SET
           played_at_secs = excluded.played_at_secs,
           playback_id = excluded.playback_id,
           round = excluded.round,
           participant = excluded.participant,
           display_name = excluded.display_name,
           title = excluded.title,
           provider = excluded.provider,
           source_id = excluded.source_id,
           artist = excluded.artist,
           cached = excluded.cached,
           outcome = excluded.outcome,
           liked = excluded.liked,
           like_count = excluded.like_count,
           skip_yes = excluded.skip_yes,
           skip_no = excluded.skip_no,
           skip_eligible = excluded.skip_eligible,
           origin = excluded.origin",
        params![
            entry.id,
            entry.played_at_secs as i64,
            entry.playback_id,
            i64::from(entry.round),
            entry.participant,
            entry.display_name,
            entry.title,
            entry.provider,
            entry.source_id,
            entry.artist,
            int_bool(entry.cached),
            entry.outcome,
            int_bool(entry.liked),
            i64::from(entry.like_count),
            entry.skip_yes.map(i64::from),
            entry.skip_no.map(i64::from),
            entry.skip_eligible.map(i64::from),
            entry.origin
        ],
    )
    .map_err(|error| format!("insert history {}: {error}", entry.id))?;
    tx.execute("DELETE FROM history_fts WHERE id = ?1", params![entry.id])
        .map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT INTO history_fts(id, title, artist, display_name, outcome)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            entry.id,
            entry.title,
            entry.artist.as_deref().unwrap_or(""),
            entry.display_name.as_deref().unwrap_or(""),
            entry.outcome
        ],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn trim_history_tx(tx: &Transaction<'_>) -> Result<(), String> {
    let mut statement = tx
        .prepare(
            "SELECT id FROM history
             ORDER BY played_at_secs DESC, rowid ASC
             LIMIT -1 OFFSET ?1",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![MAX_HISTORY_ENTRIES as i64], |row| {
            row.get::<_, String>(0)
        })
        .map_err(|error| error.to_string())?;
    let mut drop_ids = Vec::new();
    for row in rows {
        drop_ids.push(row.map_err(|error| error.to_string())?);
    }
    for id in drop_ids {
        tx.execute("DELETE FROM history WHERE id = ?1", params![id])
            .map_err(|error| error.to_string())?;
        tx.execute("DELETE FROM history_fts WHERE id = ?1", params![id])
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn replace_likes_tx(
    tx: &Transaction<'_>,
    likes: &BTreeMap<String, Vec<String>>,
) -> Result<(), String> {
    tx.execute("DELETE FROM likes", [])
        .map_err(|error| error.to_string())?;
    let now = now_secs() as i64;
    let mut statement = tx
        .prepare(
            "INSERT OR IGNORE INTO likes(provider, source_id, participant, created_at_secs)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .map_err(|error| error.to_string())?;
    for (key, participants) in likes {
        let Some((provider, source_id)) = key.split_once(':') else {
            continue;
        };
        for participant in participants {
            if participant.trim().is_empty() {
                continue;
            }
            statement
                .execute(params![provider, source_id, participant, now])
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn replace_notifications_tx(tx: &Transaction<'_>, rows: &[NotificationDto]) -> Result<(), String> {
    tx.execute("DELETE FROM notifications", [])
        .map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM notifications_fts", [])
        .map_err(|error| error.to_string())?;
    for entry in rows.iter().take(MAX_NOTIFICATION_ENTRIES) {
        tx.execute(
            "INSERT INTO notifications(id, event_id, category, kind, group_key, title, detail,
                                        tone, timestamp_secs, read, count, muted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                entry.id,
                entry.event_id as i64,
                entry.category,
                entry.kind,
                entry.group_key,
                entry.title,
                entry.detail,
                entry.tone,
                entry.timestamp_secs as i64,
                int_bool(entry.read),
                i64::from(entry.count),
                int_bool(entry.muted)
            ],
        )
        .map_err(|error| error.to_string())?;
        tx.execute(
            "INSERT INTO notifications_fts(id, title, detail) VALUES (?1, ?2, ?3)",
            params![entry.id, entry.title, entry.detail],
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn trim_notifications_tx(tx: &Transaction<'_>) -> Result<(), String> {
    let mut statement = tx
        .prepare(
            "SELECT id FROM notifications
             ORDER BY timestamp_secs DESC, rowid ASC
             LIMIT -1 OFFSET ?1",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![MAX_NOTIFICATION_ENTRIES as i64], |row| {
            row.get::<_, String>(0)
        })
        .map_err(|error| error.to_string())?;
    let mut drop_ids = Vec::new();
    for row in rows {
        drop_ids.push(row.map_err(|error| error.to_string())?);
    }
    for id in drop_ids {
        tx.execute("DELETE FROM notifications WHERE id = ?1", params![id])
            .map_err(|error| error.to_string())?;
        tx.execute("DELETE FROM notifications_fts WHERE id = ?1", params![id])
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn upsert_analysis_tx(
    tx: &Transaction<'_>,
    provider: &str,
    source_id: &str,
    data: &TrackAnalysisData,
    fingerprint: Option<&str>,
) -> Result<(), String> {
    upsert_analysis_tx_with_fingerprint(tx, provider, source_id, data, fingerprint)
}

fn upsert_analysis_tx_with_fingerprint(
    tx: &Transaction<'_>,
    provider: &str,
    source_id: &str,
    data: &TrackAnalysisData,
    fingerprint: Option<&str>,
) -> Result<(), String> {
    let data_json = serde_json::to_string(data).map_err(|error| error.to_string())?;
    if data_json.len() > 8 * 1024 * 1024 {
        return Err("analysis record exceeds size limit".to_owned());
    }
    let style_tags = join_style_tags(&data.style_tags);
    tx.execute(
        "INSERT INTO analyses(provider, source_id, file_size, models_version, fingerprint,
                              duration_secs, bpm, key_camelot, musical_key, confidence, source,
                              style_tags, data_json, updated_at_secs)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(provider, source_id) DO UPDATE SET
           file_size = excluded.file_size,
           models_version = excluded.models_version,
           fingerprint = excluded.fingerprint,
           duration_secs = excluded.duration_secs,
           bpm = excluded.bpm,
           key_camelot = excluded.key_camelot,
           musical_key = excluded.musical_key,
           confidence = excluded.confidence,
           source = excluded.source,
           style_tags = excluded.style_tags,
           data_json = excluded.data_json,
           updated_at_secs = excluded.updated_at_secs",
        params![
            provider,
            source_id,
            i64::try_from(data.file_size).unwrap_or(i64::MAX),
            data.models_version,
            fingerprint,
            data.duration_secs,
            data.bpm,
            data.key_camelot,
            data.key_name,
            f64::from(data.confidence),
            data.source,
            style_tags,
            data_json,
            now_secs() as i64
        ],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "DELETE FROM analysis_fts WHERE provider = ?1 AND source_id = ?2",
        params![provider, source_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT INTO analysis_fts(provider, source_id, style_tags, source)
         VALUES (?1, ?2, ?3, ?4)",
        params![provider, source_id, style_tags, data.source],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn sync_collection_fts_for_source_tx(tx: &Transaction<'_>, source_id: &str) -> Result<(), String> {
    tx.execute(
        "DELETE FROM collection_fts WHERE source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT INTO collection_fts(source_id, title, artist, album, album_artist, genre, year,
                                    file_name, folder_name, style_tags)
         SELECT t.source_id,
                t.title,
                COALESCE(t.artist, ''),
                COALESCE(t.album, ''),
                COALESCE(t.album_artist, ''),
                COALESCE(t.genre, ''),
                COALESCE(CAST(t.year AS TEXT), ''),
                t.file_name,
                f.name,
                COALESCE(a.style_tags, '')
         FROM tracks t
         JOIN folders f ON f.id = t.folder_id
         LEFT JOIN analyses a ON a.provider = 'local' AND a.source_id = t.source_id
         WHERE t.source_id = ?1",
        params![source_id],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn reindex_collection_fts_tx(tx: &Transaction<'_>) -> Result<(), String> {
    tx.execute("DELETE FROM collection_fts", [])
        .map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT INTO collection_fts(source_id, title, artist, album, album_artist, genre, year,
                                    file_name, folder_name, style_tags)
         SELECT t.source_id,
                t.title,
                COALESCE(t.artist, ''),
                COALESCE(t.album, ''),
                COALESCE(t.album_artist, ''),
                COALESCE(t.genre, ''),
                COALESCE(CAST(t.year AS TEXT), ''),
                t.file_name,
                f.name,
                COALESCE(a.style_tags, '')
         FROM tracks t
         JOIN folders f ON f.id = t.folder_id
         LEFT JOIN analyses a ON a.provider = 'local' AND a.source_id = t.source_id",
        [],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn reindex_fts_tx(tx: &Transaction<'_>) -> Result<(), String> {
    tx.execute("DELETE FROM history_fts", [])
        .map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT INTO history_fts(id, title, artist, display_name, outcome)
         SELECT id, title, COALESCE(artist, ''), COALESCE(display_name, ''), outcome FROM history",
        [],
    )
    .map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM notifications_fts", [])
        .map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT INTO notifications_fts(id, title, detail)
         SELECT id, title, detail FROM notifications",
        [],
    )
    .map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM analysis_fts", [])
        .map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT INTO analysis_fts(provider, source_id, style_tags, source)
         SELECT provider, source_id, style_tags, COALESCE(source, '') FROM analyses",
        [],
    )
    .map_err(|error| error.to_string())?;
    reindex_collection_fts_tx(tx)?;
    Ok(())
}

fn prune_inference_cache_tx(tx: &Transaction<'_>, max_bytes: i64) -> Result<(), String> {
    let total: i64 = tx
        .query_row(
            "SELECT COALESCE(SUM(size_bytes), 0) FROM inference_cache",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if total <= max_bytes {
        return Ok(());
    }
    let mut to_free = total - max_bytes;
    let mut statement = tx
        .prepare(
            "SELECT fingerprint, stage, model_version, params_hash, size_bytes
             FROM inference_cache
             ORDER BY last_used_secs ASC, rowid ASC",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut candidates = Vec::new();
    for row in rows {
        candidates.push(row.map_err(|error| error.to_string())?);
    }
    for (fingerprint, stage, model_version, params_hash, size) in candidates {
        if to_free <= 0 {
            break;
        }
        tx.execute(
            "DELETE FROM inference_cache
             WHERE fingerprint = ?1 AND stage = ?2 AND model_version = ?3 AND params_hash = ?4",
            params![fingerprint, stage, model_version, params_hash],
        )
        .map_err(|error| error.to_string())?;
        to_free -= size.max(0);
    }
    Ok(())
}

/// Builds an FTS5 query from free text: quoted prefix tokens with operators/punctuation stripped.
pub fn fts_query(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.chars().count() < 2 {
        return None;
    }
    let mut tokens = Vec::new();
    for raw in trimmed.split_whitespace() {
        let token: String = raw
            .chars()
            .filter(|character| character.is_alphanumeric() || *character == '\'')
            .collect();
        let token = token.trim_matches('\'');
        if token.is_empty() {
            continue;
        }
        if matches!(
            token.to_ascii_uppercase().as_str(),
            "OR" | "AND" | "NOT" | "NEAR"
        ) {
            continue;
        }
        tokens.push(format!("\"{}\"*", token.replace('"', "\"\"")));
    }
    if tokens.is_empty() {
        return None;
    }
    Some(tokens.join(" "))
}

fn like_pattern(input: &str) -> String {
    let escaped = input
        .trim()
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

fn collection_filter_sql(
    filter: &CollectionFilter,
    use_fts: bool,
    count_only: bool,
    source_id_filter: Option<&str>,
) -> (String, Vec<Value>) {
    let mut clauses: Vec<String> = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    if let Some(source_id) = source_id_filter {
        clauses.push("t.source_id = ?".to_owned());
        params.push(Value::Text(source_id.to_owned()));
    }
    if filter.liked_only {
        clauses.push(
            "EXISTS (SELECT 1 FROM likes l WHERE l.provider = 'local' AND l.source_id = t.source_id)"
                .to_owned(),
        );
    }
    if let Some(style) = filter
        .style
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        clauses.push("LOWER(COALESCE(a.style_tags, '')) LIKE ? ESCAPE '\\'".to_owned());
        params.push(Value::Text(format!(
            "%{}%",
            style.to_lowercase().replace('\\', "\\\\")
        )));
    }
    if let Some(artist) = filter
        .artist
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        clauses.push("LOWER(COALESCE(t.artist, '')) = LOWER(?)".to_owned());
        params.push(Value::Text(artist.to_owned()));
    }
    if let Some(album) = filter
        .album
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        clauses.push("LOWER(COALESCE(t.album, '')) = LOWER(?)".to_owned());
        params.push(Value::Text(album.to_owned()));
    }
    if let Some(genre) = filter
        .genre
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        clauses.push("LOWER(COALESCE(t.genre, '')) = LOWER(?)".to_owned());
        params.push(Value::Text(genre.to_owned()));
    }
    if let Some(format) = filter
        .format
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        clauses.push("LOWER(COALESCE(t.container_format, '')) = LOWER(?)".to_owned());
        params.push(Value::Text(format.to_owned()));
    }
    if let Some(year_from) = filter.year_from {
        clauses.push("t.year >= ?".to_owned());
        params.push(Value::Integer(i64::from(year_from)));
    }
    if let Some(year_to) = filter.year_to {
        clauses.push("t.year <= ?".to_owned());
        params.push(Value::Integer(i64::from(year_to)));
    }
    if !filter.query.trim().is_empty() {
        if use_fts {
            if let Some(fts) = fts_query(&filter.query) {
                clauses.push(
                    "t.source_id IN (SELECT source_id FROM collection_fts WHERE collection_fts MATCH ?)"
                        .to_owned(),
                );
                params.push(Value::Text(fts));
            } else {
                clauses.push(collection_like_clause(&filter.query));
                let pattern = like_pattern(&filter.query);
                for _ in 0..9 {
                    params.push(Value::Text(pattern.clone()));
                }
            }
        } else {
            clauses.push(collection_like_clause(&filter.query));
            let pattern = like_pattern(&filter.query);
            for _ in 0..9 {
                params.push(Value::Text(pattern.clone()));
            }
        }
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    if count_only {
        return (
            format!(
                "SELECT COUNT(*) FROM tracks t
                 JOIN folders f ON f.id = t.folder_id
                 LEFT JOIN analyses a ON a.provider = 'local' AND a.source_id = t.source_id{where_sql}"
            ),
            params,
        );
    }
    let select = "SELECT t.source_id, t.folder_id, f.name, t.file_name, t.title, t.artist,
                         t.album, t.album_artist, t.genre, t.year, t.track_number, t.disc_number,
                         t.container_format, t.duration_secs, t.file_size, t.modified_secs,
                         t.added_at_secs, t.location_kind, t.tree_uri, t.document_id, t.available,
                         t.analysis_state, t.analysis_error, t.analyzed_at_secs,
                         a.duration_secs, a.bpm, a.key_camelot, a.musical_key, a.confidence,
                         a.source, a.style_tags,
                         EXISTS (SELECT 1 FROM likes l
                                 WHERE l.provider = 'local' AND l.source_id = t.source_id),
                         (SELECT COUNT(*) FROM likes l
                          WHERE l.provider = 'local' AND l.source_id = t.source_id),
                         EXISTS (SELECT 1 FROM waveforms w
                                 WHERE w.provider = 'local' AND w.source_id = t.source_id
                                   AND w.file_size = t.file_size AND w.waveform_version = 1),
                         t.path,
                         t.bitrate_kbps, t.sample_rate_hz, t.bit_depth, t.channels, t.metadata_probed";
    let order = match filter.sort.trim().to_ascii_lowercase().as_str() {
        "artist" => "LOWER(COALESCE(t.artist, '')) ASC, LOWER(t.title) ASC, t.source_id ASC",
        "album" => {
            "LOWER(COALESCE(t.album, '')) ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.source_id ASC"
        }
        "duration" => {
            "COALESCE(a.duration_secs, t.duration_secs, 0) ASC, LOWER(t.title) ASC, t.source_id ASC"
        }
        "bpm" => "COALESCE(a.bpm, 0) ASC, LOWER(t.title) ASC, t.source_id ASC",
        "year" => "COALESCE(t.year, 0) ASC, LOWER(t.title) ASC, t.source_id ASC",
        "recent" => "t.added_at_secs DESC, t.source_id ASC",
        "likes" => {
            "(SELECT COUNT(*) FROM likes l WHERE l.provider = 'local' AND l.source_id = t.source_id) DESC, LOWER(t.title) ASC, t.source_id ASC"
        }
        _ => "LOWER(t.title) ASC, t.source_id ASC",
    };
    let sql = format!(
        "{select} FROM tracks t
         JOIN folders f ON f.id = t.folder_id
         LEFT JOIN analyses a ON a.provider = 'local' AND a.source_id = t.source_id
         {where_sql}
         ORDER BY {order}
         LIMIT ? OFFSET ?"
    );
    params.push(Value::Integer(filter.limit.max(1) as i64));
    params.push(Value::Integer(filter.offset as i64));
    (sql, params)
}

fn collection_like_clause(query: &str) -> String {
    let pattern = like_pattern(query);
    let columns = [
        "t.title",
        "COALESCE(t.artist, '')",
        "COALESCE(t.album, '')",
        "COALESCE(t.album_artist, '')",
        "COALESCE(t.genre, '')",
        "COALESCE(CAST(t.year AS TEXT), '')",
        "t.file_name",
        "f.name",
        "COALESCE(a.style_tags, '')",
    ];
    let _ = pattern;
    columns
        .iter()
        .map(|column| format!("LOWER({column}) LIKE LOWER(?) ESCAPE '\\'"))
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn collection_query_with_conn(
    conn: &Connection,
    source_id: Option<&str>,
    filter: &CollectionFilter,
    use_fts: bool,
) -> Result<CollectionQueryResult, String> {
    let filter = if source_id.is_some() {
        let mut filter = filter.clone();
        filter.query = String::new();
        filter
    } else {
        filter.clone()
    };
    let (count_sql, count_params) = collection_filter_sql(&filter, use_fts, true, source_id);
    let total: i64 = conn
        .query_row(&count_sql, params_from_iter(count_params.iter()), |row| {
            row.get(0)
        })
        .map_err(|error| error.to_string())?;
    let (sql, params) = collection_filter_sql(&filter, use_fts, false, source_id);
    let mut statement = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params_from_iter(params.iter()), |row| {
            let style_tags: String = row.get::<_, String>(30).unwrap_or_default();
            let summary_source: Option<String> = row.get(29)?;
            let has_summary = summary_source.is_some() || row.get::<_, Option<f64>>(24)?.is_some();
            Ok(CollectionTrackRow {
                source_id: row.get(0)?,
                folder_id: row.get(1)?,
                folder_name: row.get(2)?,
                file_name: row.get(3)?,
                title: row.get(4)?,
                artist: row.get(5)?,
                album: row.get(6)?,
                album_artist: row.get(7)?,
                genre: row.get(8)?,
                year: row
                    .get::<_, Option<i64>>(9)?
                    .and_then(|value| u16::try_from(value).ok()),
                track_number: row
                    .get::<_, Option<i64>>(10)?
                    .and_then(|value| u32::try_from(value).ok()),
                disc_number: row
                    .get::<_, Option<i64>>(11)?
                    .and_then(|value| u32::try_from(value).ok()),
                container_format: row.get(12)?,
                duration_secs: row.get(13)?,
                file_size: u64_from_i64(row.get::<_, i64>(14)?),
                modified_secs: u64_from_i64(row.get::<_, i64>(15)?),
                added_at_secs: u64_from_i64(row.get::<_, i64>(16)?),
                location_kind: row.get(17)?,
                tree_uri: row.get(18)?,
                document_id: row.get(19)?,
                available: row.get::<_, i64>(20)? != 0,
                analysis_state: row.get(21)?,
                analysis_error: row.get(22)?,
                analyzed_at_secs: row.get::<_, Option<i64>>(23)?.map(u64_from_i64),
                summary: has_summary.then(|| AnalysisSummaryRow {
                    duration_secs: row
                        .get::<_, Option<f64>>(24)
                        .ok()
                        .flatten()
                        .or(row.get::<_, Option<f64>>(13).ok().flatten()),
                    bpm: row.get::<_, Option<f64>>(25).ok().flatten(),
                    key_camelot: row.get::<_, Option<String>>(26).ok().flatten(),
                    musical_key: row.get::<_, Option<String>>(27).ok().flatten(),
                    confidence: row.get::<_, Option<f64>>(28).ok().flatten().unwrap_or(0.0) as f32,
                    source: summary_source.unwrap_or_default(),
                    style_tags: split_style_tags(&style_tags),
                }),
                liked: row.get::<_, i64>(31)? != 0,
                like_count: u32::try_from(row.get::<_, i64>(32)?).unwrap_or(0),
                waveform_available: row.get::<_, i64>(33)? != 0,
                path: row.get(34)?,
                bitrate_kbps: row
                    .get::<_, Option<i64>>(35)?
                    .and_then(|value| u32::try_from(value).ok())
                    .filter(|value| *value > 0),
                sample_rate_hz: row
                    .get::<_, Option<i64>>(36)?
                    .and_then(|value| u32::try_from(value).ok())
                    .filter(|value| *value > 0),
                bit_depth: row
                    .get::<_, Option<i64>>(37)?
                    .and_then(|value| u8::try_from(value).ok())
                    .filter(|value| *value > 0),
                channels: row
                    .get::<_, Option<i64>>(38)?
                    .and_then(|value| u8::try_from(value).ok())
                    .filter(|value| *value > 0),
                metadata_probed: row.get::<_, i64>(39)? != 0,
            })
        })
        .map_err(|error| error.to_string())?;
    let mut items = Vec::with_capacity(filter.limit.min(500));
    for row in rows {
        items.push(row.map_err(|error| error.to_string())?);
    }
    Ok(CollectionQueryResult {
        total: usize::try_from(total).unwrap_or(0),
        items,
    })
}

// ---------------------------------------------------------------------------------------------
// Legacy file readers
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct LegacyCollection {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    folders: Vec<LegacyFolder>,
    #[serde(default)]
    tracks: Vec<LegacyTrack>,
}

#[derive(Deserialize)]
struct LegacyFolder {
    id: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    added_at_secs: u64,
    #[serde(default)]
    last_scanned_secs: Option<u64>,
    #[serde(default = "default_location_kind")]
    location_kind: String,
    #[serde(default)]
    tree_uri: Option<String>,
    #[serde(default = "default_available")]
    available: bool,
}

#[derive(Deserialize)]
struct LegacyTrack {
    source_id: String,
    folder_id: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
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
    #[serde(default)]
    duration_secs: Option<f64>,
    #[serde(default)]
    file_size: u64,
    #[serde(default)]
    modified_secs: u64,
    #[serde(default)]
    added_at_secs: u64,
    #[serde(default = "default_pending_state")]
    analysis_state: String,
    #[serde(default)]
    analyzed_at_secs: Option<u64>,
    #[serde(default)]
    analysis: Option<LegacySummary>,
    #[serde(default = "default_location_kind")]
    location_kind: String,
    #[serde(default)]
    tree_uri: Option<String>,
    #[serde(default)]
    document_id: Option<String>,
    #[serde(default = "default_available")]
    available: bool,
}

#[derive(Clone, Deserialize)]
struct LegacySummary {
    duration_secs: Option<f64>,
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
    #[serde(default)]
    style_tags: Vec<String>,
    #[serde(default)]
    confidence: f32,
    #[serde(default)]
    source: String,
}

struct LegacyCollectionData {
    folders: Vec<FolderRow>,
    tracks: Vec<TrackRow>,
    analyses: Vec<(String, String, TrackAnalysisData)>,
}

fn read_legacy_collection(path: &Path) -> Option<LegacyCollectionData> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() == 0 || metadata.len() > MAX_LEGACY_FILE_BYTES {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let parsed = serde_json::from_str::<LegacyCollection>(&text).ok()?;
    if parsed.version != 1 && parsed.version != 2 {
        return None;
    }
    let mut folder_ids = HashMap::new();
    let mut folders = Vec::new();
    for (index, folder) in parsed.folders.into_iter().take(MAX_EXPORT_ROWS).enumerate() {
        if folder.id.trim().is_empty() || folder.path.trim().is_empty() {
            continue;
        }
        let id = folder.id;
        folder_ids.insert(id.clone(), id.clone());
        folders.push(FolderRow {
            id,
            path: folder.path,
            name: if folder.name.trim().is_empty() {
                format!("Music folder {}", index + 1)
            } else {
                folder.name
            },
            added_at_secs: folder.added_at_secs,
            last_scanned_secs: folder.last_scanned_secs,
            scan_state: "idle".to_owned(),
            scan_checkpoint: None,
            location_kind: folder.location_kind,
            tree_uri: folder.tree_uri,
            available: folder.available,
        });
    }
    let mut tracks = Vec::new();
    let mut analyses = Vec::new();
    for track in parsed.tracks.into_iter().take(MAX_EXPORT_ROWS) {
        if track.source_id.trim().is_empty() || track.folder_id.trim().is_empty() {
            continue;
        }
        if !folder_ids.contains_key(&track.folder_id) {
            continue;
        }
        let title = if track.title.trim().is_empty() {
            track
                .file_name
                .split_once('.')
                .map(|(stem, _)| stem)
                .unwrap_or("Untitled")
                .to_owned()
        } else {
            track.title.clone()
        };
        let file_name = if track.file_name.trim().is_empty() {
            format!("{}.audio", track.source_id)
        } else {
            track.file_name.clone()
        };
        let mut data_from_summary = None;
        if let Some(summary) = track.analysis.as_ref() {
            let data = TrackAnalysisData {
                file_size: track.file_size,
                models_version: "legacy-collection-v2".to_owned(),
                duration_secs: summary
                    .duration_secs
                    .unwrap_or(track.duration_secs.unwrap_or(0.0)),
                bpm: summary.bpm,
                bpm_raw: summary.bpm_raw,
                bpm_confidence: summary.bpm_confidence.unwrap_or(0.0),
                key_name: summary.musical_key.clone(),
                key_camelot: summary.key_camelot.clone(),
                intro_energy: summary.intro_energy,
                outro_energy: summary.outro_energy,
                vocal_score: summary.vocal_score,
                rms_dbfs: summary.rms_dbfs,
                peak_dbfs: summary.peak_dbfs,
                style_tags: summary.style_tags.clone(),
                confidence: summary.confidence,
                source: if summary.source.is_empty() {
                    "legacy".to_owned()
                } else {
                    summary.source.clone()
                },
                ..Default::default()
            };
            data_from_summary = Some(data);
        }
        if let Some(data) = data_from_summary.as_ref() {
            analyses.push(("local".to_owned(), track.source_id.clone(), data.clone()));
        }
        tracks.push(TrackRow {
            source_id: track.source_id,
            folder_id: track.folder_id,
            path: track.path,
            file_name,
            title,
            artist: normalized_optional(track.artist.as_deref()),
            album: normalized_optional(track.album.as_deref()),
            album_artist: normalized_optional(track.album_artist.as_deref()),
            genre: normalized_optional(track.genre.as_deref()),
            year: track.year.filter(|year| (1000..=2999).contains(year)),
            track_number: track
                .track_number
                .filter(|value| *value > 0 && *value <= 9999),
            disc_number: track
                .disc_number
                .filter(|value| *value > 0 && *value <= 9999),
            container_format: normalized_optional(track.container_format.as_deref()),
            bitrate_kbps: track
                .bitrate_kbps
                .filter(|value| *value > 0 && *value <= 10_000),
            sample_rate_hz: track
                .sample_rate_hz
                .filter(|value| *value > 0 && *value <= 1_000_000),
            bit_depth: track.bit_depth.filter(|value| *value > 0 && *value <= 64),
            channels: track.channels.filter(|value| *value > 0 && *value <= 32),
            duration_secs: track
                .duration_secs
                .filter(|value| value.is_finite() && *value >= 0.0),
            file_size: track.file_size,
            modified_secs: track.modified_secs,
            added_at_secs: track.added_at_secs,
            analysis_state: if data_from_summary.is_none() && track.analysis_state == "done" {
                "pending".to_owned()
            } else {
                track.analysis_state
            },
            analysis_error: None,
            analyzed_at_secs: track.analyzed_at_secs,
            location_kind: track.location_kind,
            tree_uri: track.tree_uri,
            document_id: track.document_id,
            available: track.available,
            metadata_probed: true,
        });
    }
    Some(LegacyCollectionData {
        folders,
        tracks,
        analyses,
    })
}

fn read_legacy_history(path: &Path) -> Vec<HistoryDto> {
    let Ok(metadata) = fs::metadata(path) else {
        return Vec::new();
    };
    if metadata.len() == 0 || metadata.len() > MAX_LEGACY_FILE_BYTES {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(mut entries) = serde_json::from_str::<Vec<HistoryDto>>(&text) else {
        return Vec::new();
    };
    entries.truncate(MAX_HISTORY_ENTRIES);
    entries
}

fn read_legacy_likes(path: &Path) -> BTreeMap<String, Vec<String>> {
    let Ok(metadata) = fs::metadata(path) else {
        return BTreeMap::new();
    };
    if metadata.len() == 0 || metadata.len() > MAX_LEGACY_FILE_BYTES {
        return BTreeMap::new();
    }
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, Vec<String>>>(&text)
        .map(|likes| {
            likes
                .into_iter()
                .map(|(key, participants)| {
                    let mut participants = participants;
                    participants.retain(|participant| !participant.trim().is_empty());
                    participants.sort();
                    participants.dedup();
                    (key, participants)
                })
                .filter(|(key, participants)| key.contains(':') && !participants.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn read_legacy_notifications(path: &Path) -> Vec<NotificationDto> {
    let Ok(metadata) = fs::metadata(path) else {
        return Vec::new();
    };
    if metadata.len() == 0 || metadata.len() > MAX_LEGACY_FILE_BYTES {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(mut entries) = serde_json::from_str::<Vec<NotificationDto>>(&text) else {
        return Vec::new();
    };
    entries.truncate(MAX_NOTIFICATION_ENTRIES);
    entries
}

fn read_legacy_analysis_sidecars(dir: &Path) -> Vec<(String, String, TrackAnalysisData)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".analysis.v1"))
        })
        .collect();
    paths.sort();
    paths.truncate(MAX_EXPORT_ROWS);
    let mut out = Vec::new();
    for path in paths {
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.len() == 0 || metadata.len() > MAX_LEGACY_SIDECAR_BYTES {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(data) = serde_json::from_str::<TrackAnalysisData>(&text) else {
            continue;
        };
        if data.version != ANALYSIS_VERSION || data.file_size == 0 || data.models_version.is_empty()
        {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let stem = name.trim_end_matches(".analysis.v1");
        let Some((provider, source_id)) = stem.split_once('-') else {
            continue;
        };
        if provider.is_empty() || source_id.is_empty() {
            continue;
        }
        out.push((provider.to_owned(), source_id.to_owned(), data));
    }
    out
}

struct LegacyWaveformRow {
    provider: String,
    source_id: String,
    file_size: u64,
    bins: u16,
    duration_ms: u32,
    blob: Vec<u8>,
}

#[derive(Deserialize)]
struct LegacyWaveformSidecar {
    version: u32,
    file_size: u64,
    duration_secs: f64,
    peaks: Vec<f32>,
}

fn scan_legacy_waveform_sidecars(dir: &Path) -> Vec<LegacyWaveformRow> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.contains(".waveform.v") || name.ends_with(".waveform"))
        })
        .collect();
    paths.sort();
    paths.truncate(MAX_EXPORT_ROWS);
    let mut rows = Vec::new();
    for path in paths {
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.len() == 0 || metadata.len() > MAX_LEGACY_FILE_BYTES {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(sidecar) = serde_json::from_str::<LegacyWaveformSidecar>(&text) else {
            continue;
        };
        if !(3..=4).contains(&sidecar.version) {
            continue;
        }
        let Ok(blob) = encode_waveform_blob(&sidecar.peaks, sidecar.duration_secs) else {
            continue;
        };
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(audio_name) = file_name.split(".waveform").next() else {
            continue;
        };
        let Some((provider, source_id)) = infer_provider_source_from_cache_filename(audio_name)
        else {
            continue;
        };
        rows.push(LegacyWaveformRow {
            provider,
            source_id,
            file_size: sidecar.file_size,
            bins: sidecar.peaks.len() as u16,
            duration_ms: (sidecar.duration_secs * 1000.0)
                .round()
                .clamp(0.0, u32::MAX as f64) as u32,
            blob,
        });
    }
    rows
}

fn remove_imported_waveform_sidecars(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if path.is_file()
            && (name.contains(".waveform.v") || name.ends_with(".waveform"))
            && path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension == "waveform" || extension.starts_with('v'))
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn infer_provider_source_from_cache_filename(audio_name: &str) -> Option<(String, String)> {
    let stem = Path::new(audio_name)
        .file_stem()
        .and_then(|value| value.to_str())?;
    if let Some(raw_id) = stem.strip_prefix("soundcloud-")
        && !raw_id.is_empty()
        && raw_id.len() <= 20
        && raw_id.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(("soundcloud".to_owned(), raw_id.to_owned()));
    }
    if stem.len() == 11
        && stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Some(("youtube".to_owned(), stem.to_owned()));
    }
    if !stem.is_empty() && stem.len() <= 20 && stem.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(("soundcloud".to_owned(), stem.to_owned()));
    }
    None
}

fn directory_size(path: &Path, max_depth: u8) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_file() {
            total = total.saturating_add(fs::metadata(&path).map(|m| m.len()).unwrap_or(0));
        } else if file_type.is_dir() && max_depth > 0 && !file_type.is_symlink() {
            total = total.saturating_add(directory_size(&path, max_depth - 1));
        }
    }
    total
}

fn remove_directory_files(path: &Path) {
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let entry_path = entry.path();
        if file_type.is_file() {
            let _ = fs::remove_file(entry_path);
        } else if file_type.is_dir() && !file_type.is_symlink() {
            let _ = fs::remove_dir_all(entry_path);
        }
    }
}

fn remove_matching_files(dir: &Path, predicate: impl Fn(&str) -> bool) -> Result<usize, String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(0);
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if predicate(name) && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "party-db-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn open_temp(tag: &str) -> (Arc<PartyDb>, PathBuf) {
        let dir = temp_dir(tag);
        let path = dir.join("party-player.db");
        let outcome = PartyDb::open_quarantine(&path).expect("open db");
        (outcome.db, dir)
    }

    fn sample_track(folder_id: &str, source_id: &str, title: &str, artist: &str) -> TrackRow {
        TrackRow {
            source_id: source_id.to_owned(),
            folder_id: folder_id.to_owned(),
            path: format!("/music/{source_id}.flac"),
            file_name: format!("{source_id}.flac"),
            title: title.to_owned(),
            artist: Some(artist.to_owned()),
            album: Some("Album".to_owned()),
            album_artist: Some(artist.to_owned()),
            genre: Some("Électro".to_owned()),
            year: Some(2024),
            track_number: Some(1),
            disc_number: Some(1),
            container_format: Some("flac".to_owned()),
            bitrate_kbps: Some(900),
            sample_rate_hz: Some(44_100),
            bit_depth: Some(16),
            channels: Some(2),
            duration_secs: Some(180.0),
            file_size: 1000,
            modified_secs: 10,
            added_at_secs: 20,
            analysis_state: "pending".to_owned(),
            analysis_error: None,
            analyzed_at_secs: None,
            location_kind: "path".to_owned(),
            tree_uri: None,
            document_id: None,
            available: true,
            metadata_probed: true,
        }
    }

    fn sample_folder(id: &str) -> FolderRow {
        FolderRow {
            id: id.to_owned(),
            path: format!("/music/{id}"),
            name: "Music".to_owned(),
            added_at_secs: 1,
            last_scanned_secs: None,
            scan_state: "idle".to_owned(),
            scan_checkpoint: None,
            location_kind: "path".to_owned(),
            tree_uri: None,
            available: true,
        }
    }

    #[test]
    fn fresh_database_enables_wal_foreign_keys_and_fts5() {
        let (db, dir) = open_temp("fresh");
        assert!(db.has_fts5(), "bundled SQLite must include FTS5");
        let conn = db.lock_reader();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("journal mode");
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        let foreign_keys: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .expect("foreign keys");
        assert_eq!(foreign_keys, 1);
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("user version");
        assert_eq!(version, SCHEMA_VERSION);
        for column in ["bitrate_kbps", "sample_rate_hz", "bit_depth", "channels"] {
            assert!(
                column_exists(&conn, "tracks", column).expect("column check"),
                "{column}"
            );
        }
        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn v1_database_migrates_to_v2_adding_nullable_quality_columns() {
        let dir = temp_dir("migrate-v2");
        let path = dir.join("party-player.db");
        {
            let conn = Connection::open(&path).expect("open v1 db");
            configure_connection(&conn, true).expect("configure");
            conn.execute_batch(SCHEMA_V1).expect("create v1 schema");
            conn.execute(
                "INSERT INTO schema_migrations(version, applied_at_secs) VALUES (1, 1)",
                [],
            )
            .expect("record v1");
            conn.execute_batch("PRAGMA user_version = 1;")
                .expect("set v1 version");
            conn.execute(
                "INSERT INTO folders(id, path, name, added_at_secs) VALUES ('f1', '/music', 'Music', 1)",
                [],
            )
            .expect("folder");
            conn.execute(
                "INSERT INTO tracks(source_id, folder_id, path, file_name, title, file_size,
                                    modified_secs, added_at_secs)
                 VALUES ('s1', 'f1', '/music/a.mp3', 'a.mp3', 'Legacy Song', 1, 1, 1)",
                [],
            )
            .expect("track");
        }
        let db = PartyDb::open_quarantine(&path).expect("migrate v2").db;
        {
            let conn = db.lock_reader();
            let version: i64 = conn
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .expect("user version");
            assert_eq!(version, 2);
            let applied: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM schema_migrations WHERE version IN (1, 2)",
                    [],
                    |row| row.get(0),
                )
                .expect("migrations");
            assert_eq!(applied, 2);
            for column in ["bitrate_kbps", "sample_rate_hz", "bit_depth", "channels"] {
                assert!(column_exists(&conn, "tracks", column).expect("column check"));
            }
        }
        let mut tracks = db.load_tracks().expect("tracks");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Legacy Song");
        assert_eq!(tracks[0].bitrate_kbps, None);
        assert_eq!(tracks[0].sample_rate_hz, None);
        assert_eq!(tracks[0].bit_depth, None);
        assert_eq!(tracks[0].channels, None);
        tracks[0].bitrate_kbps = Some(320);
        tracks[0].sample_rate_hz = Some(48_000);
        tracks[0].bit_depth = Some(24);
        tracks[0].channels = Some(2);
        db.apply_scan_batch(
            &sample_folder("f1"),
            &tracks,
            &[],
            &[],
            &[],
            &[],
            "idle",
            None,
            Some(2),
        )
        .expect("write quality metadata");
        let queried = db
            .query_collection(&CollectionFilter {
                query: "Legacy".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("query");
        assert_eq!(queried.total, 1);
        assert_eq!(queried.items[0].bitrate_kbps, Some(320));
        assert_eq!(queried.items[0].sample_rate_hz, Some(48_000));
        assert_eq!(queried.items[0].bit_depth, Some(24));
        assert_eq!(queried.items[0].channels, Some(2));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_database_is_quarantined_and_reopened() {
        let dir = temp_dir("corrupt");
        let path = dir.join("party-player.db");
        fs::write(&path, b"not a sqlite database").expect("write corrupt db");
        let outcome = PartyDb::open_quarantine(&path).expect("recover");
        assert!(outcome.notice.is_some());
        let quarantined = fs::read_dir(&dir)
            .expect("read dir")
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().contains(".corrupt-"));
        assert!(quarantined, "corrupt database should be quarantined");
        assert!(outcome.db.has_fts5());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_files_import_once_and_stay_as_backups() {
        let (db, dir) = open_temp("legacy");
        let legacy_dir = dir.join("data");
        fs::create_dir_all(&legacy_dir).expect("legacy dir");
        fs::write(
            legacy_dir.join("collection.json"),
            serde_json::json!({
                "version": 2,
                "folders": [{"id":"folder","path":"/music","name":"Music","added_at_secs":1}],
                "tracks": [{
                    "source_id":"abc","folder_id":"folder","path":"/music/a.mp3",
                    "file_name":"a.mp3","title":"A","file_size":1,"modified_secs":1,
                    "added_at_secs":1,"analysis_state":"done"
                }]
            })
            .to_string(),
        )
        .expect("write collection");
        fs::write(
            legacy_dir.join("history.json"),
            serde_json::json!([{
                "id":"h1","played_at_secs":10,"playback_id":"pb","round":1,
                "participant":"host","title":"A","provider":"youtube","source_id":"v1",
                "cached":true
            }])
            .to_string(),
        )
        .expect("write history");
        fs::write(
            legacy_dir.join("likes.json"),
            serde_json::json!({"youtube:v1":["host"]}).to_string(),
        )
        .expect("write likes");
        fs::write(
            legacy_dir.join("notifications.json"),
            serde_json::json!([{
                "id":"n1","event_id":1,"category":"guest_presence",
                "kind":"guest_join_requested","group_key":"join:p-1",
                "title":"Join request","detail":"Alice wants to join",
                "tone":"info","timestamp_secs":10,"read":false,"count":1,"muted":false
            }])
            .to_string(),
        )
        .expect("write notifications");
        let paths = LegacyImportPaths {
            app_data_dir: legacy_dir.clone(),
            analysis_dir: None,
            cache_audio_dir: None,
        };
        assert!(db.import_legacy_files(&paths).expect("import"));
        assert!(!db.import_legacy_files(&paths).expect("idempotent"));
        assert_eq!(db.load_folders().expect("folders").len(), 1);
        assert_eq!(db.load_tracks().expect("tracks").len(), 1);
        assert_eq!(db.load_history().expect("history").len(), 1);
        assert_eq!(
            db.load_likes().expect("likes").get("youtube:v1").cloned(),
            Some(vec!["host".to_owned()])
        );
        assert_eq!(db.load_notifications().expect("notifications").len(), 1);
        assert!(legacy_dir.join("collection.json").exists());
        let result = db
            .query_collection(&CollectionFilter {
                query: "A".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("query");
        assert_eq!(result.total, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn collection_batch_and_fts_queries_handle_diacritics_operators_and_updates() {
        let (db, dir) = open_temp("fts");
        let folder = sample_folder("folder");
        let mut track = sample_track("folder", "s1", "Café del Mar", "Daft Punk");
        db.apply_scan_batch(
            &folder,
            &[track.clone()],
            &[],
            &[],
            &[],
            &[],
            "idle",
            None,
            Some(1),
        )
        .expect("batch");
        let result = db
            .query_collection(&CollectionFilter {
                query: "cafe".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("query diacritic");
        assert_eq!(result.total, 1);
        let result = db
            .query_collection(&CollectionFilter {
                query: "OR \"Café\"*".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("query operators");
        assert_eq!(result.total, 1);
        let short = db
            .query_collection(&CollectionFilter {
                query: "é".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("short query");
        assert_eq!(short.total, 1);
        track.title = "Updated Title".to_owned();
        track.artist = Some("New Artist".to_owned());
        db.apply_scan_batch(&folder, &[track], &[], &[], &[], &[], "idle", None, Some(2))
            .expect("update");
        let old = db
            .query_collection(&CollectionFilter {
                query: "Café".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("old query");
        assert_eq!(old.total, 0);
        let new = db
            .query_collection(&CollectionFilter {
                query: "Updated".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("new query");
        assert_eq!(new.total, 1);
        db.apply_scan_batch(
            &folder,
            &[],
            &["s1".to_owned()],
            &[],
            &[],
            &[],
            "idle",
            None,
            Some(3),
        )
        .expect("delete");
        let gone = db
            .query_collection(&CollectionFilter {
                query: "Updated".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("gone query");
        assert_eq!(gone.total, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn batched_history_likes_and_notifications_flush_and_cap() {
        let (db, dir) = open_temp("batch");
        let history: Vec<HistoryDto> = (0..(MAX_HISTORY_ENTRIES + 5))
            .map(|index| HistoryDto {
                id: format!("h-{index}"),
                played_at_secs: 1000 + index as u64,
                playback_id: format!("pb-{index}"),
                round: 1,
                participant: "host".to_owned(),
                display_name: Some("Host".to_owned()),
                title: format!("Track {index}"),
                provider: "youtube".to_owned(),
                source_id: format!("v{index}"),
                artist: None,
                cached: false,
                outcome: "completed".to_owned(),
                liked: false,
                like_count: 0,
                skip_yes: None,
                skip_no: None,
                skip_eligible: None,
                origin: None,
            })
            .collect();
        db.queue_history(history).expect("queue history");
        let notifications: Vec<NotificationDto> = (0..(MAX_NOTIFICATION_ENTRIES + 5))
            .map(|index| NotificationDto {
                id: format!("n-{index}"),
                event_id: index as u64,
                category: "guest_presence".to_owned(),
                kind: "guest_join_requested".to_owned(),
                group_key: format!("join:{index}"),
                title: "Join request".to_owned(),
                detail: format!("Guest {index}"),
                tone: "info".to_owned(),
                timestamp_secs: index as u64,
                read: false,
                count: 1,
                muted: false,
            })
            .collect();
        db.queue_notifications(notifications)
            .expect("queue notifications");
        let mut likes = BTreeMap::new();
        likes.insert("youtube:v1".to_owned(), vec!["host".to_owned()]);
        db.queue_likes(likes).expect("queue likes");
        db.flush_pending().expect("flush");
        assert_eq!(
            db.load_history().expect("history").len(),
            MAX_HISTORY_ENTRIES
        );
        assert_eq!(
            db.load_notifications().expect("notifications").len(),
            MAX_NOTIFICATION_ENTRIES
        );
        assert_eq!(db.load_likes().expect("likes").len(), 1);
        db.flush_and_checkpoint().expect("checkpoint");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn waveform_blob_roundtrip_and_validation() {
        let peaks: Vec<f32> = (0..128)
            .map(|index| (index as f32 / 127.0).max(0.1))
            .collect();
        let blob = encode_waveform_blob(&peaks, 12.5).expect("encode");
        assert_eq!(blob.len(), 8 + 128);
        let decoded = decode_waveform_blob(&blob, 1234).expect("decode");
        assert_eq!(decoded.peaks.len(), 128);
        assert!((decoded.duration_secs - 12.5).abs() < 0.002);
        assert!(decode_waveform_blob(&blob[..blob.len() - 1], 1234).is_none());
        assert!(decode_waveform_blob(&[2u8; 136], 1234).is_none());
        let silent = [0.0_f32; 128];
        assert!(encode_waveform_blob(&silent, 10.0).is_err());
        let few_bins = [0.5_f32; 8];
        assert!(encode_waveform_blob(&few_bins, 10.0).is_err());
    }

    #[test]
    fn export_import_roundtrip_omits_paths_and_validates() {
        let (db, dir) = open_temp("export");
        let folder = sample_folder("folder");
        let track = sample_track("folder", "s1", "Song", "Artist");
        db.apply_scan_batch(&folder, &[track], &[], &[], &[], &[], "idle", None, Some(1))
            .expect("batch");
        let export = db.export_library(false, "0.1.2").expect("export");
        assert_eq!(export.format_version, 1);
        assert!(export.collection.folders[0].path.is_none());
        assert!(export.collection.tracks[0].path.is_none());
        let encoded = serde_json::to_value(&export).expect("serialize");
        assert!(encoded.to_string().contains("Song"));
        assert!(encoded.to_string().contains("bitrate_kbps"));
        assert!(!encoded.to_string().contains("/music/"));
        let (other, other_dir) = open_temp("import");
        let summary = other.import_library(&export, "replace").expect("import");
        assert_eq!(summary.tracks, 1);
        let imported = other
            .query_collection(&CollectionFilter {
                query: "Song".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("query");
        assert_eq!(imported.total, 1);
        assert_eq!(imported.items[0].bitrate_kbps, Some(900));
        assert_eq!(imported.items[0].sample_rate_hz, Some(44_100));
        assert_eq!(imported.items[0].bit_depth, Some(16));
        assert_eq!(imported.items[0].channels, Some(2));
        let mut bad = export.clone();
        bad.format_version = 99;
        assert!(other.import_library(&bad, "merge").is_err());
        let mut bad_quality = export.clone();
        bad_quality.collection.tracks[0].bit_depth = Some(0);
        assert!(other.import_library(&bad_quality, "merge").is_err());
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&other_dir);
    }

    #[test]
    fn analysis_and_waveform_rows_validate_file_size_and_clear_cache_resets_tracks() {
        let (db, dir) = open_temp("analyses");
        let folder = sample_folder("folder");
        let track = sample_track("folder", "s1", "Song", "Artist");
        db.apply_scan_batch(&folder, &[track], &[], &[], &[], &[], "idle", None, Some(1))
            .expect("batch");
        let data = TrackAnalysisData {
            file_size: 1000,
            duration_secs: 180.0,
            bpm: Some(120.0),
            style_tags: vec!["Electronic".to_owned()],
            source: "local+test".to_owned(),
            ..Default::default()
        };
        db.finish_collection_analysis("s1", &data).expect("finish");
        let stored = db
            .load_analysis("local", "s1", Some(1000))
            .expect("load")
            .expect("analysis");
        assert_eq!(stored.bpm, Some(120.0));
        assert!(
            db.load_analysis("local", "s1", Some(999))
                .expect("stale")
                .is_none()
        );
        let peaks: Vec<f32> = (0..128)
            .map(|index| (index as f32 / 127.0).max(0.1))
            .collect();
        db.store_waveform("local", "s1", 1000, &peaks, 180.0)
            .expect("store waveform");
        assert!(db.waveform_available("local", "s1", 1000));
        let decoded = db
            .load_waveform("local", "s1", 1000)
            .expect("load waveform")
            .expect("waveform");
        assert_eq!(decoded.peaks.len(), 128);
        let paths = StoragePaths {
            database_path: db.path().to_path_buf(),
            audio_dir: dir.join("audio"),
            thumbnail_dir: dir.join("thumbs"),
            lyrics_dir: dir.join("lyrics"),
            models_dir: dir.join("models"),
            analysis_dir: dir.join("analysis"),
        };
        fs::create_dir_all(&paths.audio_dir).expect("audio dir");
        fs::write(paths.audio_dir.join("cache.webm"), b"x").expect("cache file");
        let stats = db.storage_stats(&paths).expect("stats");
        assert!(stats.audio_cache_bytes >= 1);
        db.clear_cache("analyses", &paths).expect("clear analyses");
        assert!(
            db.load_analysis("local", "s1", Some(1000))
                .expect("load")
                .is_none()
        );
        let after_clear = db
            .load_tracks()
            .expect("tracks")
            .into_iter()
            .find(|row| row.source_id == "s1")
            .expect("s1");
        assert_eq!(after_clear.analysis_state, "unanalyzed");
        assert_eq!(after_clear.analysis_error, None);
        assert!(db.load_analysis_jobs().expect("jobs").is_empty());
        db.clear_cache("waveforms", &paths)
            .expect("clear waveforms");
        assert!(!db.waveform_available("local", "s1", 1000));
        db.clear_cache("audio", &paths).expect("clear audio");
        assert!(!paths.audio_dir.join("cache.webm").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn inference_cache_roundtrip_and_lru_eviction() {
        let (db, dir) = open_temp("inference");
        db.put_inference_cache("fp", "rhythm", "v1", "p1", b"hello")
            .expect("put");
        assert_eq!(
            db.get_inference_cache("fp", "rhythm", "v1", "p1")
                .expect("get"),
            Some(b"hello".to_vec())
        );
        assert!(
            db.get_inference_cache("fp", "style", "v1", "p1")
                .expect("miss")
                .is_none()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn on_demand_reset_clears_jobs_resets_states_and_resets_saf_metadata_once() {
        let (db, dir) = open_temp("on-demand-reset");
        let tree_folder = FolderRow {
            id: "tree-folder".to_owned(),
            path: "content://example/tree/music".to_owned(),
            name: "Music".to_owned(),
            added_at_secs: 1,
            last_scanned_secs: None,
            scan_state: "idle".to_owned(),
            scan_checkpoint: None,
            location_kind: "tree".to_owned(),
            tree_uri: Some("content://example/tree/music".to_owned()),
            available: true,
        };
        let path_folder = sample_folder("path-folder");
        db.upsert_folder(&tree_folder).expect("tree folder");
        db.upsert_folder(&path_folder).expect("path folder");

        let pending_path = sample_track("path-folder", "p1", "Pending", "Artist");
        let mut failed_tree = sample_track("tree-folder", "t1", "Failed", "Artist");
        failed_tree.path.clear();
        failed_tree.location_kind = "tree".to_owned();
        failed_tree.tree_uri = tree_folder.tree_uri.clone();
        failed_tree.document_id = Some("doc-1".to_owned());
        failed_tree.analysis_state = "failed".to_owned();
        failed_tree.analysis_error = Some("old failure".to_owned());
        let mut done_tree = sample_track("tree-folder", "t2", "Done", "Artist");
        done_tree.path.clear();
        done_tree.location_kind = "tree".to_owned();
        done_tree.tree_uri = tree_folder.tree_uri.clone();
        done_tree.document_id = Some("doc-2".to_owned());
        done_tree.analysis_state = "done".to_owned();
        done_tree.analyzed_at_secs = Some(5);
        let mut unanalyzed_tree = sample_track("tree-folder", "t3", "Unanalyzed", "Artist");
        unanalyzed_tree.path.clear();
        unanalyzed_tree.location_kind = "tree".to_owned();
        unanalyzed_tree.tree_uri = tree_folder.tree_uri.clone();
        unanalyzed_tree.document_id = Some("doc-3".to_owned());
        unanalyzed_tree.analysis_state = "unanalyzed".to_owned();
        db.apply_scan_batch(
            &tree_folder,
            &[pending_path, failed_tree, done_tree, unanalyzed_tree],
            &[],
            &[],
            &[],
            &[],
            "idle",
            None,
            Some(10),
        )
        .expect("seed tracks");
        for source_id in ["p1", "t1"] {
            db.upsert_analysis_job(&AnalysisJobRow {
                source_id: source_id.to_owned(),
                priority: 1,
                force: true,
                attempts: 0,
                enqueued_at_secs: 1,
            })
            .expect("seed job");
        }
        assert_eq!(db.get_meta("saf_metadata_reset_v1").expect("meta"), None);
        db.reset_collection_analysis_to_on_demand(true)
            .expect("reset");
        assert_eq!(
            db.get_meta("saf_metadata_reset_v1")
                .expect("meta")
                .as_deref(),
            Some("1")
        );
        assert!(db.load_analysis_jobs().expect("jobs").is_empty());
        let tracks = db.load_tracks().expect("tracks");
        let p1 = tracks.iter().find(|row| row.source_id == "p1").expect("p1");
        assert_eq!(p1.analysis_state, "unanalyzed");
        assert_eq!(p1.analysis_error, None);
        assert!(p1.metadata_probed);
        let t1 = tracks.iter().find(|row| row.source_id == "t1").expect("t1");
        assert_eq!(t1.analysis_state, "unanalyzed");
        assert_eq!(t1.analysis_error, None);
        assert!(!t1.metadata_probed);
        let t2 = tracks.iter().find(|row| row.source_id == "t2").expect("t2");
        assert_eq!(t2.analysis_state, "done");
        assert!(t2.metadata_probed);
        let t3 = tracks.iter().find(|row| row.source_id == "t3").expect("t3");
        assert_eq!(t3.analysis_state, "unanalyzed");
        assert!(!t3.metadata_probed);

        // A second reset without the one-time flag leaves metadata_probed intact.
        db.update_track_analysis_state("t1", "failed", Some("again"), None)
            .expect("fail again");
        db.upsert_analysis_job(&AnalysisJobRow {
            source_id: "t1".to_owned(),
            priority: 0,
            force: false,
            attempts: 0,
            enqueued_at_secs: 1,
        })
        .expect("job again");
        let mut t1 = db
            .load_tracks()
            .expect("tracks")
            .into_iter()
            .find(|row| row.source_id == "t1")
            .expect("t1");
        t1.metadata_probed = true;
        t1.title = "Updated Metadata Title".to_owned();
        t1.artist = Some("Updated Artist".to_owned());
        db.update_track_metadata_batch(&[t1])
            .expect("persist metadata batch");
        let queried = db
            .query_collection(&CollectionFilter {
                query: "Updated".to_owned(),
                limit: 10,
                ..CollectionFilter::default()
            })
            .expect("query");
        assert_eq!(queried.total, 1);
        assert_eq!(queried.items[0].title, "Updated Metadata Title");
        assert!(queried.items[0].metadata_probed);
        db.reset_collection_analysis_to_on_demand(false)
            .expect("second reset");
        assert!(db.load_analysis_jobs().expect("jobs").is_empty());
        let tracks = db.load_tracks().expect("tracks");
        let t1 = tracks.iter().find(|row| row.source_id == "t1").expect("t1");
        assert_eq!(t1.analysis_state, "unanalyzed");
        assert_eq!(t1.analysis_error, None);
        assert!(t1.metadata_probed);
        assert_eq!(t1.title, "Updated Metadata Title");
        let _ = fs::remove_dir_all(&dir);
    }
}
