//! Guest search abstraction and validation helpers.
//!
//! The guest server never talks to a search backend directly: the host supplies an optional
//! [`GuestSearchProvider`] implementation (for example an adapter over `party-media`'s
//! shared discovery service) when starting the server. Keeping the trait in this crate avoids
//! a dependency on any concrete search client. Each item carries its provider key so guests
//! can queue YouTube, SoundCloud or host-verified local library results, while structured
//! artist/album/quality/source metadata stays bounded and host-verified.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Maximum accepted guest search query or artist filter length (Unicode scalar values).
pub(crate) const MAX_SEARCH_QUERY_CHARS: usize = 200;
/// Maximum accepted artist filter length (Unicode scalar values).
pub const MAX_ARTIST_FILTER_CHARS: usize = MAX_SEARCH_QUERY_CHARS;
/// Number of results requested from the provider and returned to guests per page.
pub(crate) const SEARCH_RESULT_LIMIT: usize = 8;
/// Maximum accepted opaque search cursor length in bytes.
pub const MAX_SEARCH_CURSOR_CHARS: usize = 1024;
/// Maximum number of `/api/quality` items accepted in one batch.
pub const MAX_QUALITY_BATCH_ITEMS: usize = 20;
/// Providers accepted by `/api/quality` (and structured suggestions).
pub const QUALITY_PROVIDERS: &[&str] = &["youtube", "soundcloud", "local"];
/// Structured error code used when a server-side cursor state expired or mismatched.
pub const ERROR_CODE_CURSOR_EXPIRED: &str = "cursor_expired";
/// Structured error code used for invalid artist filters.
pub const ERROR_CODE_INVALID_ARTIST: &str = "invalid_artist";
/// Structured error code used for invalid quality batches.
pub const ERROR_CODE_INVALID_QUALITY_BATCH: &str = "invalid_quality_batch";
/// Maximum displayed provider error length before truncation.
const MAX_PROVIDER_ERROR_CHARS: usize = 200;
const MAX_PROVIDER_CHARS: usize = 32;
const MAX_SOURCE_ID_CHARS: usize = 256;
const MAX_TITLE_CHARS: usize = 500;
const MAX_METADATA_TEXT_CHARS: usize = 200;
const MAX_MERGE_KEY_CHARS: usize = 256;
const MAX_QUALITY_TEXT_CHARS: usize = 32;
const MAX_ICON_URL_CHARS: usize = 512;
const MAX_SEARCH_SOURCES: usize = 16;

/// Structured audio quality tier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestQualityTier {
    /// Lossless format (FLAC, WAV, ...).
    Lossless,
    /// High bitrate lossy format.
    High,
    /// Medium bitrate lossy format.
    Medium,
    /// Low bitrate/quality format.
    Low,
    /// Unknown/unspecified tier.
    #[default]
    Unknown,
}

impl GuestQualityTier {
    /// Parses a wire tier value defensively, falling back to [`Self::Unknown`].
    #[must_use]
    pub fn from_wire(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "lossless" => Self::Lossless,
            "high" => Self::High,
            "medium" => Self::Medium,
            "low" => Self::Low,
            _ => Self::Unknown,
        }
    }
}

/// Structured best-available quality metadata exposed to guests/TV.
///
/// Never contains signed URLs, host paths or raw provider errors.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestQualityInfo {
    /// Quality tier (defaults to `unknown`).
    #[serde(default)]
    pub tier: GuestQualityTier,
    /// Optional codec label (for example `opus`, `aac`, `mp3`, `flac`).
    #[serde(default)]
    pub codec: Option<String>,
    /// Optional container label (for example `webm`, `m4a`).
    #[serde(default)]
    pub container: Option<String>,
    /// Optional bitrate in kbps.
    #[serde(default)]
    pub bitrate_kbps: Option<u32>,
    /// Optional sample rate in hertz.
    #[serde(default)]
    pub sample_rate_hz: Option<u32>,
    /// Optional bit depth in bits per sample.
    #[serde(default)]
    pub bit_depth: Option<u8>,
    /// Optional channel count.
    #[serde(default)]
    pub channels: Option<u8>,
    /// Optional streaming protocol label (for example `hls`).
    #[serde(default)]
    pub protocol: Option<String>,
}

/// A merged source alternative retained on a search result.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestSearchSource {
    /// Media provider key (`youtube`, `soundcloud`, `local`, ...).
    #[serde(default = "default_provider")]
    pub provider: String,
    /// Provider-specific identifier.
    #[serde(default)]
    pub source_id: String,
    /// Whether the host already has this source cached.
    #[serde(default)]
    pub cached: bool,
    /// Host-verified origin: `"cache"`, `"folder"` or `None`.
    #[serde(default)]
    pub origin: Option<String>,
    /// Structured quality metadata for this source, when known.
    #[serde(default)]
    pub quality: Option<GuestQualityInfo>,
}

/// A single search result shown to guests and the TV overlay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestSearchItem {
    /// Media provider key (`youtube`, `soundcloud`, `local`, ...).
    #[serde(default = "default_provider")]
    pub provider: String,
    /// Provider-specific identifier (for example a YouTube video id or SoundCloud track id).
    pub source_id: String,
    /// Human-readable title.
    pub title: String,
    /// Canonical artist/channel when known. Legacy payloads may send `author`.
    #[serde(default, alias = "author")]
    pub artist: Option<String>,
    /// Duration in whole seconds when known.
    #[serde(default)]
    pub duration_secs: Option<u64>,
    /// Same-origin thumbnail proxy URL (or upstream URL) when known.
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    /// Whether the host already has this track cached locally.
    #[serde(default)]
    pub cached: bool,
    /// Host-verified origin: `"cache"`, `"folder"` or `None`.
    #[serde(default)]
    pub origin: Option<String>,
    /// Whether this track is local-only (local provider or local-folder origin).
    #[serde(default)]
    pub local: bool,
    /// Album name when provider/host metadata provides one (never inferred).
    #[serde(default)]
    pub album: Option<String>,
    /// Album artist when provider/host metadata provides one.
    #[serde(default)]
    pub album_artist: Option<String>,
    /// Album track number when known.
    #[serde(default)]
    pub track_number: Option<u32>,
    /// Release year when known.
    #[serde(default)]
    pub year: Option<u32>,
    /// Stable merge key for deterministic dedupe across pages.
    #[serde(default)]
    pub merge_key: String,
    /// All merged source alternatives, primary first.
    #[serde(default)]
    pub sources: Vec<GuestSearchSource>,
    /// Best-known structured quality metadata.
    #[serde(default)]
    pub quality: Option<GuestQualityInfo>,
}

impl Default for GuestSearchItem {
    fn default() -> Self {
        Self {
            provider: default_provider(),
            source_id: String::new(),
            title: String::new(),
            artist: None,
            duration_secs: None,
            thumbnail_url: None,
            cached: false,
            origin: None,
            local: false,
            album: None,
            album_artist: None,
            track_number: None,
            year: None,
            merge_key: String::new(),
            sources: Vec::new(),
            quality: None,
        }
    }
}

fn default_provider() -> String {
    "youtube".to_owned()
}

fn default_suggestion_kind() -> String {
    "query".to_owned()
}

fn default_quality_status() -> String {
    "unavailable".to_owned()
}

/// One page of guest search results plus the opaque cursor for the next page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuestSearchPage {
    /// Results for this page.
    pub results: Vec<GuestSearchItem>,
    /// Opaque next-page cursor, `None` when there are no more pages.
    pub next_cursor: Option<String>,
}

/// Host search duration filter configuration returned with guest search responses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestSearchDurationFilter {
    /// Whether the duration filter is enabled (default on in Master Settings).
    pub enabled: bool,
    /// Maximum duration in minutes; results must be strictly shorter and have a known duration.
    pub minutes: u32,
}

/// Structured autocomplete suggestion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestSuggestion {
    /// Suggestion kind: `"artist"` or `"query"`.
    #[serde(default = "default_suggestion_kind")]
    pub kind: String,
    /// Display text/query for this suggestion.
    #[serde(default)]
    pub text: String,
    /// Artist name for artist suggestions (same as `text` when omitted by a provider).
    #[serde(default)]
    pub artist: Option<String>,
    /// Provider key (`youtube`, `soundcloud`, `local`) when known.
    #[serde(default)]
    pub provider: Option<String>,
    /// Optional same-origin cached avatar URL; never an external URL.
    #[serde(default)]
    pub icon_url: Option<String>,
    /// Whether the host has cached media for this suggestion.
    #[serde(default)]
    pub cached: bool,
    /// Whether this suggestion comes from the local collection.
    #[serde(default)]
    pub local: bool,
}

impl Default for GuestSuggestion {
    fn default() -> Self {
        Self {
            kind: default_suggestion_kind(),
            text: String::new(),
            artist: None,
            provider: None,
            icon_url: None,
            cached: false,
            local: false,
        }
    }
}

impl GuestSuggestion {
    /// Builds a plain query suggestion (used for legacy string suggestions).
    #[must_use]
    pub fn query(text: impl Into<String>) -> Self {
        Self {
            kind: "query".to_owned(),
            text: text.into(),
            ..Self::default()
        }
    }
}

/// Host-verified cache/local badge hook for a track key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestTrackBadges {
    /// Whether host-verified cached audio exists.
    #[serde(default)]
    pub cached: bool,
    /// Host-verified origin: `"cache"`, `"folder"` or `None`.
    #[serde(default)]
    pub origin: Option<String>,
}

/// One validated item in a `/api/quality` batch request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestQualityItem {
    /// Provider key (`youtube`, `soundcloud`, `local`).
    pub provider: String,
    /// Provider-specific identifier.
    pub source_id: String,
}

/// Request body for `POST /api/quality`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestQualityRequest {
    /// Requested tracks (1..=20 after validation).
    #[serde(default)]
    pub items: Vec<GuestQualityItem>,
}

/// One resolved quality item returned by `POST /api/quality`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestQualityResult {
    /// Provider key.
    #[serde(default = "default_provider")]
    pub provider: String,
    /// Provider-specific identifier.
    #[serde(default)]
    pub source_id: String,
    /// Status: `"resolved"`, `"unavailable"` or `"unsupported"`.
    #[serde(default = "default_quality_status")]
    pub status: String,
    /// Structured quality metadata when resolved.
    #[serde(default)]
    pub quality: Option<GuestQualityInfo>,
}

impl Default for GuestQualityResult {
    fn default() -> Self {
        Self {
            provider: default_provider(),
            source_id: String::new(),
            status: default_quality_status(),
            quality: None,
        }
    }
}

/// Response body for `POST /api/quality`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestQualityResponse {
    /// Quality results in request order.
    #[serde(default)]
    pub results: Vec<GuestQualityResult>,
}

/// A thumbnail returned by a host-provided thumbnail proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestThumbnail {
    /// Image MIME type (for example `image/jpeg`).
    pub content_type: String,
    /// Bounded image bytes.
    pub bytes: Vec<u8>,
}

/// Host-provided thumbnail backend used by `GET /api/thumbnail/{provider}/{source_id}`.
pub trait GuestThumbnailProvider: Send + Sync {
    /// Resolves and downloads a thumbnail, returning `Ok(None)` when unavailable.
    fn thumbnail(&self, provider: &str, source_id: &str) -> Result<Option<GuestThumbnail>, String>;
}

/// Host-provided search backend used by `POST /api/search`, `/api/suggest` and `/api/quality`.
///
/// Implementations may block on network I/O: the server calls provider methods from a blocking
/// worker thread so its own runtime is never blocked. Host implementations are expected to use
/// the shared discovery service so caches and in-flight deduplication are shared across Master,
/// Guest and TV.
pub trait GuestSearchProvider: Send + Sync {
    /// Searches for `query` and returns at most `limit` results.
    ///
    /// Errors are reported to guests as a bounded, sanitized message with HTTP status 502.
    fn search(&self, query: &str, limit: usize) -> Result<Vec<GuestSearchItem>, String>;

    /// Searches one page, defaulting to the legacy single-page [`Self::search`] behavior.
    fn search_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GuestSearchPage, String> {
        let _ = cursor;
        Ok(GuestSearchPage {
            results: self.search(query, limit)?,
            next_cursor: None,
        })
    }

    /// Searches one page with an optional validated artist filter, defaulting to
    /// [`Self::search_page`] for providers that do not implement artist scoping.
    ///
    /// Host adapters implementing the shared discovery service should override this method and
    /// return `Err("cursor_expired: ...")` (or [`ERROR_CODE_CURSOR_EXPIRED`]) when a cursor state
    /// was evicted or is bound to a different query/artist/provider fingerprint.
    fn search_page_with_artist(
        &self,
        query: &str,
        artist: Option<&str>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GuestSearchPage, String> {
        let _ = artist;
        self.search_page(query, cursor, limit)
    }

    /// Returns legacy autocomplete suggestion strings for a partially typed query.
    fn suggestions(&self, _query: &str, _limit: usize) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    /// Returns structured suggestions, defaulting to mapping legacy [`Self::suggestions`] strings
    /// into plain query suggestions.
    fn suggest_structured(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<GuestSuggestion>, String> {
        Ok(self
            .suggestions(query, limit)?
            .into_iter()
            .filter(|text| !text.trim().is_empty())
            .map(GuestSuggestion::query)
            .collect())
    }

    /// Resolves structured quality metadata for a validated batch of at most 20 tracks.
    ///
    /// The default reports every item as `"unsupported"` so legacy providers keep working.
    fn quality_batch(&self, items: &[GuestQualityItem]) -> Result<Vec<GuestQualityResult>, String> {
        Ok(items
            .iter()
            .map(|item| GuestQualityResult {
                provider: item.provider.clone(),
                source_id: item.source_id.clone(),
                status: "unsupported".to_owned(),
                quality: None,
            })
            .collect())
    }

    /// Looks up host-verified cached/local availability for a track key.
    ///
    /// The default returns `None`; guest submissions never set cached/local flags themselves.
    fn track_badges(&self, _provider: &str, _source_id: &str) -> Option<GuestTrackBadges> {
        None
    }

    /// Resolves an allowlisted YouTube/SoundCloud track URL into a sanitized search item.
    ///
    /// The default reports URL resolution as unsupported so legacy providers keep working.
    fn resolve_url(&self, _url: &str) -> Result<Option<GuestSearchItem>, String> {
        Err("url_resolution_unsupported: URL resolution is unavailable".to_owned())
    }

    /// Returns the host-configured duration filter to apply client-side to search results.
    fn duration_filter(&self) -> Option<GuestSearchDurationFilter> {
        None
    }
}

/// Validates a source id used in thumbnail URLs, quality batches and provider calls.
pub(crate) fn validate_source_id(raw: &str) -> Result<&str, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err("invalid source id");
    }
    if !trimmed
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':'))
    {
        return Err("invalid source id");
    }
    Ok(trimmed)
}

/// Validates and trims a raw guest search query.
pub(crate) fn validate_query(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("query must not be empty");
    }
    if trimmed.chars().any(char::is_control) {
        return Err("query must not contain control characters");
    }
    if trimmed.chars().count() > MAX_SEARCH_QUERY_CHARS {
        return Err("query must be at most 200 characters");
    }
    Ok(trimmed.to_owned())
}

/// Validates and canonicalizes an allowlisted YouTube/SoundCloud track URL.
pub(crate) fn validate_music_url(raw: &str) -> Result<String, &'static str> {
    if raw.trim().is_empty() {
        return Err("url must not be empty");
    }
    if raw.chars().any(char::is_control) {
        return Err("url must not contain control characters");
    }
    if raw.chars().count() > party_media::MAX_MUSIC_URL_CHARS {
        return Err("url is too long");
    }
    party_media::parse_music_url(raw)
        .map(|parsed| parsed.canonical_url())
        .map_err(|_| "unsupported or malformed music URL")
}

/// Validates an optional artist filter: at most 200 Unicode scalars, no control characters.
///
/// Blank/whitespace values are treated as no filter.
pub fn validate_artist_filter(raw: Option<&str>) -> Result<Option<String>, &'static str> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().any(char::is_control) {
        return Err("artist filter must not contain control characters");
    }
    if trimmed.chars().count() > MAX_ARTIST_FILTER_CHARS {
        return Err("artist filter must be at most 200 characters");
    }
    Ok(Some(trimmed.to_owned()))
}

/// Validates an optional opaque search cursor (bounded length, no control characters).
pub fn validate_cursor(raw: Option<&str>) -> Result<Option<String>, &'static str> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_SEARCH_CURSOR_CHARS || trimmed.chars().any(char::is_control) {
        return Err("invalid search cursor");
    }
    Ok(Some(trimmed.to_owned()))
}

/// Validates and normalizes a `/api/quality` batch (1..=20 allowlisted provider/source ids).
pub fn validate_quality_batch(
    items: &[GuestQualityItem],
) -> Result<Vec<GuestQualityItem>, &'static str> {
    if items.is_empty() || items.len() > MAX_QUALITY_BATCH_ITEMS {
        return Err("quality request must contain 1..=20 items");
    }
    let mut normalized = Vec::with_capacity(items.len());
    for item in items {
        let provider = item.provider.trim().to_ascii_lowercase();
        if !QUALITY_PROVIDERS.contains(&provider.as_str()) {
            return Err("quality provider is not supported");
        }
        let source_id = validate_source_id(&item.source_id)?;
        normalized.push(GuestQualityItem {
            provider,
            source_id: source_id.to_owned(),
        });
    }
    Ok(normalized)
}

/// Sanitizes a provider error for guests: strips control characters, collapses whitespace,
/// redacts the submitted query, and bounds the message length.
pub(crate) fn sanitize_provider_error(message: &str, query: &str) -> String {
    let mut cleaned = String::new();
    let mut pending_space = false;
    for ch in message.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !cleaned.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            cleaned.push(' ');
            pending_space = false;
        }
        cleaned.push(ch);
    }
    let mut text = if cleaned.is_empty() {
        "search provider failed".to_owned()
    } else {
        cleaned
    };
    let query = query.trim();
    if !query.is_empty() && text.contains(query) {
        text = text.replace(query, "[redacted]");
    }
    // Never echo raw URLs (which may contain signed tokens) or local paths from upstream errors.
    text = text
        .split_whitespace()
        .map(|token| {
            if token.starts_with("http://")
                || token.starts_with("https://")
                || token.starts_with("file://")
            {
                "[url redacted]"
            } else if token.starts_with('/') || token.contains(":\\") {
                "[path redacted]"
            } else {
                token
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if text.chars().count() > MAX_PROVIDER_ERROR_CHARS {
        let mut truncated: String = text
            .chars()
            .take(MAX_PROVIDER_ERROR_CHARS.saturating_sub(3))
            .collect();
        truncated.push_str("...");
        text = truncated;
    }
    text
}

/// Extracts a structured error code prefix returned by the host provider, if any.
///
/// Providers signal structured failures with strings such as `"cursor_expired: state evicted"`
/// or `"cursor_expired"`. Any free-form provider message maps to `None` and is sanitized as a
/// generic upstream failure.
pub(crate) fn provider_error_code(message: &str) -> Option<&'static str> {
    let lower = message.trim().to_ascii_lowercase();
    let has_code = |code: &str| {
        lower.strip_prefix(code).is_some_and(|rest| {
            rest.is_empty()
                || rest.starts_with(':')
                || rest.starts_with(' ')
                || rest.starts_with('-')
                || rest.starts_with('=')
        })
    };
    for code in [
        ERROR_CODE_CURSOR_EXPIRED,
        ERROR_CODE_INVALID_ARTIST,
        ERROR_CODE_INVALID_QUALITY_BATCH,
    ] {
        if has_code(code) {
            return Some(code);
        }
    }
    if lower.contains("\"code\":\"cursor_expired\"")
        || lower.contains("\"code\": \"cursor_expired\"")
    {
        return Some(ERROR_CODE_CURSOR_EXPIRED);
    }
    if lower.contains("cursor")
        && (lower.contains("expired")
            || lower.contains("mismatch")
            || lower == "invalid search cursor"
            || lower.starts_with("invalid search cursor"))
    {
        return Some(ERROR_CODE_CURSOR_EXPIRED);
    }
    None
}

/// Cleans bounded display metadata: strips control characters, collapses whitespace and truncates.
fn clean_text(raw: &str, max_chars: usize) -> Option<String> {
    let mut cleaned = String::new();
    let mut pending_space = false;
    let mut count = 0usize;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !cleaned.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        if pending_space {
            if count >= max_chars {
                break;
            }
            cleaned.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= max_chars {
            break;
        }
        cleaned.push(ch);
        count += 1;
    }
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn clean_lower(raw: &str, max_chars: usize) -> Option<String> {
    clean_text(raw, max_chars).map(|value| value.to_ascii_lowercase())
}

fn sanitize_origin(raw: Option<&str>) -> Option<String> {
    let normalized = raw?.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "cache" | "folder" => Some(normalized),
        _ => None,
    }
}

fn sanitize_same_origin_path(raw: &str, max_len: usize) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > max_len
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
        || !trimmed.starts_with('/')
        || trimmed.starts_with("//")
        || trimmed.contains('\\')
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn clean_quality_token(raw: &str, max_chars: usize) -> Option<String> {
    let normalized = clean_lower(raw, max_chars)?;
    if normalized
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        Some(normalized)
    } else {
        None
    }
}

/// Sanitizes structured quality metadata, removing unbounded/unsafe text values.
pub(crate) fn sanitize_quality_info(info: GuestQualityInfo) -> GuestQualityInfo {
    GuestQualityInfo {
        tier: info.tier,
        codec: info
            .codec
            .as_deref()
            .and_then(|value| clean_quality_token(value, 32)),
        container: info
            .container
            .as_deref()
            .and_then(|value| clean_quality_token(value, 16)),
        bitrate_kbps: info
            .bitrate_kbps
            .filter(|value| (1..=10_000).contains(value)),
        sample_rate_hz: info
            .sample_rate_hz
            .filter(|value| (1..=1_000_000).contains(value)),
        bit_depth: info.bit_depth.filter(|value| (1..=64).contains(value)),
        channels: info.channels.filter(|value| (1..=32).contains(value)),
        protocol: info
            .protocol
            .as_deref()
            .and_then(|value| clean_quality_token(value, MAX_QUALITY_TEXT_CHARS)),
    }
}

fn quality_is_meaningful(info: &GuestQualityInfo) -> bool {
    info.tier != GuestQualityTier::Unknown
        || info.codec.is_some()
        || info.container.is_some()
        || info.bitrate_kbps.is_some()
        || info.sample_rate_hz.is_some()
        || info.bit_depth.is_some()
        || info.channels.is_some()
        || info.protocol.is_some()
}

/// Sanitizes quality metadata and drops empty/unknown-only placeholders.
pub(crate) fn sanitize_quality_option(raw: Option<GuestQualityInfo>) -> Option<GuestQualityInfo> {
    raw.map(sanitize_quality_info).filter(quality_is_meaningful)
}

/// Sanitizes one search result before it is exposed to a guest/TV client.
///
/// Invalid items (empty title/source id) are omitted. Host-verified cached/origin flags are
/// normalized to the bounded vocabulary; unsafe strings and URLs are dropped.
pub(crate) fn sanitize_search_item(item: GuestSearchItem) -> Option<GuestSearchItem> {
    let provider = clean_lower(&item.provider, MAX_PROVIDER_CHARS).unwrap_or_else(default_provider);
    let source_id = item.source_id.trim();
    if source_id.is_empty()
        || source_id.chars().count() > MAX_SOURCE_ID_CHARS
        || source_id.chars().any(char::is_control)
    {
        return None;
    }
    let title = clean_text(&item.title, MAX_TITLE_CHARS)?;
    let artist = item
        .artist
        .as_deref()
        .and_then(|value| clean_text(value, MAX_METADATA_TEXT_CHARS));
    let thumbnail_url = item
        .thumbnail_url
        .as_deref()
        .and_then(|url| sanitize_same_origin_path(url, MAX_ICON_URL_CHARS));
    let origin = sanitize_origin(item.origin.as_deref());
    let local = item.local || origin.as_deref() == Some("folder") || provider == "local";
    let album = item
        .album
        .as_deref()
        .and_then(|value| clean_text(value, MAX_METADATA_TEXT_CHARS));
    let album_artist = item
        .album_artist
        .as_deref()
        .and_then(|value| clean_text(value, MAX_METADATA_TEXT_CHARS));
    let track_number = item
        .track_number
        .filter(|value| (1..=10_000).contains(value));
    let year = item.year.filter(|value| (1..=9999).contains(value));
    let merge_key = clean_text(&item.merge_key, MAX_MERGE_KEY_CHARS)
        .unwrap_or_else(|| format!("{provider}:{source_id}"));
    let sources = item
        .sources
        .into_iter()
        .take(MAX_SEARCH_SOURCES)
        .filter_map(sanitize_search_source)
        .collect();
    let quality = sanitize_quality_option(item.quality);
    Some(GuestSearchItem {
        provider,
        source_id: source_id.to_owned(),
        title,
        artist,
        duration_secs: item.duration_secs,
        thumbnail_url,
        cached: item.cached,
        origin,
        local,
        album,
        album_artist,
        track_number,
        year,
        merge_key,
        sources,
        quality,
    })
}

fn sanitize_search_source(source: GuestSearchSource) -> Option<GuestSearchSource> {
    let provider = clean_lower(&source.provider, MAX_PROVIDER_CHARS)?;
    let source_id = source.source_id.trim();
    if source_id.is_empty()
        || source_id.chars().count() > MAX_SOURCE_ID_CHARS
        || source_id.chars().any(char::is_control)
    {
        return None;
    }
    Some(GuestSearchSource {
        provider,
        source_id: source_id.to_owned(),
        cached: source.cached,
        origin: sanitize_origin(source.origin.as_deref()),
        quality: sanitize_quality_option(source.quality),
    })
}

/// Sanitizes one autocomplete suggestion before returning it to guests.
pub(crate) fn sanitize_suggestion(suggestion: GuestSuggestion) -> Option<GuestSuggestion> {
    let text = clean_text(&suggestion.text, MAX_METADATA_TEXT_CHARS)?;
    let kind = if suggestion.kind.trim().eq_ignore_ascii_case("artist") {
        "artist"
    } else {
        "query"
    };
    let mut artist = suggestion
        .artist
        .as_deref()
        .and_then(|value| clean_text(value, MAX_METADATA_TEXT_CHARS));
    if kind == "artist" && artist.is_none() {
        artist = Some(text.clone());
    }
    let provider = suggestion.provider.as_deref().and_then(|raw| {
        let normalized = raw.trim().to_ascii_lowercase();
        QUALITY_PROVIDERS
            .contains(&normalized.as_str())
            .then_some(normalized)
    });
    let icon_url = suggestion
        .icon_url
        .as_deref()
        .and_then(|url| sanitize_same_origin_path(url, MAX_ICON_URL_CHARS));
    let local = suggestion.local || provider.as_deref() == Some("local");
    Some(GuestSuggestion {
        kind: kind.to_owned(),
        text,
        artist,
        provider,
        icon_url,
        cached: suggestion.cached,
        local,
    })
}

/// Maps a provider quality status into the frozen `resolved`/`unavailable`/`unsupported` set.
pub(crate) fn sanitize_quality_status(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "resolved" => "resolved",
        "unsupported" => "unsupported",
        _ => "unavailable",
    }
}

/// Builds the sanitized result for one requested quality item.
///
/// Only structured metadata is exposed; resolved results without meaningful quality fall back
/// to `"unavailable"`.
pub(crate) fn sanitize_quality_result(
    item: &GuestQualityItem,
    result: Option<GuestQualityResult>,
) -> GuestQualityResult {
    let status = result.as_ref().map_or("unavailable", |value| {
        sanitize_quality_status(&value.status)
    });
    let quality = if status == "resolved" {
        result.and_then(|value| sanitize_quality_option(value.quality))
    } else {
        None
    };
    let status = if status == "resolved" && quality.is_none() {
        "unavailable"
    } else {
        status
    };
    GuestQualityResult {
        provider: item.provider.clone(),
        source_id: item.source_id.clone(),
        status: status.to_owned(),
        quality: if status == "resolved" { quality } else { None },
    }
}

/// Per-server concurrency gate that allows at most one in-flight search per session.
#[derive(Clone, Debug, Default)]
pub(crate) struct SearchGate {
    active: Arc<Mutex<HashSet<String>>>,
}

impl SearchGate {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Reserves the search slot for `session_id`, returning a permit that releases it on drop.
    pub(crate) fn try_acquire(&self, session_id: &str) -> Option<SearchPermit> {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        if !active.insert(session_id.to_owned()) {
            return None;
        }
        Some(SearchPermit {
            gate: self.clone(),
            session_id: session_id.to_owned(),
        })
    }

    /// Waits briefly for the session's search slot so rapid repeated submissions serialize
    /// instead of immediately failing with a busy response.
    pub(crate) async fn acquire(
        &self,
        session_id: &str,
        timeout: Duration,
    ) -> Option<SearchPermit> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(permit) = self.try_acquire(session_id) {
                return Some(permit);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            tokio::time::sleep((deadline - now).min(Duration::from_millis(25))).await;
        }
    }
}

/// Releases the session's search slot when dropped.
pub(crate) struct SearchPermit {
    gate: SearchGate,
    session_id: String,
}

impl Drop for SearchPermit {
    fn drop(&mut self) {
        let mut active = self
            .gate
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        active.remove(&self.session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_validation_trims_and_rejects_bad_input() {
        assert_eq!(validate_query("  daft punk  ").unwrap(), "daft punk");
        assert_eq!(validate_query(&"a".repeat(200)).unwrap().len(), 200);
        assert!(validate_query("").is_err());
        assert!(validate_query("   ").is_err());
        assert!(validate_query(&"a".repeat(201)).is_err());
        assert!(validate_query("line\nbreak").is_err());
        assert!(validate_query("tab\there").is_err());
        // Multi-byte characters count as one scalar each.
        assert_eq!(
            validate_query(&"é".repeat(200)).unwrap().chars().count(),
            200
        );
        assert!(validate_query(&"é".repeat(201)).is_err());
    }

    #[test]
    fn artist_filter_and_cursor_validation_bound_and_sanitize() {
        assert_eq!(validate_artist_filter(None).unwrap(), None);
        assert_eq!(validate_artist_filter(Some("   ")).unwrap(), None);
        assert_eq!(
            validate_artist_filter(Some("  Daft Punk ")).unwrap(),
            Some("Daft Punk".to_owned())
        );
        assert_eq!(
            validate_artist_filter(Some(&"é".repeat(200)))
                .unwrap()
                .unwrap()
                .chars()
                .count(),
            200
        );
        assert!(validate_artist_filter(Some(&"é".repeat(201))).is_err());
        assert!(validate_artist_filter(Some("line\nbreak")).is_err());
        assert!(validate_artist_filter(Some("tab\there")).is_err());

        assert_eq!(validate_cursor(None).unwrap(), None);
        assert_eq!(validate_cursor(Some("  ")).unwrap(), None);
        assert_eq!(
            validate_cursor(Some(" page-2 ")).unwrap(),
            Some("page-2".to_owned())
        );
        assert!(validate_cursor(Some(&"x".repeat(1025))).is_err());
        assert!(validate_cursor(Some("bad\u{0007}cursor")).is_err());
    }

    #[test]
    fn quality_batch_validation_enforces_limits_providers_and_source_ids() {
        let item = |provider: &str, source_id: &str| GuestQualityItem {
            provider: provider.to_owned(),
            source_id: source_id.to_owned(),
        };
        assert!(validate_quality_batch(&[]).is_err());
        let too_many: Vec<_> = (0..21)
            .map(|index| item("youtube", &format!("vid-{index}")))
            .collect();
        assert!(validate_quality_batch(&too_many).is_err());
        let normalized = validate_quality_batch(&[
            item(" YouTube ", "abc-123"),
            item("soundcloud", "123:456"),
            item("LOCAL", "track_1"),
        ])
        .expect("valid batch");
        assert_eq!(normalized[0].provider, "youtube");
        assert_eq!(normalized[1].provider, "soundcloud");
        assert_eq!(normalized[2].provider, "local");
        assert!(validate_quality_batch(&[item("spotify", "abc")]).is_err());
        assert!(validate_quality_batch(&[item("youtube", "bad/source")]).is_err());
        assert!(validate_quality_batch(&[item("youtube", "")]).is_err());
        assert!(validate_quality_batch(&[item("youtube", &"x".repeat(129))]).is_err());
    }

    #[test]
    fn provider_errors_are_sanitized_redacted_and_bounded() {
        let query = "secret song";
        let raw = format!("upstream failed for {query}\n\t{}", "x".repeat(400));
        let sanitized = sanitize_provider_error(&raw, query);
        assert!(sanitized.chars().count() <= MAX_PROVIDER_ERROR_CHARS);
        assert!(!sanitized.contains(query));
        assert!(sanitized.contains("[redacted]"));
        assert!(!sanitized.chars().any(char::is_control));
        assert_eq!(
            sanitize_provider_error(" \n\t ", query),
            "search provider failed"
        );
    }

    #[test]
    fn structured_provider_error_codes_are_detected() {
        assert_eq!(
            provider_error_code("cursor_expired: state evicted"),
            Some(ERROR_CODE_CURSOR_EXPIRED)
        );
        assert_eq!(
            provider_error_code("cursor_expired"),
            Some(ERROR_CODE_CURSOR_EXPIRED)
        );
        assert_eq!(
            provider_error_code("Cursor_Expired - stale cursor"),
            Some(ERROR_CODE_CURSOR_EXPIRED)
        );
        assert_eq!(
            provider_error_code("invalid_artist: unsupported"),
            Some(ERROR_CODE_INVALID_ARTIST)
        );
        assert_eq!(
            provider_error_code("invalid search cursor"),
            Some(ERROR_CODE_CURSOR_EXPIRED)
        );
        assert_eq!(provider_error_code("upstream timeout"), None);
    }

    #[test]
    fn legacy_search_item_alias_and_defaults_deserialize() {
        let legacy: GuestSearchItem = serde_json::from_value(serde_json::json!({
            "provider": "youtube",
            "source_id": "vid-1",
            "title": "Legacy",
            "author": "Daft Punk",
            "duration_secs": null
        }))
        .expect("legacy item");
        assert_eq!(legacy.artist.as_deref(), Some("Daft Punk"));
        assert!(!legacy.cached);
        assert!(!legacy.local);
        assert_eq!(legacy.origin, None);
        assert_eq!(legacy.merge_key, "");
        assert!(legacy.sources.is_empty());
        assert_eq!(legacy.quality, None);

        let serialized = serde_json::to_value(&legacy).expect("serialize");
        assert_eq!(serialized["artist"], "Daft Punk");
        assert!(serialized.get("author").is_none());
    }

    #[test]
    fn search_item_and_suggestion_sanitization_strips_unsafe_values() {
        let item = sanitize_search_item(GuestSearchItem {
            provider: " YouTube ".to_owned(),
            source_id: "vid-1".to_owned(),
            title: "  Song\nTitle  ".to_owned(),
            artist: Some("  Artist\tName ".to_owned()),
            origin: Some("folder".to_owned()),
            local: false,
            album: Some(" Album\nName ".to_owned()),
            thumbnail_url: Some("https://example.test/thumb.jpg".to_owned()),
            merge_key: String::new(),
            sources: vec![GuestSearchSource {
                provider: "soundcloud".to_owned(),
                source_id: "123".to_owned(),
                cached: true,
                origin: Some("cache".to_owned()),
                quality: Some(GuestQualityInfo {
                    tier: GuestQualityTier::High,
                    codec: Some(" AAC ".to_owned()),
                    bitrate_kbps: Some(160),
                    ..GuestQualityInfo::default()
                }),
            }],
            quality: Some(GuestQualityInfo {
                tier: GuestQualityTier::High,
                codec: Some(" AAC ".to_owned()),
                bitrate_kbps: Some(0),
                ..GuestQualityInfo::default()
            }),
            ..GuestSearchItem::default()
        })
        .expect("sanitized item");
        assert_eq!(item.provider, "youtube");
        assert_eq!(item.title, "Song Title");
        assert_eq!(item.artist.as_deref(), Some("Artist Name"));
        assert_eq!(item.origin.as_deref(), Some("folder"));
        assert!(item.local);
        assert_eq!(item.album.as_deref(), Some("Album Name"));
        assert_eq!(item.thumbnail_url, None);
        assert_eq!(item.merge_key, "youtube:vid-1");
        assert_eq!(item.sources.len(), 1);
        assert_eq!(
            item.sources[0].quality.as_ref().unwrap().codec.as_deref(),
            Some("aac")
        );
        let quality = item.quality.expect("quality");
        assert_eq!(quality.codec.as_deref(), Some("aac"));
        assert_eq!(quality.bitrate_kbps, None);

        let suggestion = sanitize_suggestion(GuestSuggestion {
            kind: "artist".to_owned(),
            text: " Daft Punk ".to_owned(),
            artist: None,
            provider: Some("YouTube".to_owned()),
            icon_url: Some("https://evil.example/avatar.png".to_owned()),
            cached: true,
            local: false,
        })
        .expect("suggestion");
        assert_eq!(suggestion.kind, "artist");
        assert_eq!(suggestion.text, "Daft Punk");
        assert_eq!(suggestion.artist.as_deref(), Some("Daft Punk"));
        assert_eq!(suggestion.provider.as_deref(), Some("youtube"));
        assert_eq!(suggestion.icon_url, None);
        assert!(suggestion.cached);

        let same_origin = sanitize_suggestion(GuestSuggestion {
            kind: "artist".to_owned(),
            text: "Artist".to_owned(),
            icon_url: Some("/api/artist-avatar/local/abc".to_owned()),
            ..GuestSuggestion::default()
        })
        .expect("same origin avatar");
        assert_eq!(
            same_origin.icon_url.as_deref(),
            Some("/api/artist-avatar/local/abc")
        );
    }

    #[test]
    fn quality_results_drop_untrusted_statuses_and_meaningless_metadata() {
        let item = GuestQualityItem {
            provider: "youtube".to_owned(),
            source_id: "vid-1".to_owned(),
        };
        let resolved = sanitize_quality_result(
            &item,
            Some(GuestQualityResult {
                provider: "youtube".to_owned(),
                source_id: "vid-1".to_owned(),
                status: "resolved".to_owned(),
                quality: Some(GuestQualityInfo {
                    tier: GuestQualityTier::High,
                    codec: Some("opus".to_owned()),
                    bitrate_kbps: Some(160),
                    ..GuestQualityInfo::default()
                }),
            }),
        );
        assert_eq!(resolved.status, "resolved");
        assert!(resolved.quality.is_some());

        let unknown_only = sanitize_quality_result(
            &item,
            Some(GuestQualityResult {
                status: "resolved".to_owned(),
                quality: Some(GuestQualityInfo::default()),
                ..GuestQualityResult::default()
            }),
        );
        assert_eq!(unknown_only.status, "unavailable");
        assert_eq!(unknown_only.quality, None);

        let weird = sanitize_quality_result(
            &item,
            Some(GuestQualityResult {
                status: "weird status".to_owned(),
                quality: Some(GuestQualityInfo {
                    tier: GuestQualityTier::Low,
                    bitrate_kbps: Some(64),
                    ..GuestQualityInfo::default()
                }),
                ..GuestQualityResult::default()
            }),
        );
        assert_eq!(weird.status, "unavailable");
        assert_eq!(weird.quality, None);
    }

    #[test]
    fn default_trait_methods_keep_legacy_providers_working() {
        struct LegacyProvider;
        impl GuestSearchProvider for LegacyProvider {
            fn search(&self, query: &str, limit: usize) -> Result<Vec<GuestSearchItem>, String> {
                Ok(vec![GuestSearchItem {
                    source_id: format!("{query}-{limit}"),
                    title: "Legacy result".to_owned(),
                    ..GuestSearchItem::default()
                }])
            }

            fn suggestions(&self, query: &str, _limit: usize) -> Result<Vec<String>, String> {
                Ok(vec![format!("{query} suggestion")])
            }
        }

        let provider = LegacyProvider;
        let page = provider
            .search_page_with_artist("daft", Some("Daft Punk"), None, 8)
            .expect("default page");
        assert_eq!(page.results.len(), 1);
        assert_eq!(page.results[0].source_id, "daft-8");
        assert_eq!(page.next_cursor, None);
        let suggestions = provider
            .suggest_structured("daft", 8)
            .expect("default suggestions");
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].kind, "query");
        assert_eq!(suggestions[0].text, "daft suggestion");
        let quality = provider
            .quality_batch(&[GuestQualityItem {
                provider: "youtube".to_owned(),
                source_id: "vid-1".to_owned(),
            }])
            .expect("default quality");
        assert_eq!(quality.len(), 1);
        assert_eq!(quality[0].status, "unsupported");
        assert_eq!(provider.track_badges("youtube", "vid-1"), None);
    }

    #[test]
    fn search_gate_allows_one_search_per_session() {
        let gate = SearchGate::new();
        let first = gate.try_acquire("session-a").expect("first permit");
        assert!(gate.try_acquire("session-a").is_none());
        let other = gate.try_acquire("session-b").expect("other session");
        drop(first);
        assert!(gate.try_acquire("session-a").is_some());
        drop(other);
    }

    #[tokio::test]
    async fn search_gate_waits_for_in_flight_search_and_times_out() {
        let gate = SearchGate::new();
        let first = gate.try_acquire("session-a").expect("first permit");
        assert!(
            gate.acquire("session-a", Duration::from_millis(20))
                .await
                .is_none()
        );
        let waiter = async {
            gate.acquire("session-a", Duration::from_secs(1))
                .await
                .is_some()
        };
        let releaser = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            drop(first);
        };
        let (acquired, ()) = tokio::join!(waiter, releaser);
        assert!(acquired);
    }
}
