//! Guest search abstraction and validation helpers.
//!
//! The guest server never talks to a search backend directly: the host supplies an optional
//! [`GuestSearchProvider`] implementation (for example an adapter over `party-media`'s
//! `InnertubeProvider` and `SoundCloudAnonProvider`) when starting the server. Keeping the trait
//! in this crate avoids a dependency on any concrete search client. Each item carries its
//! provider key so guests can queue YouTube or SoundCloud results.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Maximum accepted guest search query length (Unicode scalar values).
pub(crate) const MAX_SEARCH_QUERY_CHARS: usize = 200;
/// Number of results requested from the provider and returned to guests.
pub(crate) const SEARCH_RESULT_LIMIT: usize = 8;
/// Maximum displayed provider error length before truncation.
const MAX_PROVIDER_ERROR_CHARS: usize = 200;

/// A single search result shown to guests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestSearchItem {
    /// Media provider key (`youtube`, `soundcloud`, ...).
    #[serde(default = "default_provider")]
    pub provider: String,
    /// Provider-specific identifier (for example a YouTube video id or SoundCloud track id).
    pub source_id: String,
    /// Human-readable title.
    pub title: String,
    /// Author, channel or uploader when known.
    pub author: Option<String>,
    /// Duration in whole seconds when known.
    pub duration_secs: Option<u64>,
    /// Same-origin thumbnail proxy URL (or upstream URL) when known.
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    /// Whether the host already has this track cached locally.
    #[serde(default)]
    pub cached: bool,
}

fn default_provider() -> String {
    "youtube".to_owned()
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

/// Host-provided search backend used by `POST /api/search` and `/api/suggest`.
///
/// Implementations may block on network I/O: the server calls provider methods from a blocking
/// worker thread so its own runtime is never blocked.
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

    /// Returns autocomplete suggestions for a partially typed query.
    fn suggestions(&self, _query: &str, _limit: usize) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    /// Returns the host-configured duration filter to apply client-side to search results.
    fn duration_filter(&self) -> Option<GuestSearchDurationFilter> {
        None
    }
}

/// Validates a source id used in thumbnail URLs and provider calls.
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
