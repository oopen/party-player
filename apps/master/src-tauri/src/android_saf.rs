//! Android Storage Access Framework collection bridge.
//!
//! The Kotlin `SafPlugin` owns the system tree picker, persisted URI permission and batched
//! `DocumentsContract` enumeration; this module wraps those calls for `CollectionManager` and
//! exposes direct read-only descriptor readers without copying files into app storage.

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

#[cfg(not(target_os = "android"))]
use crate::collection::TreeDocumentEntry;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PickedTree {
    pub(crate) tree_uri: String,
    pub(crate) display_name: String,
}

/// Registers the Android SAF mobile plugin. A no-op on desktop.
pub(crate) fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    #[cfg(target_os = "android")]
    {
        imp::plugin()
    }
    #[cfg(not(target_os = "android"))]
    {
        tauri::plugin::Builder::new("android-saf").build()
    }
}

#[cfg(not(target_os = "android"))]
pub(crate) fn pick_tree() -> Result<Option<PickedTree>, String> {
    Err("Android folder picker is only available on Android.".to_owned())
}

#[cfg(not(target_os = "android"))]
pub(crate) fn scan_tree(_tree_uri: &str) -> Result<Vec<TreeDocumentEntry>, String> {
    Err("Android document trees are only available on Android.".to_owned())
}

#[cfg(not(target_os = "android"))]
pub(crate) fn has_tree_permission(_tree_uri: &str) -> Result<bool, String> {
    Ok(false)
}

#[cfg(not(target_os = "android"))]
pub(crate) fn release_tree(_tree_uri: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(not(target_os = "android"))]
pub(crate) fn streaming_input(
    _tree_uri: String,
    _document_id: String,
    _file_name: &str,
    _file_size: Option<u64>,
) -> Result<party_audio::StreamingInput, String> {
    Err("Android SAF playback is only available on Android.".to_owned())
}

#[cfg(target_os = "android")]
pub(crate) use imp::{has_tree_permission, pick_tree, release_tree, scan_tree, streaming_input};

#[cfg(target_os = "android")]
mod imp {
    use std::fs::File;
    use std::io::{Cursor, Seek, SeekFrom};
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};

    use serde::Deserialize;
    use serde_json::{Value, json};
    use tauri::Wry;
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};

    use super::PickedTree;
    use crate::collection::TreeDocumentEntry;

    static HANDLE: OnceLock<Mutex<Option<PluginHandle<Wry>>>> = OnceLock::new();
    const MAX_SCAN_BATCHES: usize = 512;
    const MAX_SCAN_ENTRIES: usize = 10_000;

    fn handle_slot() -> &'static Mutex<Option<PluginHandle<Wry>>> {
        HANDLE.get_or_init(|| Mutex::new(None))
    }

    pub(super) fn plugin() -> TauriPlugin<Wry> {
        Builder::new("android-saf")
            .setup(|_app, api| {
                let handle = api.register_android_plugin("app.partyplayer.master", "SafPlugin")?;
                let mut guard = handle_slot()
                    .lock()
                    .map_err(|_| std::io::Error::other("android SAF bridge lock poisoned"))?;
                *guard = Some(handle);
                Ok(())
            })
            .build()
    }

    fn handle() -> Result<PluginHandle<Wry>, String> {
        handle_slot()
            .lock()
            .map_err(|_| "Android SAF bridge lock is poisoned.".to_owned())?
            .clone()
            .ok_or_else(|| "Android SAF plugin is not initialized.".to_owned())
    }

    #[derive(Debug, Deserialize)]
    struct PickTreeResponse {
        #[serde(default)]
        cancelled: bool,
        #[serde(default)]
        uri: Option<String>,
        #[serde(default)]
        name: Option<String>,
    }

    #[derive(Clone, Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct KotlinSafEntry {
        document_id: String,
        #[serde(default)]
        display_name: String,
        #[serde(default)]
        mime_type: String,
        #[serde(default)]
        size: u64,
        #[serde(default)]
        last_modified_secs: u64,
    }

    #[derive(Debug, Deserialize)]
    struct ScanTreeResponse {
        #[serde(default)]
        cursor: Option<String>,
        #[serde(default)]
        done: bool,
        #[serde(default)]
        entries: Vec<KotlinSafEntry>,
        #[serde(default)]
        error: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    struct OpenFdResponse {
        token: String,
        path: String,
    }

    #[derive(Debug, Deserialize)]
    struct PermissionResponse {
        granted: bool,
    }

    pub(crate) fn pick_tree() -> Result<Option<PickedTree>, String> {
        let handle = handle()?;
        let response: PickTreeResponse = handle
            .run_mobile_plugin("pickTree", json!({}))
            .map_err(|error| format!("Could not open the system folder picker: {error}"))?;
        if response.cancelled {
            return Ok(None);
        }
        let tree_uri = response
            .uri
            .map(|uri| uri.trim().to_owned())
            .filter(|uri| !uri.is_empty())
            .ok_or_else(|| "The folder picker did not return a document tree.".to_owned())?;
        let display_name = response
            .name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Music folder".to_owned());
        Ok(Some(PickedTree {
            tree_uri,
            display_name,
        }))
    }

    pub(crate) fn scan_tree(tree_uri: &str) -> Result<Vec<TreeDocumentEntry>, String> {
        let handle = handle()?;
        let mut cursor: Option<String> = None;
        let mut entries = Vec::new();
        for _ in 0..MAX_SCAN_BATCHES {
            let payload = match cursor.as_deref() {
                Some(cursor) => json!({ "treeUri": tree_uri, "cursor": cursor }),
                None => json!({ "treeUri": tree_uri }),
            };
            let response: ScanTreeResponse = handle
                .run_mobile_plugin("scanTree", payload)
                .map_err(|error| format!("Could not scan the selected folder: {error}"))?;
            if let Some(error) = response.error {
                return Err(error);
            }
            for entry in response.entries {
                if entries.len() >= MAX_SCAN_ENTRIES {
                    break;
                }
                let display_name = entry.display_name.trim().to_owned();
                if display_name.is_empty() {
                    continue;
                }
                let (title, artist, duration_secs) =
                    match read_document_metadata(tree_uri, &entry.document_id) {
                        Ok(metadata) => metadata,
                        Err(error) if is_permission_error(&error) => return Err(error),
                        Err(_) => (None, None, None),
                    };
                entries.push(TreeDocumentEntry {
                    document_id: entry.document_id,
                    display_name,
                    mime_type: entry.mime_type,
                    file_size: entry.size,
                    modified_secs: entry.last_modified_secs,
                    title,
                    artist,
                    duration_secs,
                });
            }
            if response.done {
                return Ok(entries);
            }
            match response.cursor {
                Some(next) if !next.is_empty() => cursor = Some(next),
                _ => {
                    return Err("The folder scan ended without a continuation cursor.".to_owned());
                }
            }
            if entries.len() >= MAX_SCAN_ENTRIES {
                break;
            }
        }
        Err("The selected folder contains too many entries to scan safely.".to_owned())
    }

    pub(crate) fn has_tree_permission(tree_uri: &str) -> Result<bool, String> {
        let handle = handle()?;
        let response: PermissionResponse = handle
            .run_mobile_plugin("hasTreePermission", json!({ "treeUri": tree_uri }))
            .map_err(|error| format!("Could not verify folder permission: {error}"))?;
        Ok(response.granted)
    }

    pub(crate) fn release_tree(tree_uri: &str) -> Result<(), String> {
        let handle = handle()?;
        let _: Value = handle
            .run_mobile_plugin("releaseTree", json!({ "treeUri": tree_uri }))
            .map_err(|error| format!("Could not release folder permission: {error}"))?;
        Ok(())
    }

    fn open_document_fd(tree_uri: &str, document_id: &str) -> Result<File, String> {
        let handle = handle()?;
        let response: OpenFdResponse = handle
            .run_mobile_plugin(
                "openDocumentFd",
                json!({ "treeUri": tree_uri, "documentId": document_id }),
            )
            .map_err(|error| {
                let message = error.to_string();
                if is_permission_error(&message) {
                    "Folder access was revoked. Pick the folder again to re-authorize it."
                        .to_owned()
                } else if message.to_ascii_lowercase().contains("not found")
                    || message.to_ascii_lowercase().contains("does not exist")
                {
                    "This document is no longer available in the selected folder.".to_owned()
                } else {
                    format!("Could not open the document for direct reading: {message}")
                }
            })?;
        // The workspace forbids `unsafe`, so the Kotlin plugin keeps the detached
        // ParcelFileDescriptor alive and returns its `/proc/self/fd/<n>` path. Opening that
        // procfs entry yields an independent owned std::fs::File; the Kotlin descriptor is then
        // released immediately while Rust keeps reading the same inode directly (no copy).
        let open_result = File::open(&response.path);
        let _ = handle
            .run_mobile_plugin::<Value>("releaseDocumentFd", json!({ "token": response.token }));
        let mut file = open_result.map_err(|error| {
            format!(
                "This storage provider is not seekable or could not be opened for direct reading: {error}"
            )
        })?;
        if let Err(error) = file.seek(SeekFrom::Current(0)) {
            return Err(format!(
                "This storage provider is not seekable and is not supported for direct playback: {error}"
            ));
        }
        Ok(file)
    }

    fn is_permission_error(message: &str) -> bool {
        let lower = message.to_ascii_lowercase();
        lower.contains("revoked")
            || lower.contains("securityexception")
            || lower.contains("permission")
    }

    fn read_document_metadata(
        tree_uri: &str,
        document_id: &str,
    ) -> Result<(Option<String>, Option<String>, Option<f64>), String> {
        let mut file = open_document_fd(tree_uri, document_id)?;
        let parsed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lofty::read_from(&mut file)));
        let Ok(Ok(tagged)) = parsed else {
            return Ok((None, None, None));
        };
        use lofty::file::{AudioFile, TaggedFileExt};
        use lofty::tag::Accessor as _;
        let mut duration = None;
        let seconds = tagged.properties().duration().as_secs_f64();
        if seconds.is_finite() && seconds > 0.0 {
            duration = Some(seconds);
        }
        let mut title = None;
        let mut artist = None;
        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            title = tag.title().map(|value| value.trim().to_owned());
            artist = tag.artist().map(|value| value.trim().to_owned());
        }
        Ok((
            title.filter(|value| !value.is_empty()),
            artist.filter(|value| !value.is_empty()),
            duration,
        ))
    }

    pub(crate) fn streaming_input(
        tree_uri: String,
        document_id: String,
        file_name: &str,
        file_size: Option<u64>,
    ) -> Result<party_audio::StreamingInput, String> {
        // Fail fast if the document is missing, revoked or non-seekable.
        {
            let file = open_document_fd(&tree_uri, &document_id)?;
            drop(file);
        }
        let extension = std::path::Path::new(file_name)
            .extension()
            .and_then(|value| value.to_str())
            .map(|value| value.to_ascii_lowercase());
        let reopen_tree = tree_uri.clone();
        let reopen_document = document_id.clone();
        let open = move || -> party_audio::StreamReader {
            match open_document_fd(&reopen_tree, &reopen_document) {
                Ok(file) => Box::new(file),
                Err(error) => {
                    eprintln!("SAF document reopen failed: {error}");
                    Box::new(Cursor::new(Vec::new()))
                }
            }
        };
        Ok(party_audio::StreamingInput::new(
            PathBuf::from(format!("saf:{document_id}")),
            extension,
            file_size,
            open,
        ))
    }
}
