//! Provider contract, shared request/response types and provider-agnostic validation.

use serde_json::Value;
use thiserror::Error;

use crate::discovery::QualityInfo;

/// Maximum length, in Unicode scalar values, of a trimmed search query.
pub const MAX_QUERY_CHARS: usize = 200;

/// Smallest accepted search result limit.
pub const MIN_SEARCH_LIMIT: usize = 1;

/// Largest accepted search result limit.
pub const MAX_SEARCH_LIMIT: usize = 20;

/// Errors returned by media search providers.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum MediaError {
    /// The search query is empty, too long, or contains control characters.
    #[error("invalid query: {0}")]
    InvalidQuery(String),

    /// The requested result limit is outside the accepted range.
    #[error("invalid limit {limit}: must be between {min} and {max}")]
    InvalidLimit {
        /// Limit supplied by the caller.
        limit: usize,
        /// Smallest accepted limit.
        min: usize,
        /// Largest accepted limit.
        max: usize,
    },

    /// Provider configuration is invalid (for example an unsafe Invidious base URL).
    #[error("invalid provider configuration: {0}")]
    InvalidConfig(String),

    /// A provider-specific track or video identifier is malformed.
    #[error("invalid source id: {0}")]
    InvalidSourceId(String),

    /// The provider backend cannot be started or is not usable.
    #[error("provider unavailable: {0}")]
    ProviderUnavailable(String),

    /// Network transport failure while talking to a provider.
    #[error("transport error: {0}")]
    Transport(String),

    /// An upstream payload could not be parsed.
    #[error("parse error: {0}")]
    Parse(String),

    /// An upstream command or service reported a failure.
    #[error("upstream error: {0}")]
    Upstream(String),

    /// The operation was cancelled by the caller (for example a skipped track download).
    #[error("operation cancelled")]
    Cancelled,
}

/// A provider-agnostic search request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchRequest {
    /// Raw user query; providers trim and validate it before use.
    pub query: String,
    /// Requested maximum number of results; providers clamp it to `1..=20`.
    pub limit: usize,
}

/// A [`SearchRequest`] normalized and strictly validated by [`SearchRequest::validate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedSearch {
    /// Trimmed query text.
    pub query: String,
    /// Requested result limit, guaranteed to be within `1..=20`.
    pub limit: usize,
}

impl SearchRequest {
    /// Builds a request without validating it.
    #[must_use]
    pub fn new(query: impl Into<String>, limit: usize) -> Self {
        Self {
            query: query.into(),
            limit,
        }
    }

    /// Strictly validates the request for callers at a trust boundary.
    ///
    /// The query is trimmed and must contain between 1 and [`MAX_QUERY_CHARS`] characters with
    /// no control characters. The limit must be within [`MIN_SEARCH_LIMIT`]`..=`[`MAX_SEARCH_LIMIT`].
    /// Use this to reject invalid guest input before dispatch. Providers additionally validate
    /// the query and clamp the limit defensively, because requests can be built from public
    /// fields directly.
    pub fn validate(&self) -> Result<ValidatedSearch, MediaError> {
        let query = normalize_query(&self.query)?;
        let limit = validate_limit(self.limit)?;
        Ok(ValidatedSearch { query, limit })
    }
}

/// A single search result returned by a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResult {
    /// Stable provider identifier, for example `yt-dlp` or `invidious`.
    pub provider: String,
    /// Provider-specific identifier, for example a YouTube video id.
    pub source_id: String,
    /// Human-readable title.
    pub title: String,
    /// Author, channel or uploader when known.
    pub author: Option<String>,
    /// Duration in whole seconds when known.
    pub duration_secs: Option<u64>,
    /// Canonical webpage URL when the provider exposes one.
    pub url: Option<String>,
    /// Upstream thumbnail/artwork URL when known (validated by the thumbnail proxy).
    pub thumbnail_url: Option<String>,
    /// Canonical artist name when the provider exposes one (authors remain in `author`).
    pub artist: Option<String>,
    /// Album name only when structured provider/host metadata actually supplies it.
    pub album: Option<String>,
    /// Album artist metadata when supplied.
    pub album_artist: Option<String>,
    /// Track number metadata when supplied.
    pub track_number: Option<u32>,
    /// Release year metadata when supplied.
    pub year: Option<u32>,
    /// Immediate quality hint derived from the provider search payload without extra requests.
    pub quality_hint: Option<QualityInfo>,
}

/// Authoritative track metadata resolved from a provider for a known source id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackMetadata {
    /// Track/video title when available.
    pub title: Option<String>,
    /// Artist/channel/uploader name when available.
    pub artist: Option<String>,
}

/// One page of provider search results with an opaque continuation cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchPage {
    /// Results for this page, in provider order.
    pub results: Vec<SearchResult>,
    /// Cursor to request the next page, `None` when exhausted.
    pub next_cursor: Option<String>,
}

/// A search/metadata backend.
pub trait MediaProvider {
    /// Stable provider identifier used in [`SearchResult::provider`].
    fn name(&self) -> &'static str;

    /// Searches the provider and returns at most the clamped request limit results.
    ///
    /// Implementations validate the query (returning [`MediaError::InvalidQuery`] when invalid)
    /// and clamp the limit to `1..=20`.
    fn search(&self, request: SearchRequest) -> Result<Vec<SearchResult>, MediaError>;
}

/// Trims and validates a raw query string.
pub(crate) fn normalize_query(raw: &str) -> Result<String, MediaError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(MediaError::InvalidQuery(
            "query must not be empty".to_owned(),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(MediaError::InvalidQuery(
            "query must not contain control characters".to_owned(),
        ));
    }
    let char_count = trimmed.chars().count();
    if char_count > MAX_QUERY_CHARS {
        return Err(MediaError::InvalidQuery(format!(
            "query must be at most {MAX_QUERY_CHARS} characters, got {char_count}"
        )));
    }
    Ok(trimmed.to_owned())
}

/// Strictly validates a result limit.
pub(crate) fn validate_limit(limit: usize) -> Result<usize, MediaError> {
    if (MIN_SEARCH_LIMIT..=MAX_SEARCH_LIMIT).contains(&limit) {
        Ok(limit)
    } else {
        Err(MediaError::InvalidLimit {
            limit,
            min: MIN_SEARCH_LIMIT,
            max: MAX_SEARCH_LIMIT,
        })
    }
}

/// Clamps a result limit into the accepted `1..=20` range.
pub(crate) fn clamp_limit(limit: usize) -> usize {
    limit.clamp(MIN_SEARCH_LIMIT, MAX_SEARCH_LIMIT)
}

/// Returns the trimmed text when it is not empty.
pub(crate) fn trimmed_non_empty(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Extracts a non-empty, trimmed string from an optional JSON value.
pub(crate) fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).and_then(trimmed_non_empty)
}

/// Converts a JSON duration-like number into whole seconds.
///
/// Accepts non-negative integers and finite floats (rounded to the nearest second); anything
/// else yields `None`.
pub(crate) fn value_to_u64(value: &Value) -> Option<u64> {
    if let Some(secs) = value.as_u64() {
        return Some(secs);
    }
    let secs = value.as_f64()?;
    if secs.is_finite() && secs >= 0.0 {
        Some(secs.round() as u64)
    } else {
        None
    }
}

/// Returns a trimmed excerpt bounded to `max_chars` characters, with an ellipsis when truncated.
pub(crate) fn bounded_excerpt(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let excerpt: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{excerpt}...")
    } else {
        excerpt
    }
}
