//! Optional Invidious search provider, disabled by default.
//!
//! An [`InvidiousProvider`] is only created when the Host explicitly supplies an
//! [`InvidiousConfig`] pointing at a self-hosted or trusted instance. There is no instance
//! discovery, rotation or public instance list consumption in this crate. The HTTP layer is
//! abstracted behind [`HttpGet`] so tests never touch the network.

use std::fmt;
use std::time::Duration;

use serde_json::Value;

use crate::http::{HttpProfile, shared_http_agent};
use crate::provider::{
    MediaError, MediaProvider, SearchRequest, SearchResult, bounded_excerpt, clamp_limit,
    non_empty_str, normalize_query, trimmed_non_empty, value_to_u64,
};

/// Stable provider identifier used in [`SearchResult::provider`].
pub const PROVIDER_NAME: &str = "invidious";

/// Default timeout for Invidious HTTP requests, in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 10;

/// Maximum number of response body characters included in an upstream error message.
const MAX_ERROR_BODY_EXCERPT_CHARS: usize = 200;

/// Configuration for an explicitly enabled Invidious provider.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InvidiousConfig {
    /// Instance base URL, for example `https://invidious.example` or `http://localhost:3000`.
    ///
    /// HTTPS is required except for loopback hosts (`localhost`, `127.0.0.1`, `[::1]`).
    /// Userinfo, query strings and fragments are rejected; trailing slashes are normalized.
    pub base_url: String,
    /// Optional request timeout in seconds; `None` uses [`DEFAULT_TIMEOUT_SECS`].
    pub timeout_secs: Option<u64>,
}

impl InvidiousConfig {
    /// Creates a configuration using the default timeout.
    #[must_use]
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            timeout_secs: None,
        }
    }

    /// Sets an explicit request timeout in seconds.
    #[must_use]
    pub fn with_timeout_secs(mut self, timeout_secs: u64) -> Self {
        self.timeout_secs = Some(timeout_secs);
        self
    }
}

/// A raw HTTP response returned by an [`HttpGet`] implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response body decoded as UTF-8 text.
    pub body: String,
}

/// Minimal blocking HTTP GET abstraction.
pub trait HttpGet {
    /// Performs a GET request for `url` and returns status and body.
    ///
    /// Transport-level errors must be reported as [`MediaError::Transport`]. HTTP error statuses
    /// are returned as a normal [`HttpResponse`] so the provider can map them to
    /// [`MediaError::Upstream`].
    fn get(&self, url: &str) -> Result<HttpResponse, MediaError>;
}

/// Production [`HttpGet`] implementation backed by `ureq`.
#[derive(Clone, Debug)]
pub struct UreqHttpGet {
    agent: ureq::Agent,
}

impl Default for UreqHttpGet {
    fn default() -> Self {
        Self::new(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
    }
}

impl UreqHttpGet {
    /// Creates a client backed by the shared pooled control profile.
    ///
    /// The `timeout` argument is kept for API compatibility; production transport timeouts are
    /// governed by [`crate::http::CONTROL_TIMEOUT_SECS`] and the process-wide pooled agent.
    #[must_use]
    pub fn new(_timeout: Duration) -> Self {
        Self {
            agent: shared_http_agent(HttpProfile::Control).clone(),
        }
    }

    /// Creates a client from an injected pooled agent (used by tests).
    #[must_use]
    pub fn with_agent(agent: ureq::Agent) -> Self {
        Self { agent }
    }
}

impl HttpGet for UreqHttpGet {
    fn get(&self, url: &str) -> Result<HttpResponse, MediaError> {
        let mut response = self
            .agent
            .get(url)
            .call()
            .map_err(|error| MediaError::Transport(error.to_string()))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|error| MediaError::Transport(error.to_string()))?;
        Ok(HttpResponse { status, body })
    }
}

/// Health metadata returned by an Invidious instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvidiousHealth {
    /// Instance version, from `version` or `software.version`.
    pub version: Option<String>,
    /// Software name, from `software.name` or a string `software` field.
    pub software: Option<String>,
}

/// Search provider for an explicitly configured Invidious instance.
#[derive(Clone, Debug)]
pub struct InvidiousProvider<H = UreqHttpGet> {
    base_url: String,
    http: H,
}

impl InvidiousProvider<UreqHttpGet> {
    /// Creates a production provider for an explicitly configured instance.
    ///
    /// The configuration is validated before any request can be made. This constructor is never
    /// called implicitly: the provider is disabled unless the Host opts in.
    pub fn new(config: InvidiousConfig) -> Result<Self, MediaError> {
        let (base_url, timeout_secs) = validate_config(&config)?;
        Ok(Self {
            base_url,
            http: UreqHttpGet::new(Duration::from_secs(timeout_secs)),
        })
    }
}

impl<H> InvidiousProvider<H> {
    /// Normalized base URL without a trailing slash.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }
}

impl<H: HttpGet> InvidiousProvider<H> {
    /// Creates a provider with a custom HTTP client (used for tests and custom transports).
    ///
    /// The configuration, including the base URL and optional timeout, is validated eagerly.
    pub fn with_http(config: InvidiousConfig, http: H) -> Result<Self, MediaError> {
        let (base_url, _timeout_secs) = validate_config(&config)?;
        Ok(Self { base_url, http })
    }

    /// Checks the instance health via `GET {base}/api/v1/stats`.
    pub fn health(&self) -> Result<InvidiousHealth, MediaError> {
        let url = format!("{}/api/v1/stats", self.base_url);
        let response = self.http.get(&url)?;
        ensure_ok("stats", &response)?;
        parse_health(&response.body)
    }

    /// Searches the instance via `GET {base}/api/v1/search`.
    fn search_internal(&self, request: SearchRequest) -> Result<Vec<SearchResult>, MediaError> {
        let query = normalize_query(&request.query)?;
        let limit = clamp_limit(request.limit);
        let url = format!(
            "{}/api/v1/search?q={}&type=video&page=1",
            self.base_url,
            percent_encode_component(&query)
        );
        let response = self.http.get(&url)?;
        ensure_ok("search", &response)?;
        parse_search(&response.body, limit)
    }
}

impl<H: HttpGet> MediaProvider for InvidiousProvider<H> {
    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn search(&self, request: SearchRequest) -> Result<Vec<SearchResult>, MediaError> {
        self.search_internal(request)
    }
}

/// Formats the provider for diagnostics without exposing the HTTP client.
impl<H> fmt::Display for InvidiousProvider<H> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "invidious({})", self.base_url)
    }
}

/// Validates a configuration and returns the normalized base URL and effective timeout.
fn validate_config(config: &InvidiousConfig) -> Result<(String, u64), MediaError> {
    let base_url = normalize_base_url(&config.base_url)?;
    let timeout_secs = match config.timeout_secs {
        Some(0) => {
            return Err(MediaError::InvalidConfig(
                "timeout_secs must be at least 1".to_owned(),
            ));
        }
        Some(secs) => secs,
        None => DEFAULT_TIMEOUT_SECS,
    };
    Ok((base_url, timeout_secs))
}

/// Validates and normalizes an Invidious base URL.
fn normalize_base_url(input: &str) -> Result<String, MediaError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(MediaError::InvalidConfig(
            "base URL must not be empty".to_owned(),
        ));
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return Err(MediaError::InvalidConfig(
            "base URL contains forbidden characters".to_owned(),
        ));
    }
    let Some((scheme_raw, rest)) = trimmed.split_once("://") else {
        return Err(MediaError::InvalidConfig(
            "base URL must start with https:// (or http:// for loopback hosts)".to_owned(),
        ));
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(MediaError::InvalidConfig(format!(
            "unsupported URL scheme: {scheme_raw}"
        )));
    }
    if rest.contains('?') || rest.contains('#') {
        return Err(MediaError::InvalidConfig(
            "base URL must not contain a query or fragment".to_owned(),
        ));
    }
    let (authority, path) = match rest.split_once('/') {
        Some((authority, remainder)) => (authority, format!("/{remainder}")),
        None => (rest, String::new()),
    };
    if authority.is_empty() {
        return Err(MediaError::InvalidConfig(
            "base URL must include a host".to_owned(),
        ));
    }
    if authority.contains('@') {
        return Err(MediaError::InvalidConfig(
            "base URL must not contain userinfo".to_owned(),
        ));
    }
    let host = extract_host(authority)?;
    if scheme == "http" && !is_loopback_host(host) {
        return Err(MediaError::InvalidConfig(
            "http base URLs are only allowed for loopback hosts".to_owned(),
        ));
    }
    let normalized_path = path.trim_end_matches('/');
    Ok(format!("{scheme}://{authority}{normalized_path}"))
}

/// Extracts and validates the host portion of an authority (including optional port).
fn extract_host(authority: &str) -> Result<&str, MediaError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((literal, remainder)) = rest.split_once(']') else {
            return Err(MediaError::InvalidConfig(
                "unterminated IPv6 host literal".to_owned(),
            ));
        };
        if literal.is_empty()
            || !literal
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() || ch == ':' || ch == '.')
        {
            return Err(MediaError::InvalidConfig(
                "invalid IPv6 host literal".to_owned(),
            ));
        }
        if !remainder.is_empty() {
            let Some(port) = remainder.strip_prefix(':') else {
                return Err(MediaError::InvalidConfig(
                    "invalid host/port separator".to_owned(),
                ));
            };
            validate_port(port)?;
        }
        let host_len = authority.len().saturating_sub(remainder.len());
        authority
            .get(..host_len)
            .ok_or_else(|| MediaError::InvalidConfig("invalid IPv6 host literal".to_owned()))
    } else {
        if authority.contains('[') || authority.contains(']') {
            return Err(MediaError::InvalidConfig(
                "invalid brackets in host".to_owned(),
            ));
        }
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        if host.is_empty() {
            return Err(MediaError::InvalidConfig(
                "base URL must include a host".to_owned(),
            ));
        }
        if !host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.')
        {
            return Err(MediaError::InvalidConfig(
                "base URL host contains invalid characters".to_owned(),
            ));
        }
        if let Some(port) = port {
            if port.contains(':') {
                return Err(MediaError::InvalidConfig(
                    "IPv6 hosts must be enclosed in brackets".to_owned(),
                ));
            }
            validate_port(port)?;
        }
        Ok(host)
    }
}

/// Validates a TCP port as a decimal number in `1..=65535`.
fn validate_port(port: &str) -> Result<(), MediaError> {
    if port.is_empty() || !port.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(MediaError::InvalidConfig(format!("invalid port: {port}")));
    }
    match port.parse::<u16>() {
        Ok(1..=u16::MAX) => Ok(()),
        _ => Err(MediaError::InvalidConfig(format!("invalid port: {port}"))),
    }
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host.eq_ignore_ascii_case("[::1]")
}

/// Percent-encodes a query component (RFC 3986 unreserved characters are kept).
fn percent_encode_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            for shift in [4, 0] {
                let nibble = usize::from((byte >> shift) & 0x0F);
                if let Some(digit) = HEX.get(nibble) {
                    encoded.push(char::from(*digit));
                }
            }
        }
    }
    encoded
}

/// Maps a non-200 HTTP response to [`MediaError::Upstream`] with a bounded body excerpt.
fn ensure_ok(context: &str, response: &HttpResponse) -> Result<(), MediaError> {
    if response.status == 200 {
        return Ok(());
    }
    let excerpt = bounded_excerpt(&response.body, MAX_ERROR_BODY_EXCERPT_CHARS);
    let message = if excerpt.is_empty() {
        format!(
            "{PROVIDER_NAME} {context} request failed with HTTP status {}",
            response.status
        )
    } else {
        format!(
            "{PROVIDER_NAME} {context} request failed with HTTP status {}: {excerpt}",
            response.status
        )
    };
    Err(MediaError::Upstream(message))
}

/// Parses a `/api/v1/stats` payload into [`InvidiousHealth`].
fn parse_health(body: &str) -> Result<InvidiousHealth, MediaError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| MediaError::Parse(format!("invalid Invidious stats JSON: {error}")))?;
    let Some(object) = value.as_object() else {
        return Err(MediaError::Parse(
            "Invidious stats response must be a JSON object".to_owned(),
        ));
    };
    let software_field = object.get("software");
    let software_object = software_field.and_then(Value::as_object);
    let software = match software_field {
        Some(Value::Object(map)) => non_empty_str(map.get("name")).map(str::to_owned),
        Some(Value::String(name)) => trimmed_non_empty(name).map(str::to_owned),
        _ => None,
    };
    let version = non_empty_str(object.get("version"))
        .or_else(|| software_object.and_then(|map| non_empty_str(map.get("version"))))
        .map(str::to_owned);
    if version.is_none() && software.is_none() {
        return Err(MediaError::Parse(
            "Invidious stats response is missing version and software fields".to_owned(),
        ));
    }
    Ok(InvidiousHealth { version, software })
}

/// Parses a `/api/v1/search` array, keeping only complete `type == "video"` entries.
fn parse_search(body: &str, limit: usize) -> Result<Vec<SearchResult>, MediaError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| MediaError::Parse(format!("invalid Invidious search JSON: {error}")))?;
    let Some(entries) = value.as_array() else {
        return Err(MediaError::Parse(
            "Invidious search response must be a JSON array".to_owned(),
        ));
    };
    let mut results = Vec::new();
    for entry in entries {
        if results.len() >= limit {
            break;
        }
        let Some(object) = entry.as_object() else {
            continue;
        };
        if object.get("type").and_then(Value::as_str) != Some("video") {
            continue;
        }
        let Some(source_id) = non_empty_str(object.get("videoId")) else {
            continue;
        };
        let Some(title) = non_empty_str(object.get("title")) else {
            continue;
        };
        let author = non_empty_str(object.get("author")).map(str::to_owned);
        let duration_secs = object.get("lengthSeconds").and_then(value_to_u64);
        results.push(SearchResult {
            provider: PROVIDER_NAME.to_owned(),
            source_id: source_id.to_owned(),
            title: title.to_owned(),
            artist: author.clone(),
            author,
            duration_secs,
            url: None,
            thumbnail_url: None,
            album: None,
            album_artist: None,
            track_number: None,
            year: None,
            quality_hint: None,
        });
    }
    Ok(results)
}
