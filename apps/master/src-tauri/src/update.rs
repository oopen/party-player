//! Release checks, download links, and in-app updates.
//!
//! Desktop releases use the signed Tauri updater (`latest.json`); Android APKs are
//! downloaded from the public GitHub release manifest, verified against its SHA-256,
//! and handed to the system package installer with explicit user confirmation.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::ipc::Channel;
use tauri_plugin_opener::OpenerExt;
use url::Url;

const RELEASES_API_URL: &str = "https://api.github.com/repos/oOpen/party-player/releases/latest";
const RELEASES_URL: &str = "https://github.com/oOpen/party-player/releases";
const METADATA_TIMEOUT_SECS: u64 = 8;
const METADATA_BODY_LIMIT: u64 = 2 * 1024 * 1024;
const LARGE_FILE_TIMEOUT_SECS: u64 = 600;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const MAX_APK_BYTES: u64 = 200 * 1024 * 1024;
const UPDATE_NOTES_LIMIT: usize = 4000;
const USER_AGENT: &str = concat!("party-player/", env!("CARGO_PKG_VERSION"));

const INSTALL_METHOD_NONE: &str = "none";
#[cfg_attr(not(desktop), allow(dead_code))]
const INSTALL_METHOD_DESKTOP: &str = "desktop-updater";
const INSTALL_METHOD_ANDROID: &str = "android-apk";

const UPDATE_STATE_SCHEMA_VERSION: u32 = 1;
const UPDATE_STATE_FILE_NAME: &str = "update-state.json";

static UPDATE_STATE_PATH: OnceLock<PathBuf> = OnceLock::new();
static UPDATE_STATE_LOCK: Mutex<()> = Mutex::new(());

fn default_update_schema() -> u32 {
    UPDATE_STATE_SCHEMA_VERSION
}

/// Backend-owned update lifecycle state persisted in `update-state.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PersistedUpdateState {
    #[serde(default = "default_update_schema")]
    schema_version: u32,
    #[serde(default)]
    pending_target: Option<String>,
    #[serde(default)]
    last_notified_version: Option<String>,
    #[serde(default)]
    dismissed_tag: Option<String>,
    #[serde(default)]
    last_checked_at_secs: Option<u64>,
    #[serde(default)]
    cached_latest_version: Option<String>,
    #[serde(default)]
    cached_latest_tag: Option<String>,
    #[serde(default)]
    cached_update_available: bool,
}

impl Default for PersistedUpdateState {
    fn default() -> Self {
        Self {
            schema_version: UPDATE_STATE_SCHEMA_VERSION,
            pending_target: None,
            last_notified_version: None,
            dismissed_tag: None,
            last_checked_at_secs: None,
            cached_latest_version: None,
            cached_latest_tag: None,
            cached_update_available: false,
        }
    }
}

/// Additive frontend DTO returned by `get_update_state`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStateDto {
    pub schema_version: u32,
    pub pending_target: Option<String>,
    pub last_notified_version: Option<String>,
    pub dismissed_tag: Option<String>,
    pub last_checked_at_secs: Option<u64>,
}

impl From<&PersistedUpdateState> for UpdateStateDto {
    fn from(state: &PersistedUpdateState) -> Self {
        Self {
            schema_version: state.schema_version,
            pending_target: state.pending_target.clone(),
            last_notified_version: state.last_notified_version.clone(),
            dismissed_tag: state.dismissed_tag.clone(),
            last_checked_at_secs: state.last_checked_at_secs,
        }
    }
}

/// Configures the app-data directory used for `update-state.json`. Safe to call once at startup.
pub(crate) fn configure_state_dir(app_data_dir: &Path) {
    let _ = UPDATE_STATE_PATH.set(app_data_dir.join(UPDATE_STATE_FILE_NAME));
}

fn normalize_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let trimmed = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    Version::parse(trimmed)
        .ok()
        .map(|version| version.to_string())
}

fn version_at_least(current: &str, target: &str) -> bool {
    match (normalize_version(current), normalize_version(target)) {
        (Some(current), Some(target)) => {
            let Ok(current) = Version::parse(&current) else {
                return false;
            };
            let Ok(target) = Version::parse(&target) else {
                return false;
            };
            current >= target
        }
        _ => false,
    }
}

fn version_from_tag(tag: &str) -> Option<String> {
    normalize_version(tag)
}

fn load_update_state_file(path: &Path) -> PersistedUpdateState {
    let Ok(text) = fs::read_to_string(path) else {
        return PersistedUpdateState::default();
    };
    let Ok(mut state) = serde_json::from_str::<PersistedUpdateState>(&text) else {
        return PersistedUpdateState::default();
    };
    if state.schema_version != UPDATE_STATE_SCHEMA_VERSION {
        return PersistedUpdateState::default();
    }
    state.schema_version = UPDATE_STATE_SCHEMA_VERSION;
    state
}

fn save_update_state_file(path: &Path, state: &PersistedUpdateState) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create update state directory: {error}"))?;
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|error| format!("encode update state: {error}"))?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(UPDATE_STATE_FILE_NAME);
    let temp = parent.join(format!(
        ".{file_name}.{}.{}.part",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    fs::write(&temp, bytes).map_err(|error| format!("write update state: {error}"))?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(format!("rename update state: {error}"));
    }
    Ok(())
}

/// Reconciles persisted fields against the installed version. Pending targets that have been
/// reached are left in place until `take_update_installed_notification` delivers the one-time
/// notice; obsolete cached status and dismissed tags are cleared immediately.
fn reconcile_state_with_version(state: &mut PersistedUpdateState, current: &str) -> bool {
    let mut changed = false;
    if let Some(pending) = state.pending_target.clone() {
        match normalize_version(&pending) {
            Some(normalized) => {
                if normalized != pending {
                    state.pending_target = Some(normalized.clone());
                    changed = true;
                }
                if version_at_least(current, &normalized)
                    && state
                        .last_notified_version
                        .as_deref()
                        .and_then(normalize_version)
                        .is_some_and(|last| {
                            last == normalized
                                || normalize_version(current).as_deref() == Some(last.as_str())
                        })
                {
                    state.pending_target = None;
                    changed = true;
                }
            }
            None => {
                state.pending_target = None;
                changed = true;
            }
        }
    }
    if let Some(cached) = state.cached_latest_version.clone() {
        match normalize_version(&cached) {
            Some(normalized) => {
                if normalized != cached {
                    state.cached_latest_version = Some(normalized.clone());
                    changed = true;
                }
                if version_at_least(current, &normalized)
                    && (state.cached_latest_version.is_some()
                        || state.cached_latest_tag.is_some()
                        || state.cached_update_available)
                {
                    state.cached_latest_version = None;
                    state.cached_latest_tag = None;
                    state.cached_update_available = false;
                    changed = true;
                }
            }
            None => {
                if state.cached_latest_version.is_some()
                    || state.cached_latest_tag.is_some()
                    || state.cached_update_available
                {
                    state.cached_latest_version = None;
                    state.cached_latest_tag = None;
                    state.cached_update_available = false;
                    changed = true;
                }
            }
        }
    }
    if let Some(dismissed) = state.dismissed_tag.clone() {
        let obsolete =
            version_from_tag(&dismissed).is_some_and(|version| version_at_least(current, &version));
        if obsolete || !valid_tag(&dismissed) {
            state.dismissed_tag = None;
            changed = true;
        }
    }
    changed
}

fn take_installed_notification_at(path: &Path, current: &str) -> Result<Option<String>, String> {
    let mut state = load_update_state_file(path);
    let mut changed = reconcile_state_with_version(&mut state, current);
    let current_normalized =
        normalize_version(current).unwrap_or_else(|| current.trim().to_owned());
    let mut notice = None;
    if let Some(pending) = state.pending_target.clone() {
        if let Some(pending_version) = normalize_version(&pending) {
            if version_at_least(current, &pending_version) {
                let already_notified = state
                    .last_notified_version
                    .as_deref()
                    .and_then(normalize_version)
                    .is_some_and(|last| last == current_normalized || last == pending_version);
                if !already_notified {
                    notice = Some(current_normalized.clone());
                    state.last_notified_version = Some(current_normalized.clone());
                }
                state.pending_target = None;
                changed = true;
            }
        } else {
            state.pending_target = None;
            changed = true;
        }
    }
    if changed {
        save_update_state_file(path, &state)?;
    }
    Ok(notice)
}

fn mark_install_started_at(path: &Path, version: &str) -> Result<(), String> {
    let normalized = normalize_version(version)
        .ok_or_else(|| "Invalid update version; expected a semantic version.".to_owned())?;
    let mut state = load_update_state_file(path);
    state.pending_target = Some(normalized);
    save_update_state_file(path, &state)
}

fn set_dismissed_at(path: &Path, tag: &str) -> Result<(), String> {
    let trimmed = tag.trim();
    if !valid_tag(trimmed) {
        return Err("Invalid update tag.".to_owned());
    }
    let mut state = load_update_state_file(path);
    state.dismissed_tag = Some(trimmed.to_owned());
    save_update_state_file(path, &state)
}

fn get_state_at(path: &Path, current: &str) -> Result<UpdateStateDto, String> {
    let mut state = load_update_state_file(path);
    if reconcile_state_with_version(&mut state, current) {
        save_update_state_file(path, &state)?;
    }
    Ok(UpdateStateDto::from(&state))
}

fn record_check_at(path: &Path, status: &UpdateStatusDto, current: &str) {
    let mut state = load_update_state_file(path);
    let mut changed = reconcile_state_with_version(&mut state, current);
    if state.last_checked_at_secs != Some(status.checked_at_secs) {
        state.last_checked_at_secs = Some(status.checked_at_secs);
        changed = true;
    }
    if status.update_available {
        if state.cached_latest_version != status.latest_version
            || state.cached_latest_tag != status.latest_tag
            || !state.cached_update_available
        {
            state.cached_latest_version = status.latest_version.clone();
            state.cached_latest_tag = status.latest_tag.clone();
            state.cached_update_available = true;
            changed = true;
        }
    } else if state.cached_latest_version.is_some()
        || state.cached_latest_tag.is_some()
        || state.cached_update_available
    {
        state.cached_latest_version = None;
        state.cached_latest_tag = None;
        state.cached_update_available = false;
        changed = true;
    }
    if changed && let Err(error) = save_update_state_file(path, &state) {
        eprintln!("update state persistence failed: {error}");
    }
}

fn resolve_state_path(app: Option<&tauri::AppHandle>) -> Result<PathBuf, String> {
    if let Some(path) = UPDATE_STATE_PATH.get() {
        return Ok(path.clone());
    }
    #[cfg(any(target_os = "android", desktop))]
    if let Some(app) = app {
        use tauri::Manager as _;
        if let Ok(dir) = app.path().app_data_dir() {
            return Ok(dir.join(UPDATE_STATE_FILE_NAME));
        }
    }
    let _ = app;
    Err("Update state storage is not initialized.".to_owned())
}

fn mark_install_started_resolved(app: &tauri::AppHandle, version: &str) -> Result<(), String> {
    let path = resolve_state_path(Some(app))?;
    let _guard = UPDATE_STATE_LOCK
        .lock()
        .map_err(|_| "update state lock is poisoned".to_owned())?;
    mark_install_started_at(&path, version)
}

/// Reconciles stale persisted update metadata with the running version at startup.
pub(crate) fn reconcile_on_startup() {
    let Some(path) = UPDATE_STATE_PATH.get() else {
        return;
    };
    let Ok(_guard) = UPDATE_STATE_LOCK.lock() else {
        return;
    };
    let mut state = load_update_state_file(path);
    if reconcile_state_with_version(&mut state, env!("CARGO_PKG_VERSION"))
        && let Err(error) = save_update_state_file(path, &state)
    {
        eprintln!("update state startup reconciliation failed: {error}");
    }
}

/// Result returned to the Master frontend by `check_for_update`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UpdateStatusDto {
    pub current_version: String,
    pub target: String,
    pub latest_version: Option<String>,
    pub latest_tag: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub published_at: Option<String>,
    pub notes: Option<String>,
    pub download_url: Option<String>,
    pub download_label: Option<String>,
    pub download_asset_name: Option<String>,
    pub download_asset_sha256: Option<String>,
    pub download_asset_size: Option<u64>,
    /// `none`, `desktop-updater`, or `android-apk`.
    pub install_method: String,
    pub updater_error: Option<String>,
    pub checked_at_secs: u64,
}

/// Progress events emitted while downloading an update.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum UpdateEvent {
    Started { content_length: Option<u64> },
    Progress { chunk_length: usize },
    Finished,
    Installing,
    PermissionRequired,
}

/// Pending desktop update prepared by `check_for_update` and consumed by `install_self_update`.
#[derive(Default)]
pub struct PendingUpdate {
    #[cfg(desktop)]
    inner: Mutex<Option<tauri_plugin_updater::Update>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct GithubAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct GithubRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Clone, Debug, Deserialize)]
struct ReleaseManifest {
    #[serde(default)]
    builds: Vec<ManifestBuild>,
}

#[derive(Clone, Debug, Deserialize)]
struct ManifestBuild {
    #[serde(default)]
    name: String,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    arch: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

struct TargetSpec {
    platform: &'static str,
    arch: &'static str,
    preferred_kinds: &'static [&'static str],
}

fn target_spec(target: &str) -> Option<TargetSpec> {
    match target {
        "x86_64-unknown-linux-gnu" => Some(TargetSpec {
            platform: "linux",
            arch: "amd64",
            preferred_kinds: &["appimage", "binary"],
        }),
        "aarch64-unknown-linux-gnu" => Some(TargetSpec {
            platform: "linux",
            arch: "arm64",
            preferred_kinds: &["appimage", "binary"],
        }),
        "x86_64-pc-windows-msvc" => Some(TargetSpec {
            platform: "windows",
            arch: "x64",
            preferred_kinds: &["nsis", "binary"],
        }),
        "aarch64-pc-windows-msvc" => Some(TargetSpec {
            platform: "windows",
            arch: "arm64",
            preferred_kinds: &["nsis", "binary"],
        }),
        "aarch64-linux-android" => Some(TargetSpec {
            platform: "android",
            arch: "arm64-v8a",
            preferred_kinds: &["apk"],
        }),
        "armv7-linux-androideabi" => Some(TargetSpec {
            platform: "android",
            arch: "armeabi-v7a",
            preferred_kinds: &["apk"],
        }),
        "x86_64-linux-android" => Some(TargetSpec {
            platform: "android",
            arch: "x86_64",
            preferred_kinds: &["apk"],
        }),
        "i686-linux-android" => Some(TargetSpec {
            platform: "android",
            arch: "x86",
            preferred_kinds: &["apk"],
        }),
        _ => None,
    }
}

#[cfg(desktop)]
fn desktop_platform_supported(target: &str) -> bool {
    matches!(
        target,
        "x86_64-unknown-linux-gnu"
            | "aarch64-unknown-linux-gnu"
            | "x86_64-pc-windows-msvc"
            | "aarch64-pc-windows-msvc"
    )
}

#[cfg(desktop)]
fn desktop_self_update_supported(target: &str) -> bool {
    if !desktop_platform_supported(target) {
        return false;
    }
    if target.ends_with("-linux-gnu") {
        // Tauri can only replace the running AppImage bundle, not a standalone binary.
        return std::env::var_os("APPIMAGE").is_some_and(|value| !value.is_empty());
    }
    true
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn truncate_chars(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_owned();
    }
    let mut output: String = value.chars().take(limit.saturating_sub(1)).collect();
    output.push('…');
    output
}

fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && !tag.contains('/')
        && !tag.contains('\\')
        && !tag.chars().any(char::is_whitespace)
}

/// Returns whether `url` is an HTTPS release page or release asset URL for this repository.
#[must_use]
pub fn is_allowed_release_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    if !parsed
        .host_str()
        .is_some_and(|host| host.eq_ignore_ascii_case("github.com"))
    {
        return false;
    }
    let path = parsed.path().to_ascii_lowercase();
    let base = "/oopen/party-player/releases";
    path == base
        || path
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn release_url_for(tag: &str) -> String {
    format!("{RELEASES_URL}/tag/{tag}")
}

fn normalize_sha256(value: &str) -> Result<String, String> {
    let normalized = value
        .trim()
        .strip_prefix("sha256:")
        .unwrap_or(value.trim())
        .to_ascii_lowercase();
    if normalized.len() != 64
        || !normalized
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err("Invalid update SHA-256 digest.".to_owned());
    }
    Ok(normalized)
}

fn select_manifest_build<'a>(
    manifest: &'a ReleaseManifest,
    target: &str,
) -> Option<&'a ManifestBuild> {
    let spec = target_spec(target)?;
    for kind in spec.preferred_kinds {
        if let Some(build) = manifest.builds.iter().find(|build| {
            build.platform.eq_ignore_ascii_case(spec.platform)
                && build.arch.eq_ignore_ascii_case(spec.arch)
                && build.kind.eq_ignore_ascii_case(kind)
        }) {
            return Some(build);
        }
    }
    None
}

fn download_label_for(build: &ManifestBuild) -> String {
    match build.kind.as_str() {
        "appimage" => "Download AppImage".to_owned(),
        "nsis" => "Download Windows installer".to_owned(),
        "apk" => "Download APK".to_owned(),
        _ if build.platform == "windows" => "Download .exe".to_owned(),
        _ => "Download".to_owned(),
    }
}

fn build_update_status(
    release: &GithubRelease,
    manifest: Option<&ReleaseManifest>,
    current_version: &str,
    target: &str,
) -> Result<UpdateStatusDto, String> {
    let current = Version::parse(current_version.trim())
        .map_err(|_| format!("Invalid current application version: {current_version}"))?;
    let tag = release.tag_name.trim();
    if !valid_tag(tag) {
        return Err("GitHub release has an invalid tag name.".to_owned());
    }
    let semver_text = tag.strip_prefix('v').unwrap_or(tag);
    let latest = Version::parse(semver_text)
        .map_err(|_| format!("Unsupported GitHub release tag: {tag}"))?;
    let update_available = !release.draft && !release.prerelease && latest > current;

    let release_url = if is_allowed_release_url(&release.html_url) {
        release.html_url.clone()
    } else {
        release_url_for(tag)
    };

    let mut download_url = None;
    let mut download_label = None;
    let mut download_asset_name = None;
    let mut download_asset_sha256 = None;
    let mut download_asset_size = None;
    if update_available && let Some(build) = select_manifest_build_ref(manifest, target) {
        let url = build
            .url
            .as_deref()
            .filter(|url| is_allowed_release_url(url))
            .map(str::to_owned);
        if let (Some(url), Some(sha256)) = (url, build.sha256.as_deref())
            && let Ok(sha256) = normalize_sha256(sha256)
        {
            download_url = Some(url);
            download_label = Some(download_label_for(build));
            download_asset_name = Some(build.name.clone());
            download_asset_sha256 = Some(sha256);
            download_asset_size = build.size;
        }
    }

    let notes = release
        .body
        .as_deref()
        .map(str::trim)
        .filter(|body| !body.is_empty())
        .map(|body| truncate_chars(body, UPDATE_NOTES_LIMIT));

    Ok(UpdateStatusDto {
        current_version: current_version.trim().to_owned(),
        target: target.to_owned(),
        latest_version: Some(latest.to_string()),
        latest_tag: Some(tag.to_owned()),
        update_available,
        release_url: Some(release_url),
        published_at: release.published_at.clone(),
        notes,
        download_url,
        download_label,
        download_asset_name,
        download_asset_sha256,
        download_asset_size,
        install_method: INSTALL_METHOD_NONE.to_owned(),
        updater_error: None,
        checked_at_secs: now_secs(),
    })
}

// Keeps the borrow lifetime straightforward for `Option<&ReleaseManifest>`.
fn select_manifest_build_ref<'a>(
    manifest: Option<&'a ReleaseManifest>,
    target: &str,
) -> Option<&'a ManifestBuild> {
    manifest.and_then(|manifest| select_manifest_build(manifest, target))
}

fn build_agent(timeout_secs: u64) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .build();
    config.into()
}

fn fetch_json_limited(
    agent: &ureq::Agent,
    url: &str,
    accept: &str,
    label: &str,
) -> Result<String, String> {
    let mut response = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", accept)
        .call()
        .map_err(|error| format!("{label} request failed: {error}"))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("{label} returned HTTP {status}"));
    }
    response
        .body_mut()
        .with_config()
        .limit(METADATA_BODY_LIMIT)
        .read_to_string()
        .map_err(|error| format!("{label} response could not be read: {error}"))
}

fn fetch_github_release(agent: &ureq::Agent) -> Result<GithubRelease, String> {
    let body = fetch_json_limited(
        agent,
        RELEASES_API_URL,
        "application/vnd.github+json",
        "GitHub release check",
    )?;
    serde_json::from_str(&body)
        .map_err(|_| "GitHub release response could not be parsed.".to_owned())
}

fn fetch_release_manifest(
    agent: &ureq::Agent,
    tag: &str,
    release: &GithubRelease,
) -> Option<ReleaseManifest> {
    let asset_name = format!("party-player-{tag}-release.json");
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == asset_name)?;
    if !is_allowed_release_url(&asset.browser_download_url) {
        return None;
    }
    let body = fetch_json_limited(
        agent,
        &asset.browser_download_url,
        "application/json",
        "release manifest",
    )
    .ok()?;
    serde_json::from_str(&body).ok()
}

fn check_release_blocking(current_version: &str, target: &str) -> Result<UpdateStatusDto, String> {
    let agent = build_agent(METADATA_TIMEOUT_SECS);
    let release = fetch_github_release(&agent)?;
    let tag = release.tag_name.trim();
    if !valid_tag(tag) {
        return Err("GitHub release has an invalid tag name.".to_owned());
    }
    let manifest = fetch_release_manifest(&agent, tag, &release);
    build_update_status(&release, manifest.as_ref(), current_version, target)
}

#[cfg(desktop)]
async fn prepare_desktop_update(
    app: &tauri::AppHandle,
    pending: &tauri::State<'_, PendingUpdate>,
) -> Result<bool, String> {
    use tauri_plugin_updater::UpdaterExt;

    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|error| format!("updater configuration error: {error}"))?;
    let update = updater
        .check()
        .await
        .map_err(|error| format!("signed update check failed: {error}"))?;
    let mut guard = pending
        .inner
        .lock()
        .map_err(|_| "pending update lock is poisoned".to_owned())?;
    if let Some(update) = update {
        *guard = Some(update);
        Ok(true)
    } else {
        *guard = None;
        Ok(false)
    }
}

/// Checks GitHub Releases for a newer version and prepares the platform-specific install path.
#[tauri::command]
pub async fn check_for_update(
    app: tauri::AppHandle,
    pending: tauri::State<'_, PendingUpdate>,
) -> Result<UpdateStatusDto, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_owned();
    let target = crate::compile_target().to_owned();
    let mut status = tauri::async_runtime::spawn_blocking(move || {
        check_release_blocking(&current_version, &target)
    })
    .await
    .map_err(|error| format!("update check task failed: {error}"))??;

    if status.update_available {
        if status.target.contains("android") {
            if status.download_url.is_some()
                && status.download_asset_sha256.is_some()
                && status
                    .download_asset_name
                    .as_deref()
                    .is_some_and(|name| name.ends_with(".apk"))
            {
                status.install_method = INSTALL_METHOD_ANDROID.to_owned();
            }
        } else {
            #[cfg(desktop)]
            if desktop_self_update_supported(&status.target) {
                match prepare_desktop_update(&app, &pending).await {
                    Ok(true) => status.install_method = INSTALL_METHOD_DESKTOP.to_owned(),
                    Ok(false) => {}
                    Err(error) => status.updater_error = Some(truncate_chars(&error, 300)),
                }
            }
            #[cfg(not(desktop))]
            {
                let _ = (&app, &pending);
            }
        }
    }

    if let Ok(path) = resolve_state_path(Some(&app))
        && let Ok(_guard) = UPDATE_STATE_LOCK.lock()
    {
        let current_version = env!("CARGO_PKG_VERSION");
        record_check_at(&path, &status, current_version);
    }

    Ok(status)
}

/// Returns the backend-owned update lifecycle state reconciled against the installed version.
#[tauri::command]
pub fn get_update_state(app: tauri::AppHandle) -> Result<UpdateStateDto, String> {
    let path = resolve_state_path(Some(&app))?;
    let _guard = UPDATE_STATE_LOCK
        .lock()
        .map_err(|_| "update state lock is poisoned".to_owned())?;
    get_state_at(&path, env!("CARGO_PKG_VERSION"))
}

/// Persists the target version before a desktop or Android install/restart is started.
#[tauri::command]
pub fn mark_update_install_started(
    app: tauri::AppHandle,
    version: Option<String>,
) -> Result<(), String> {
    let version = version
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing update version.".to_owned())?;
    mark_install_started_resolved(&app, version)
}

/// Returns the newly installed version exactly once after a real update, then clears the marker.
#[tauri::command]
pub fn take_update_installed_notification(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let path = resolve_state_path(Some(&app))?;
    let _guard = UPDATE_STATE_LOCK
        .lock()
        .map_err(|_| "update state lock is poisoned".to_owned())?;
    take_installed_notification_at(&path, env!("CARGO_PKG_VERSION"))
}

/// Persists (or clears with `None`/empty) a dismissed update banner tag across restarts.
#[tauri::command]
pub fn set_update_banner_dismissed(
    app: tauri::AppHandle,
    tag: Option<String>,
) -> Result<(), String> {
    let path = resolve_state_path(Some(&app))?;
    let _guard = UPDATE_STATE_LOCK
        .lock()
        .map_err(|_| "update state lock is poisoned".to_owned())?;
    match tag
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(tag) => set_dismissed_at(&path, tag),
        None => {
            let mut state = load_update_state_file(&path);
            state.dismissed_tag = None;
            save_update_state_file(&path, &state)
        }
    }
}

/// Opens a release page or release asset URL in the system browser (desktop and Android).
#[tauri::command]
pub fn open_update_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    if !is_allowed_release_url(&url) {
        return Err("Only Party Player GitHub release URLs can be opened.".to_owned());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|error| format!("Could not open the release page: {error}"))
}

/// Downloads and installs a signed desktop update, emitting progress through `on_event`.
#[tauri::command]
pub async fn install_self_update(
    app: tauri::AppHandle,
    pending: tauri::State<'_, PendingUpdate>,
    on_event: Channel<UpdateEvent>,
) -> Result<(), String> {
    #[cfg(not(desktop))]
    {
        let _ = (&app, &pending, &on_event);
        return Err("In-app updates are only available on desktop.".to_owned());
    }
    #[cfg(desktop)]
    {
        use tauri_plugin_updater::UpdaterExt;

        let stored = {
            let mut guard = pending
                .inner
                .lock()
                .map_err(|_| "pending update lock is poisoned".to_owned())?;
            guard.take()
        };
        let mut update = match stored {
            Some(update) => update,
            None => {
                let updater = app
                    .updater_builder()
                    .timeout(Duration::from_secs(12))
                    .build()
                    .map_err(|error| format!("updater configuration error: {error}"))?;
                updater
                    .check()
                    .await
                    .map_err(|error| format!("signed update check failed: {error}"))?
                    .ok_or_else(|| "No signed update is available.".to_owned())?
            }
        };
        mark_install_started_resolved(&app, &update.version)?;
        update.timeout = Some(Duration::from_secs(LARGE_FILE_TIMEOUT_SECS));
        let mut started = false;
        update
            .download_and_install(
                |chunk_length, content_length| {
                    if !started {
                        started = true;
                        let _ = on_event.send(UpdateEvent::Started { content_length });
                    }
                    let _ = on_event.send(UpdateEvent::Progress { chunk_length });
                },
                || {
                    let _ = on_event.send(UpdateEvent::Finished);
                },
            )
            .await
            .map_err(|error| format!("update download or install failed: {error}"))?;
        let _ = on_event.send(UpdateEvent::Installing);

        #[cfg(not(target_os = "windows"))]
        {
            app.restart();
        }
        #[cfg(target_os = "windows")]
        {
            let _ = app;
            Ok(())
        }
    }
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn sanitize_component(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned()
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn download_update_file(
    url: &str,
    dest: &Path,
    expected_sha256: &str,
    max_bytes: u64,
    on_event: &Channel<UpdateEvent>,
) -> Result<u64, String> {
    let expected = normalize_sha256(expected_sha256)?;
    if !is_allowed_release_url(url) {
        return Err("Update URL is not an allowed Party Player release asset.".to_owned());
    }
    let parent = dest
        .parent()
        .ok_or_else(|| "Update destination has no parent directory.".to_owned())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Could not create update directory: {error}"))?;
    let temp_path = parent.join(format!(
        ".{}.{}.part",
        dest.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("update"),
        std::process::id()
    ));
    let _ = fs::remove_file(&temp_path);

    let result = (|| -> Result<u64, String> {
        let agent = build_agent(LARGE_FILE_TIMEOUT_SECS);
        let mut response = agent
            .get(url)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/octet-stream")
            .call()
            .map_err(|error| format!("Update download failed: {error}"))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(format!("Update download returned HTTP {status}"));
        }
        let content_length = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok());
        if content_length.is_some_and(|length| length > max_bytes) {
            return Err("Update file exceeds the maximum allowed size.".to_owned());
        }
        let _ = on_event.send(UpdateEvent::Started { content_length });

        let mut reader = response.body_mut().as_reader();
        let mut file = File::create(&temp_path)
            .map_err(|error| format!("Could not create temporary update file: {error}"))?;
        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|error| format!("Update download interrupted: {error}"))?;
            if read == 0 {
                break;
            }
            total = total.saturating_add(read as u64);
            if total > max_bytes {
                return Err("Update file exceeds the maximum allowed size.".to_owned());
            }
            file.write_all(&buffer[..read])
                .map_err(|error| format!("Could not write update file: {error}"))?;
            hasher.update(&buffer[..read]);
            let _ = on_event.send(UpdateEvent::Progress { chunk_length: read });
        }
        file.flush()
            .map_err(|error| format!("Could not flush update file: {error}"))?;
        drop(file);
        let actual = hex::encode(hasher.finalize());
        if actual != expected {
            return Err("Downloaded update failed SHA-256 verification.".to_owned());
        }
        if dest.exists() {
            let _ = fs::remove_file(dest);
        }
        fs::rename(&temp_path, dest)
            .map_err(|error| format!("Could not finalize update file: {error}"))?;
        let _ = on_event.send(UpdateEvent::Finished);
        Ok(total)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

/// Downloads an Android APK from the release manifest, verifies its digest, and hands it to the
/// system installer. Android always asks the user to confirm installation.
#[tauri::command]
pub async fn download_and_install_android_update(
    app: tauri::AppHandle,
    url: String,
    sha256: String,
    version: String,
    on_event: Channel<UpdateEvent>,
) -> Result<String, String> {
    #[cfg(not(target_os = "android"))]
    {
        let _ = (&app, &url, &sha256, &version, &on_event);
        Err("In-app APK installation is only available on Android.".to_owned())
    }
    #[cfg(target_os = "android")]
    {
        if !is_allowed_release_url(&url) {
            return Err("Update URL is not an allowed Party Player release asset.".to_owned());
        }
        let expected = normalize_sha256(&sha256)?;
        use tauri::Manager;
        let cache_dir = app
            .path()
            .app_cache_dir()
            .map_err(|error| format!("Update cache directory is unavailable: {error}"))?
            .join("updates");
        fs::create_dir_all(&cache_dir)
            .map_err(|error| format!("Could not create update cache directory: {error}"))?;
        let filename = format!(
            "party-player-{}-{}.apk",
            sanitize_component(&version),
            sanitize_component(crate::compile_target())
        );
        let dest = cache_dir.join(filename);
        let download_dest = dest.clone();
        let download_url = url.clone();
        let download_event = on_event.clone();
        tauri::async_runtime::spawn_blocking(move || {
            download_update_file(
                &download_url,
                &download_dest,
                &expected,
                MAX_APK_BYTES,
                &download_event,
            )
        })
        .await
        .map_err(|error| format!("Update download task failed: {error}"))??;

        mark_install_started_resolved(&app, &version)?;
        let _ = on_event.send(UpdateEvent::Installing);
        let status = crate::android_update::install_apk(&dest.to_string_lossy())?;
        if status == "permission_required" {
            let _ = on_event.send(UpdateEvent::PermissionRequired);
        }
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, assets: Vec<GithubAsset>) -> GithubRelease {
        GithubRelease {
            tag_name: tag.to_owned(),
            html_url: format!("https://github.com/oOpen/party-player/releases/tag/{tag}"),
            published_at: Some("2026-12-28T00:00:00Z".to_owned()),
            body: Some("Release notes".to_owned()),
            prerelease: false,
            draft: false,
            assets,
        }
    }

    fn manifest_for(builds: Vec<ManifestBuild>) -> ReleaseManifest {
        ReleaseManifest { builds }
    }

    fn build(platform: &str, arch: &str, kind: &str, name: &str) -> ManifestBuild {
        ManifestBuild {
            name: name.to_owned(),
            platform: platform.to_owned(),
            arch: arch.to_owned(),
            kind: kind.to_owned(),
            size: Some(42),
            sha256: Some("a".repeat(64)),
            url: Some(format!(
                "https://github.com/oOpen/party-player/releases/download/v0.1.1/{name}"
            )),
        }
    }

    #[test]
    fn compares_semver_and_flags_newer_release() {
        let status = build_update_status(
            &release("v0.1.1", vec![]),
            None,
            "0.1.0",
            "x86_64-unknown-linux-gnu",
        )
        .expect("status");
        assert!(status.update_available);
        assert_eq!(status.latest_version.as_deref(), Some("0.1.1"));
        assert_eq!(status.latest_tag.as_deref(), Some("v0.1.1"));
        assert_eq!(status.install_method, INSTALL_METHOD_NONE);

        for (current, latest, expected) in [
            ("0.1.1", "v0.1.1", false),
            ("0.1.2", "v0.1.1", false),
            ("0.1.0", "0.1.1", true),
        ] {
            let status = build_update_status(
                &release(latest, vec![]),
                None,
                current,
                "x86_64-unknown-linux-gnu",
            )
            .expect("status");
            assert_eq!(status.update_available, expected, "{current} vs {latest}");
        }
    }

    #[test]
    fn ignores_prerelease_and_draft_releases() {
        let mut prerelease = release("v0.2.0", vec![]);
        prerelease.prerelease = true;
        let status = build_update_status(&prerelease, None, "0.1.0", "x86_64-unknown-linux-gnu")
            .expect("status");
        assert!(!status.update_available);

        let mut draft = release("v0.2.0", vec![]);
        draft.draft = true;
        let status =
            build_update_status(&draft, None, "0.1.0", "x86_64-unknown-linux-gnu").expect("status");
        assert!(!status.update_available);
    }

    #[test]
    fn selects_platform_build_from_manifest_with_fallbacks() {
        let manifest = manifest_for(vec![
            build("linux", "amd64", "binary", "linux-binary"),
            build("linux", "amd64", "appimage", "linux-appimage"),
            build("linux", "arm64", "appimage", "linux-arm64-appimage"),
            build("windows", "x64", "binary", "windows-x64.exe"),
            build("windows", "x64", "nsis", "windows-x64-setup.exe"),
            build("windows", "arm64", "binary", "windows-arm64.exe"),
            build("android", "arm64-v8a", "apk", "android-arm64.apk"),
            build("android", "armeabi-v7a", "apk", "android-armv7.apk"),
            build("android", "x86_64", "apk", "android-x86_64.apk"),
            build("android", "x86", "apk", "android-x86.apk"),
        ]);
        for (target, expected) in [
            ("x86_64-unknown-linux-gnu", "linux-appimage"),
            ("aarch64-unknown-linux-gnu", "linux-arm64-appimage"),
            ("x86_64-pc-windows-msvc", "windows-x64-setup.exe"),
            ("aarch64-pc-windows-msvc", "windows-arm64.exe"),
            ("aarch64-linux-android", "android-arm64.apk"),
            ("armv7-linux-androideabi", "android-armv7.apk"),
            ("x86_64-linux-android", "android-x86_64.apk"),
            ("i686-linux-android", "android-x86.apk"),
        ] {
            let selected = select_manifest_build(&manifest, target).expect(target);
            assert_eq!(selected.name, expected, "{target}");
        }
    }

    #[test]
    fn builds_download_metadata_and_falls_back_to_release_page() {
        let manifest = manifest_for(vec![build(
            "linux",
            "amd64",
            "appimage",
            "party-player-master-linux-amd64-v0.1.1.AppImage",
        )]);
        let release_with_manifest = release(
            "v0.1.1",
            vec![GithubAsset {
                name: "party-player-v0.1.1-release.json".to_owned(),
                browser_download_url: "https://github.com/oOpen/party-player/releases/download/v0.1.1/party-player-v0.1.1-release.json".to_owned(),
            }],
        );
        let status = build_update_status(
            &release_with_manifest,
            Some(&manifest),
            "0.1.0",
            "x86_64-unknown-linux-gnu",
        )
        .expect("status");
        assert_eq!(status.download_label.as_deref(), Some("Download AppImage"));
        assert_eq!(
            status.download_asset_name.as_deref(),
            Some("party-player-master-linux-amd64-v0.1.1.AppImage")
        );
        assert_eq!(status.download_asset_size, Some(42));
        assert!(status.download_asset_sha256.is_some());

        let no_asset = build_update_status(
            &release("v0.1.1", vec![]),
            None,
            "0.1.0",
            "x86_64-unknown-linux-gnu",
        )
        .expect("status");
        assert!(no_asset.download_url.is_none());
        assert_eq!(
            no_asset.release_url.as_deref(),
            Some("https://github.com/oOpen/party-player/releases/tag/v0.1.1")
        );
    }

    #[test]
    fn validates_allowed_release_urls_and_sha256() {
        for url in [
            "https://github.com/oOpen/party-player/releases",
            "https://github.com/oopen/party-player/releases/tag/v0.1.1",
            "https://github.com/OOpen/party-player/releases/download/v0.1.1/foo.AppImage",
        ] {
            assert!(is_allowed_release_url(url), "{url}");
        }
        for url in [
            "http://github.com/oOpen/party-player/releases/tag/v0.1.1",
            "https://example.com/oOpen/party-player/releases",
            "https://github.com/oOpen/other/releases/tag/v0.1.1",
            "https://github.com/oOpen/party-player/issues",
            "javascript:alert(1)",
        ] {
            assert!(!is_allowed_release_url(url), "{url}");
        }
        assert!(normalize_sha256(&format!("sha256:{}", "A".repeat(64))).is_ok());
        assert!(normalize_sha256("not-a-digest").is_err());
    }

    #[test]
    fn update_progress_events_use_frontend_channel_shape() {
        assert_eq!(
            serde_json::to_value(UpdateEvent::Started {
                content_length: Some(123)
            })
            .expect("started event"),
            serde_json::json!({ "event": "started", "content_length": 123 })
        );
        assert_eq!(
            serde_json::to_value(UpdateEvent::Progress { chunk_length: 456 })
                .expect("progress event"),
            serde_json::json!({ "event": "progress", "chunk_length": 456 })
        );
        assert_eq!(
            serde_json::to_value(UpdateEvent::PermissionRequired).expect("permission event"),
            serde_json::json!({ "event": "permission_required" })
        );
    }

    #[test]
    #[ignore = "requires network access to GitHub Releases"]
    fn live_release_check_reads_published_release_manifest() {
        let status = check_release_blocking("0.0.9", "x86_64-unknown-linux-gnu")
            .expect("live GitHub release check");
        assert!(status.update_available);
        assert!(status.latest_version.is_some());
        assert!(
            status
                .latest_tag
                .as_deref()
                .is_some_and(|tag| tag.starts_with('v'))
        );
        assert!(
            status
                .release_url
                .as_deref()
                .is_some_and(is_allowed_release_url)
        );
        assert!(
            status.download_url.is_some(),
            "published release manifest should provide a Linux amd64 download"
        );
        assert!(status.download_asset_sha256.is_some());
        assert!(status.download_label.is_some());
    }

    fn update_state_temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "party-update-state-{tag}-{}-{}.json",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ))
    }

    #[test]
    fn update_state_tracks_pending_target_and_notifies_once() {
        let path = update_state_temp_path("pending");
        mark_install_started_at(&path, "v0.2.0").expect("mark install");
        assert_eq!(
            get_state_at(&path, "0.1.2")
                .expect("state")
                .pending_target
                .as_deref(),
            Some("0.2.0")
        );
        assert_eq!(
            take_installed_notification_at(&path, "0.1.2").expect("same version"),
            None
        );
        assert_eq!(
            take_installed_notification_at(&path, "0.2.0").expect("updated"),
            Some("0.2.0".to_owned())
        );
        assert_eq!(
            take_installed_notification_at(&path, "0.2.0").expect("once only"),
            None
        );
        let state = get_state_at(&path, "0.2.0").expect("state");
        assert!(state.pending_target.is_none());
        assert_eq!(state.last_notified_version.as_deref(), Some("0.2.0"));
        // Persisted state survives reloads.
        let reloaded = load_update_state_file(&path);
        assert_eq!(reloaded.last_notified_version.as_deref(), Some("0.2.0"));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn update_state_reconciles_stale_status_and_dismissals() {
        let path = update_state_temp_path("reconcile");
        let mut state = PersistedUpdateState {
            pending_target: Some("0.2.0".to_owned()),
            dismissed_tag: Some("v0.2.0".to_owned()),
            cached_latest_version: Some("0.2.0".to_owned()),
            cached_latest_tag: Some("v0.2.0".to_owned()),
            cached_update_available: true,
            ..PersistedUpdateState::default()
        };
        assert!(reconcile_state_with_version(&mut state, "0.2.0"));
        assert!(state.cached_latest_version.is_none());
        assert!(state.cached_latest_tag.is_none());
        assert!(!state.cached_update_available);
        assert!(state.dismissed_tag.is_none());
        // Pending is kept for the one-time notification until consumed.
        assert_eq!(state.pending_target.as_deref(), Some("0.2.0"));
        save_update_state_file(&path, &state).expect("save");
        assert_eq!(
            take_installed_notification_at(&path, "0.2.0").expect("notice"),
            Some("0.2.0".to_owned())
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn update_state_ignores_corrupt_files_and_persists_dismissal() {
        let path = update_state_temp_path("corrupt");
        fs::write(&path, b"{not-json").expect("write corrupt state");
        let state = get_state_at(&path, "0.1.2").expect("default state");
        assert!(state.pending_target.is_none());
        assert!(state.last_notified_version.is_none());
        set_dismissed_at(&path, "v0.1.9").expect("dismiss");
        let reloaded = get_state_at(&path, "0.1.2").expect("reload");
        assert_eq!(reloaded.dismissed_tag.as_deref(), Some("v0.1.9"));
        assert!(set_dismissed_at(&path, "bad/tag").is_err());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn rejects_invalid_release_tag_and_description_limit() {
        let mut invalid = release("../../bad", vec![]);
        invalid.tag_name = "v0.1.1/../../".to_owned();
        assert!(build_update_status(&invalid, None, "0.1.0", "x86_64-unknown-linux-gnu").is_err());

        let long_notes = "x".repeat(UPDATE_NOTES_LIMIT + 50);
        let mut long = release("v0.1.1", vec![]);
        long.body = Some(long_notes);
        let status =
            build_update_status(&long, None, "0.1.0", "x86_64-unknown-linux-gnu").expect("status");
        assert_eq!(
            status.notes.as_deref().map(|notes| notes.chars().count()),
            Some(UPDATE_NOTES_LIMIT)
        );
    }
}
