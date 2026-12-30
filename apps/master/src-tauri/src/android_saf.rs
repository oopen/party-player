//! Android Storage Access Framework collection bridge.
//!
//! The Kotlin `SafPlugin` owns the system tree picker, persisted URI permission and batched
//! `DocumentsContract` enumeration; this module wraps those calls for `CollectionManager` and
//! exposes direct read-only descriptor readers without copying files into app storage.

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

#[cfg(not(target_os = "android"))]
use crate::collection::TreeDocumentEntry;

const REVOKED_FOLDER_MESSAGE: &str =
    "Folder access was revoked. Pick the folder again to re-authorize it.";
const UNSUPPORTED_SCAN_MESSAGE: &str =
    "This storage provider does not support folder scanning. Pick a local folder instead.";
const PROVIDER_SCAN_MESSAGE: &str =
    "The storage provider could not read this folder. Try again or choose another folder.";
const PROVIDER_OPEN_MESSAGE: &str = "The storage provider could not open this document.";
const UNSUPPORTED_OPEN_MESSAGE: &str =
    "This storage provider does not support opening this document. Pick a local folder instead.";
const MISSING_DOCUMENT_MESSAGE: &str =
    "This document is no longer available in the selected folder.";
const PERSISTABLE_UNSUPPORTED_MESSAGE: &str =
    "This storage provider does not support keeping folder access. Pick another folder.";
const PICKER_PERMISSION_DENIED_MESSAGE: &str =
    "Folder access was denied. Choose a local storage folder and allow access.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SafErrorKind {
    Revoked,
    PermissionDenied,
    Unsupported,
    Provider,
    Missing,
    Other,
}

/// Classifies SAF bridge errors/codes without relying on a single ambiguous "permission" phrase.
fn classify_saf_error(code: Option<&str>, message: &str) -> SafErrorKind {
    let upper_code = code.unwrap_or("").trim().to_ascii_uppercase();
    let lower_message = message.to_ascii_lowercase();
    if upper_code.contains("REVOKED")
        || lower_message.contains("[permission_revoked]")
        || lower_message.contains("folder access was revoked")
        || lower_message.contains("revoked")
        || lower_message.contains("lost permission")
        || lower_message.contains("securityexception")
    {
        SafErrorKind::Revoked
    } else if upper_code.contains("UNSUPPORTED")
        || lower_message.contains("[persistable_unsupported]")
        || lower_message.contains("[scan_unsupported]")
        || lower_message.contains("does not support")
        || lower_message.contains("not supported")
        || lower_message.contains("unsupported")
    {
        SafErrorKind::Unsupported
    } else if upper_code == "PERMISSION_DENIED"
        || lower_message.contains("[permission_denied]")
        || lower_message.contains("permission was denied")
        || lower_message.contains("permission denied")
        || lower_message.contains("folder access was denied")
    {
        SafErrorKind::PermissionDenied
    } else if upper_code == "PROVIDER_ERROR"
        || lower_message.contains("[provider_error]")
        || lower_message.contains("provider_error")
        || lower_message.contains("storage provider")
    {
        SafErrorKind::Provider
    } else if upper_code == "DOCUMENT_MISSING"
        || lower_message.contains("[document_missing]")
        || lower_message.contains("document_missing")
        || lower_message.contains("no longer available")
        || lower_message.contains("not found")
        || lower_message.contains("does not exist")
    {
        SafErrorKind::Missing
    } else {
        SafErrorKind::Other
    }
}

fn map_scan_error(code: Option<&str>, message: &str) -> String {
    match classify_saf_error(code, message) {
        SafErrorKind::Revoked => REVOKED_FOLDER_MESSAGE.to_owned(),
        SafErrorKind::Unsupported => UNSUPPORTED_SCAN_MESSAGE.to_owned(),
        SafErrorKind::Provider => PROVIDER_SCAN_MESSAGE.to_owned(),
        SafErrorKind::PermissionDenied => PICKER_PERMISSION_DENIED_MESSAGE.to_owned(),
        SafErrorKind::Missing => MISSING_DOCUMENT_MESSAGE.to_owned(),
        SafErrorKind::Other => {
            let trimmed = message.trim();
            if trimmed.is_empty() {
                "Could not scan the selected folder.".to_owned()
            } else {
                trimmed.to_owned()
            }
        }
    }
}

fn map_open_error(message: &str) -> String {
    match classify_saf_error(None, message) {
        SafErrorKind::Revoked => REVOKED_FOLDER_MESSAGE.to_owned(),
        SafErrorKind::Unsupported => UNSUPPORTED_OPEN_MESSAGE.to_owned(),
        SafErrorKind::PermissionDenied => PICKER_PERMISSION_DENIED_MESSAGE.to_owned(),
        SafErrorKind::Missing => MISSING_DOCUMENT_MESSAGE.to_owned(),
        SafErrorKind::Provider | SafErrorKind::Other => PROVIDER_OPEN_MESSAGE.to_owned(),
    }
}

fn map_pick_error(message: &str) -> String {
    match classify_saf_error(None, message) {
        SafErrorKind::Unsupported => PERSISTABLE_UNSUPPORTED_MESSAGE.to_owned(),
        SafErrorKind::PermissionDenied => PICKER_PERMISSION_DENIED_MESSAGE.to_owned(),
        SafErrorKind::Revoked => REVOKED_FOLDER_MESSAGE.to_owned(),
        SafErrorKind::Provider | SafErrorKind::Missing | SafErrorKind::Other => {
            let lower = message.to_ascii_lowercase();
            if lower.contains("[picker_unavailable]")
                || lower.contains("folder picker is unavailable")
            {
                "System folder picker is unavailable. Open a folder from the Files app.".to_owned()
            } else if lower.contains("[picker_no_uri]") || lower.contains("did not return a folder")
            {
                "The folder picker did not return a folder.".to_owned()
            } else if lower.contains("[picker_failed]") {
                "Could not open the system folder picker. Try again from the device Files app."
                    .to_owned()
            } else {
                format!(
                    "Could not open the system folder picker: {}",
                    message.trim()
                )
            }
        }
    }
}

#[allow(dead_code)]
fn collapse_slashes(value: &str) -> String {
    let mut normalized = String::with_capacity(value.len());
    let mut previous_was_slash = false;
    for character in value.chars() {
        if character == '/' {
            if previous_was_slash {
                continue;
            }
            previous_was_slash = true;
        } else {
            previous_was_slash = false;
        }
        normalized.push(character);
    }
    normalized
}

#[allow(dead_code)]
fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[allow(dead_code)]
fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let high = hex_value(bytes[index + 1])?;
            let low = hex_value(bytes[index + 2])?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

#[allow(dead_code)]
fn normalize_tree_document_id(document_id: &str) -> String {
    let mut value = collapse_slashes(document_id.trim().trim_end_matches('/'));
    if value.contains('%')
        && let Some(decoded) = percent_decode(&value)
    {
        let decoded = collapse_slashes(decoded.trim().trim_end_matches('/'));
        if !decoded.is_empty() {
            value = decoded;
        }
    }
    value
}

#[allow(dead_code)]
fn normalize_tree_uri_identity(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("content") {
        return None;
    }
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (authority, path) = rest.split_once('/')?;
    let authority = authority.trim().to_ascii_lowercase();
    if authority.is_empty() {
        return None;
    }
    let mut segments = path.split('/').filter(|segment| !segment.is_empty());
    let first_segment = segments.next()?;
    let raw_document_id = segments.next()?;
    if !first_segment.eq_ignore_ascii_case("tree") {
        return None;
    }
    let document_id = normalize_tree_document_id(raw_document_id);
    if document_id.is_empty() {
        return None;
    }
    Some(format!("{authority}|{document_id}"))
}

#[allow(dead_code)]
fn tree_uris_match(first: &str, second: &str) -> bool {
    let Some(first_identity) = normalize_tree_uri_identity(first) else {
        return false;
    };
    let Some(second_identity) = normalize_tree_uri_identity(second) else {
        return false;
    };
    first_identity == second_identity
}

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

#[cfg(not(target_os = "android"))]
pub(crate) fn analysis_input(
    _tree_uri: String,
    _document_id: String,
    _file_name: &str,
    _file_size: Option<u64>,
) -> Result<party_analysis::ReaderInput, String> {
    Err("Android SAF analysis is only available on Android.".to_owned())
}

#[cfg(target_os = "android")]
pub(crate) use imp::{
    analysis_input, has_tree_permission, pick_tree, release_tree, scan_tree, streaming_input,
};

#[cfg(target_os = "android")]
mod imp {
    use std::fs::File;
    use std::io::{Cursor, Seek, SeekFrom};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, OnceLock};

    use serde::Deserialize;
    use serde_json::{Value, json};
    use tauri::Wry;
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};

    use super::{
        PROVIDER_OPEN_MESSAGE, PickedTree, map_open_error, map_pick_error, map_scan_error,
    };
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
        #[serde(default, rename = "errorCode")]
        error_code: Option<String>,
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
        let response: PickTreeResponse =
            handle
                .run_mobile_plugin("pickTree", json!({}))
                .map_err(|error| {
                    let message = error.to_string();
                    eprintln!("SAF pickTree failed: {message}");
                    map_pick_error(&message)
                })?;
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
                .map_err(|error| {
                    let message = error.to_string();
                    eprintln!("SAF scanTree transport failed: {message}");
                    map_scan_error(None, &message)
                })?;
            if let Some(error) = response.error {
                eprintln!(
                    "SAF scanTree failed (code={}): {error}",
                    response.error_code.as_deref().unwrap_or("none")
                );
                return Err(map_scan_error(response.error_code.as_deref(), &error));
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
                        Err(error) => {
                            eprintln!("SAF metadata probe failed for {display_name}: {error}");
                            (None, None, None)
                        }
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
                eprintln!("SAF openDocumentFd failed: {message}");
                map_open_error(&message)
            })?;
        // The workspace forbids `unsafe`, so the Kotlin plugin keeps the detached
        // ParcelFileDescriptor alive and returns its `/proc/self/fd/<n>` path. Opening that
        // procfs entry yields an independent owned std::fs::File; the Kotlin descriptor is then
        // released immediately while Rust keeps reading the same inode directly (no copy).
        let open_result = File::open(&response.path);
        let _ = handle
            .run_mobile_plugin::<Value>("releaseDocumentFd", json!({ "token": response.token }));
        let mut file = open_result.map_err(|error| {
            eprintln!("SAF procfs descriptor open failed: {error}");
            PROVIDER_OPEN_MESSAGE.to_owned()
        })?;
        if let Err(error) = file.seek(SeekFrom::Current(0)) {
            eprintln!("SAF document seek check failed: {error}");
            return Err(format!(
                "This storage provider is not seekable and is not supported for direct playback: {error}"
            ));
        }
        Ok(file)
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

    pub(crate) fn analysis_input(
        tree_uri: String,
        document_id: String,
        file_name: &str,
        file_size: Option<u64>,
    ) -> Result<party_analysis::ReaderInput, String> {
        let byte_len = {
            let file = open_document_fd(&tree_uri, &document_id)?;
            file.metadata()
                .map(|metadata| metadata.len())
                .unwrap_or_else(|_| file_size.unwrap_or(0))
        };
        let extension = std::path::Path::new(file_name)
            .extension()
            .and_then(|value| value.to_str())
            .map(|value| value.to_ascii_lowercase());
        let reopen_tree = tree_uri;
        let reopen_document = document_id;
        let open = move || -> Result<Box<dyn party_audio::ReadSeek>, String> {
            let file = open_document_fd(&reopen_tree, &reopen_document)?;
            Ok(Box::new(file) as Box<dyn party_audio::ReadSeek>)
        };
        Ok(party_analysis::ReaderInput {
            extension,
            byte_len,
            open: Arc::new(open),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_uri_identity_normalizes_encoding_and_trailing_slashes() {
        let encoded = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        let decoded = "content://com.android.externalstorage.documents/tree/primary:Music/";
        assert_eq!(
            normalize_tree_uri_identity(encoded),
            Some("com.android.externalstorage.documents|primary:Music".to_owned())
        );
        assert_eq!(
            normalize_tree_uri_identity(decoded),
            Some("com.android.externalstorage.documents|primary:Music".to_owned())
        );
        assert!(tree_uris_match(encoded, decoded));
    }

    #[test]
    fn tree_uri_matching_requires_same_authority_and_tree_id() {
        let music = "content://com.android.externalstorage.documents/tree/primary%3AMusic";
        assert!(!tree_uris_match(
            music,
            "content://com.android.externalstorage.documents/tree/primary%3AMovies"
        ));
        assert!(!tree_uris_match(
            music,
            "content://com.example.provider/tree/primary%3AMusic"
        ));
        let document_uri =
            "content://com.android.externalstorage.documents/document/primary%3AMusic%2Fsong.mp3";
        assert!(!tree_uris_match(document_uri, document_uri));
        assert!(normalize_tree_uri_identity(document_uri).is_none());
    }

    #[test]
    fn saf_error_classification_distinguishes_revoked_unsupported_and_provider_errors() {
        assert_eq!(
            classify_saf_error(Some("PERMISSION_REVOKED"), "ignored"),
            SafErrorKind::Revoked
        );
        assert_eq!(
            classify_saf_error(None, "[PERSISTABLE_UNSUPPORTED] - ignored"),
            SafErrorKind::Unsupported
        );
        assert_eq!(
            classify_saf_error(Some("PROVIDER_ERROR"), "ignored"),
            SafErrorKind::Provider
        );
        assert_eq!(
            classify_saf_error(None, "[PERMISSION_DENIED] - Folder access was denied."),
            SafErrorKind::PermissionDenied
        );
        assert_eq!(
            map_scan_error(Some("PERMISSION_REVOKED"), "ignored"),
            REVOKED_FOLDER_MESSAGE
        );
        assert_eq!(
            map_scan_error(Some("SCAN_UNSUPPORTED"), "ignored"),
            UNSUPPORTED_SCAN_MESSAGE
        );
        assert_eq!(
            map_scan_error(Some("PROVIDER_ERROR"), "ignored"),
            PROVIDER_SCAN_MESSAGE
        );
    }
}
