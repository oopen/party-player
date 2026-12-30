//! Persistent local music collection (Sounds / Collection).
//!
//! The Master keeps a host-only index of user folders and scanned audio files in the
//! application data directory. Analysis summaries are persisted with the index and full
//! analysis sidecars are written only under the app-data analysis directory, never into the
//! user's music folders. Audio files are always identified by opaque `source_id` values so
//! host filesystem paths never leave Tauri IPC or reach guests.
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use party_analysis::TrackAnalysisData;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const COLLECTION_VERSION: u32 = 2;
const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "aac", "flac", "wav", "ogg", "opus", "webm", "mkv",
];
const MAX_COLLECTION_FILE_BYTES: u64 = 1 << 30;
const MAX_TITLE_CHARS: usize = 300;
const MAX_ARTIST_CHARS: usize = 200;
const PROGRESS_EMIT_DELTA: f32 = 0.05;
const LOCATION_PATH: &str = "path";
const LOCATION_TREE: &str = "tree";

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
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
            }
            index.version = COLLECTION_VERSION;
            Some(index)
        }
        COLLECTION_VERSION => Some(index),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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
    pub available: bool,
    pub added_at_secs: u64,
    pub last_scanned_secs: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CollectionTrackDto {
    pub key: String,
    pub provider: String,
    pub source_id: String,
    pub title: String,
    pub artist: Option<String>,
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
    pub path: PathBuf,
    pub title: String,
    pub artist: Option<String>,
    pub force: bool,
    pub store_sidecar: PathBuf,
}

#[derive(Clone, Debug)]
struct QueuedJob {
    source_id: String,
    force: bool,
}

#[derive(Debug, Default)]
struct CollectionInner {
    index_path: Option<PathBuf>,
    store_dir: Option<PathBuf>,
    index: CollectionIndex,
    jobs: VecDeque<QueuedJob>,
    progress: HashMap<String, CollectionProgressDto>,
    configured: bool,
}

pub struct CollectionManager {
    inner: Mutex<CollectionInner>,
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
        }
    }

    pub fn configure(&self, index_path: PathBuf, store_dir: PathBuf) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        inner.index_path = Some(index_path.clone());
        inner.store_dir = Some(store_dir.clone());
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
        // A crash can interrupt an in-flight analysis; resume pending jobs on startup.
        let mut resume_ids = Vec::new();
        for track in &mut inner.index.tracks {
            if track.analysis_state == "analyzing" {
                track.analysis_state = "pending".to_owned();
            }
            if track.analysis_state == "pending" {
                resume_ids.push(track.source_id.clone());
            }
        }
        for source_id in resume_ids {
            enqueue_job_locked(&mut inner, source_id, false);
        }
        self.persist_locked(&inner)
    }

    pub fn snapshot(&self) -> CollectionSnapshotDto {
        let Ok(inner) = self.inner.lock() else {
            return CollectionSnapshotDto {
                folders: Vec::new(),
                tracks: Vec::new(),
                pending_count: 0,
                analyzing_count: 0,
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
                if analysis_state == "done" {
                    *analyzed_by_folder.entry(&track.folder_id).or_default() += 1;
                } else if analysis_state == "failed" {
                    *failed_by_folder.entry(&track.folder_id).or_default() += 1;
                } else {
                    *pending_by_folder.entry(&track.folder_id).or_default() += 1;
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
                        if is_tree {
                            "Audio analysis is not available for SAF folders yet.".to_owned()
                        } else {
                            "Analysis failed. Try reanalyzing this track.".to_owned()
                        }
                    }),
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
                    available: if is_tree {
                        folder.available
                    } else {
                        Path::new(&folder.path).is_dir()
                    },
                    added_at_secs: folder.added_at_secs,
                    last_scanned_secs: folder.last_scanned_secs,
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
        CollectionSnapshotDto {
            folders,
            tracks,
            pending_count,
            analyzing_count,
        }
    }

    pub fn add_folder(&self, raw_path: &str) -> Result<(), String> {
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
        let scanned = scan_audio_entries(&canonical)?;
        let scanned_at = now_secs();
        let folder_name = canonical
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Music folder")
            .to_owned();

        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        if !inner.configured {
            return Err("Collection storage is not initialized.".to_owned());
        }
        let store_dir = inner
            .store_dir
            .clone()
            .ok_or_else(|| "Collection storage is not initialized.".to_owned())?;

        if let Some(index) = inner
            .index
            .folders
            .iter()
            .position(|folder| folder.id == folder_id)
        {
            inner.index.folders[index].path = canonical_text.clone();
            inner.index.folders[index].name = folder_name;
            inner.index.folders[index].last_scanned_secs = Some(scanned_at);
            inner.index.folders[index].location_kind = LOCATION_PATH.to_owned();
            inner.index.folders[index].tree_uri = None;
            inner.index.folders[index].available = true;
        } else {
            inner.index.folders.push(CollectionFolderRecord {
                id: folder_id.clone(),
                path: canonical_text.clone(),
                name: folder_name,
                added_at_secs: scanned_at,
                last_scanned_secs: Some(scanned_at),
                location_kind: LOCATION_PATH.to_owned(),
                tree_uri: None,
                available: true,
            });
        }

        let folder_paths: HashMap<String, PathBuf> = inner
            .index
            .folders
            .iter()
            .map(|folder| (folder.id.clone(), PathBuf::from(&folder.path)))
            .collect();
        let mut scanned_paths: HashSet<String> = HashSet::new();
        for file in scanned {
            let claimed_from_ancestor = inner
                .index
                .tracks
                .iter()
                .find(|track| track.source_id == file.source_id)
                .and_then(|track| folder_paths.get(&track.folder_id))
                .is_some_and(|other| other != &canonical && canonical.starts_with(other));
            if !claimed_from_ancestor
                && inner
                    .index
                    .tracks
                    .iter()
                    .any(|track| track.source_id == file.source_id && track.folder_id != folder_id)
            {
                continue;
            }
            scanned_paths.insert(file.path_text.clone());
            let existing = inner
                .index
                .tracks
                .iter()
                .position(|track| track.source_id == file.source_id);
            if let Some(index) = existing {
                let source_id = file.source_id.clone();
                let mut job: Option<(String, bool)> = None;
                {
                    let track = &mut inner.index.tracks[index];
                    let content_changed = track.file_size != file.file_size
                        || track.modified_secs != file.modified_secs
                        || track.path != file.path_text;
                    track.folder_id = folder_id.clone();
                    track.path = file.path_text.clone();
                    track.location_kind = LOCATION_PATH.to_owned();
                    track.tree_uri = None;
                    track.document_id = None;
                    track.available = true;
                    track.file_name = file.file_name;
                    track.title = file.title;
                    track.artist = file.artist;
                    track.file_size = file.file_size;
                    track.modified_secs = file.modified_secs;
                    if content_changed {
                        track.analysis = None;
                        track.analyzed_at_secs = None;
                        track.duration_secs = file.duration_secs;
                    } else if track.duration_secs.is_none() {
                        track.duration_secs = file.duration_secs;
                    }
                    let needs_analysis = content_changed
                        || track.analysis.is_none()
                        || track.analysis_state != "done";
                    if needs_analysis {
                        track.analysis_state = "pending".to_owned();
                        job = Some((source_id, content_changed));
                    }
                }
                if let Some((source_id, force)) = job {
                    enqueue_job_locked(&mut inner, source_id, force);
                }
            } else {
                let source_id = file.source_id.clone();
                inner.index.tracks.push(CollectionTrackRecord {
                    source_id,
                    folder_id: folder_id.clone(),
                    path: file.path_text,
                    file_name: file.file_name,
                    title: file.title,
                    artist: file.artist,
                    file_size: file.file_size,
                    modified_secs: file.modified_secs,
                    added_at_secs: scanned_at,
                    duration_secs: file.duration_secs,
                    analysis: None,
                    analysis_state: "pending".to_owned(),
                    analyzed_at_secs: None,
                    location_kind: LOCATION_PATH.to_owned(),
                    tree_uri: None,
                    document_id: None,
                    available: true,
                });
                enqueue_job_locked(&mut inner, file.source_id, false);
            }
        }

        let mut removed_ids = Vec::new();
        inner.index.tracks.retain(|track| {
            if track.folder_id == folder_id && !scanned_paths.contains(&track.path) {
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
                let _ = fs::remove_file(local_sidecar_path(&store_dir, source_id));
            }
        }
        self.persist_locked(&inner)?;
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

        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        if !inner.configured {
            return Err("Collection storage is not initialized.".to_owned());
        }
        let store_dir = inner
            .store_dir
            .clone()
            .ok_or_else(|| "Collection storage is not initialized.".to_owned())?;

        if let Some(index) = inner
            .index
            .folders
            .iter()
            .position(|folder| folder.id == folder_id)
        {
            inner.index.folders[index].path = tree_uri.to_owned();
            inner.index.folders[index].name = folder_name;
            inner.index.folders[index].last_scanned_secs = Some(scanned_at);
            inner.index.folders[index].location_kind = LOCATION_TREE.to_owned();
            inner.index.folders[index].tree_uri = Some(tree_uri.to_owned());
            inner.index.folders[index].available = true;
        } else {
            inner.index.folders.push(CollectionFolderRecord {
                id: folder_id.clone(),
                path: tree_uri.to_owned(),
                name: folder_name,
                added_at_secs: scanned_at,
                last_scanned_secs: Some(scanned_at),
                location_kind: LOCATION_TREE.to_owned(),
                tree_uri: Some(tree_uri.to_owned()),
                available: true,
            });
        }

        let mut scanned_ids: HashSet<String> = HashSet::new();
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
            let (fallback_title, fallback_artist) = metadata_from_filename(Path::new(display_name));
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
            let existing = inner
                .index
                .tracks
                .iter()
                .position(|track| track.source_id == source_id);
            if let Some(index) = existing {
                let track = &mut inner.index.tracks[index];
                let content_changed = track.file_size != entry.file_size
                    || track.modified_secs != entry.modified_secs
                    || track.file_name != display_name
                    || track.tree_uri.as_deref() != Some(tree_uri)
                    || track.document_id.as_deref() != Some(document_id)
                    || track.location_kind != LOCATION_TREE;
                track.folder_id = folder_id.clone();
                track.path.clear();
                track.location_kind = LOCATION_TREE.to_owned();
                track.tree_uri = Some(tree_uri.to_owned());
                track.document_id = Some(document_id.to_owned());
                track.available = true;
                track.file_name = display_name.to_owned();
                track.title = title;
                track.artist = artist;
                track.file_size = entry.file_size;
                track.modified_secs = entry.modified_secs;
                if content_changed {
                    track.analysis = None;
                    track.analyzed_at_secs = None;
                    track.duration_secs = entry.duration_secs;
                    track.analysis_state = "failed".to_owned();
                } else if track.duration_secs.is_none() {
                    track.duration_secs = entry.duration_secs;
                }
            } else {
                inner.index.tracks.push(CollectionTrackRecord {
                    source_id,
                    folder_id: folder_id.clone(),
                    path: String::new(),
                    file_name: display_name.to_owned(),
                    title,
                    artist,
                    file_size: entry.file_size,
                    modified_secs: entry.modified_secs,
                    added_at_secs: scanned_at,
                    duration_secs: entry.duration_secs,
                    analysis: None,
                    // Streaming analysis for SAF descriptors is not wired into the path-based
                    // analysis engine yet; keep the track playable and metadata-visible.
                    analysis_state: "failed".to_owned(),
                    analyzed_at_secs: None,
                    location_kind: LOCATION_TREE.to_owned(),
                    tree_uri: Some(tree_uri.to_owned()),
                    document_id: Some(document_id.to_owned()),
                    available: true,
                });
            }
        }

        let mut removed_ids = Vec::new();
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
                let _ = fs::remove_file(local_sidecar_path(&store_dir, source_id));
            }
        }
        self.persist_locked(&inner)?;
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
        for track in &mut inner.index.tracks {
            if track.folder_id == folder_id
                && track.location_kind == LOCATION_TREE
                && track.available != available
            {
                track.available = available;
                changed = true;
            }
        }
        if changed {
            self.persist_locked(&inner)?;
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
        for track in &mut inner.index.tracks {
            if track.folder_id == folder_id && track.available {
                track.available = false;
                changed = true;
            }
        }
        if changed {
            self.persist_locked(&inner)?;
        }
        Ok(true)
    }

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
        inner
            .index
            .tracks
            .retain(|track| track.folder_id != folder_id);
        inner
            .jobs
            .retain(|job| !removed_ids.contains(&job.source_id));
        for source_id in &removed_ids {
            inner.progress.remove(source_id);
            if let Some(dir) = &store_dir {
                let _ = fs::remove_file(local_sidecar_path(dir, source_id));
            }
        }
        self.persist_locked(&inner)
    }

    pub fn reanalyze(&self, source_ids: Option<Vec<String>>) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Collection lock is poisoned.".to_owned())?;
        let wanted: Option<HashSet<String>> = source_ids.map(|ids| ids.into_iter().collect());
        if wanted.as_ref().is_some_and(HashSet::is_empty) {
            return Err("Select at least one track to reanalyze.".to_owned());
        }
        let mut matched = 0usize;
        let mut pending_jobs = Vec::new();
        for track in &mut inner.index.tracks {
            if let Some(wanted_set) = wanted.as_ref()
                && !wanted_set.contains(&track.source_id)
            {
                continue;
            }
            matched += 1;
            if track.location_kind == LOCATION_TREE || !Path::new(&track.path).is_file() {
                track.analysis_state = "failed".to_owned();
                continue;
            }
            track.analysis_state = "pending".to_owned();
            pending_jobs.push(track.source_id.clone());
        }
        if wanted.is_some() && matched == 0 {
            return Err("The selected tracks are not in the collection.".to_owned());
        }
        for source_id in pending_jobs {
            enqueue_job_locked(&mut inner, source_id, true);
        }
        self.persist_locked(&inner)
    }

    pub fn claim_next_job(&self) -> Option<CollectionJob> {
        let mut inner = self.inner.lock().ok()?;
        let mut claimed = None;
        let mut changed = false;
        while let Some(queued) = inner.jobs.pop_front() {
            let Some(index) = inner
                .index
                .tracks
                .iter()
                .position(|track| track.source_id == queued.source_id)
            else {
                continue;
            };
            if inner.index.tracks[index].location_kind == LOCATION_TREE {
                inner.index.tracks[index].analysis_state = "failed".to_owned();
                inner.progress.remove(&queued.source_id);
                changed = true;
                continue;
            }
            let path = PathBuf::from(&inner.index.tracks[index].path);
            if !path.is_file() {
                inner.index.tracks[index].analysis_state = "failed".to_owned();
                inner.progress.remove(&queued.source_id);
                changed = true;
                continue;
            }
            let Some(store_dir) = inner.store_dir.clone() else {
                break;
            };
            let track = &inner.index.tracks[index];
            let source_id = track.source_id.clone();
            let job = CollectionJob {
                source_id: source_id.clone(),
                path,
                title: track.title.clone(),
                artist: track.artist.clone(),
                force: queued.force,
                store_sidecar: local_sidecar_path(&store_dir, &source_id),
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
        if changed {
            let _ = self.persist_locked(&inner);
        }
        claimed
    }

    pub fn requeue_job(&self, job: CollectionJob) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.progress.remove(&job.source_id);
            inner
                .jobs
                .retain(|queued| queued.source_id != job.source_id);
            inner.jobs.push_front(QueuedJob {
                source_id: job.source_id,
                force: job.force,
            });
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
        let Some(track) = inner
            .index
            .tracks
            .iter_mut()
            .find(|track| track.source_id == source_id)
        else {
            if let Some(dir) = &inner.store_dir {
                let _ = fs::remove_file(local_sidecar_path(dir, source_id));
            }
            return Ok(());
        };
        match result {
            Ok(data) => {
                if data.duration_secs.is_finite() && data.duration_secs > 0.0 {
                    track.duration_secs = Some(data.duration_secs);
                }
                track.analysis = Some(CollectionAnalysisSummary::from_analysis(&data));
                track.analysis_state = "done".to_owned();
                track.analyzed_at_secs = Some(now_secs());
            }
            Err(_) => {
                track.analysis_state = "failed".to_owned();
            }
        }
        self.persist_locked(&inner)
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

    fn persist_locked(&self, inner: &CollectionInner) -> Result<(), String> {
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

fn enqueue_job_locked(inner: &mut CollectionInner, source_id: String, force: bool) {
    if let Some(existing) = inner
        .jobs
        .iter_mut()
        .find(|queued| queued.source_id == source_id)
    {
        existing.force |= force;
    } else {
        inner.jobs.push_back(QueuedJob { source_id, force });
    }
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

struct ScannedFile {
    path_text: String,
    file_name: String,
    title: String,
    artist: Option<String>,
    file_size: u64,
    modified_secs: u64,
    duration_secs: Option<f64>,
    source_id: String,
}

fn scan_audio_entries(root: &Path) -> Result<Vec<ScannedFile>, String> {
    let files = scan_audio_files(root)?;
    let mut entries = Vec::with_capacity(files.len());
    for path in files {
        let (file_size, modified_secs) = fs::metadata(&path)
            .map(|metadata| {
                let modified = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs())
                    .unwrap_or(0);
                (metadata.len(), modified)
            })
            .unwrap_or((0, 0));
        let path_text = path.to_string_lossy().to_string();
        let (title, artist, duration_secs) = extract_audio_metadata(&path);
        entries.push(ScannedFile {
            source_id: hash_id("file", &path_text, 32),
            path_text,
            file_name: path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Untitled")
                .to_owned(),
            title,
            artist,
            file_size,
            modified_secs,
            duration_secs,
        });
    }
    Ok(entries)
}

fn scan_audio_files(root: &Path) -> Result<Vec<PathBuf>, String> {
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

fn extract_audio_metadata(path: &Path) -> (String, Option<String>, Option<f64>) {
    let (fallback_title, fallback_artist) = metadata_from_filename(path);
    let mut title = fallback_title;
    let mut artist = fallback_artist;
    let mut duration = None;
    let parsed = std::panic::catch_unwind(|| lofty::read_from_path(path));
    if let Ok(Ok(tagged)) = parsed {
        use lofty::file::{AudioFile, TaggedFileExt};
        use lofty::tag::Accessor as _;
        let seconds = tagged.properties().duration().as_secs_f64();
        if seconds.is_finite() && seconds > 0.0 {
            duration = Some(seconds);
        }
        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            if let Some(value) = tag
                .title()
                .as_deref()
                .and_then(|text| clean_metadata_text(text, MAX_TITLE_CHARS))
            {
                title = value;
            }
            if let Some(value) = tag
                .artist()
                .as_deref()
                .and_then(|text| clean_metadata_text(text, MAX_ARTIST_CHARS))
            {
                artist = Some(value);
            }
        }
    }
    (title, artist, duration)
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
        analysis.file_size = job.path.metadata().expect("metadata").len();
        manager
            .finish_job(&source_id, Ok(analysis))
            .expect("finish job");
        let done = manager.snapshot();
        assert_eq!(done.tracks[0].analysis_state, "done");
        assert_eq!(done.tracks[0].bpm, Some(124.0));
        assert_eq!(done.tracks[0].style_tags, vec!["Electronic".to_owned()]);

        // Reopening the persisted index keeps analysis and does not requeue analyzed tracks.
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

        // Re-authorizing the same tree updates availability and preserves the cached source id.
        manager
            .set_tree_folder_available(&folder_id, true)
            .expect("restore");
        assert!(manager.local_source_for(&track.source_id).is_some());
        manager.remove_folder(&folder_id).expect("remove");
        assert!(manager.snapshot().folders.is_empty());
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
}
