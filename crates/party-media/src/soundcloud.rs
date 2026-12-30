//! Official SoundCloud API provider: OAuth 2.1 + PKCE, track search and stream resolution.
//!
//! # Verified official sources (checked 2026-12-26)
//!
//! - API Guide: <https://developers.soundcloud.com/docs/api/guide>
//! - Get an API key / register app: <https://developers.soundcloud.com/docs/api/register-app>
//! - API documentation landing: <https://developers.soundcloud.com/docs/api>
//! - LLM context: <https://developers.soundcloud.com/docs/llm-context>
//! - OpenAPI YAML: <https://github.com/soundcloud/api/blob/master/openapi/api.yaml>
//!   (raw: <https://raw.githubusercontent.com/soundcloud/api/master/openapi/api.yaml>)
//! - Agent integration guide: <https://github.com/soundcloud/api/blob/master/Agents.md>
//! - Auth skill:
//!   <https://github.com/soundcloud/api/blob/master/.cursor/skills/soundcloud-api-auth/SKILL.md>
//! - Integration skill:
//!   <https://github.com/soundcloud/api/blob/master/.cursor/skills/soundcloud-api-integration/SKILL.md>
//! - Discovery skill:
//!   <https://github.com/soundcloud/api/blob/master/.cursor/skills/soundcloud-api-discovery/SKILL.md>
//! - Release notes: <https://github.com/soundcloud/api/releases> (in particular 2026-08-14,
//!   which removed the progressive `http_mp3_128_url` from `GET /tracks/{track_urn}/streams`).
//!
//! # Verified facts implemented here
//!
//! - API base URL is `https://api.soundcloud.com`; the authorization host is
//!   `https://secure.soundcloud.com`.
//! - Authentication is OAuth 2.1 with PKCE (S256) for the authorization code flow.
//! - Authorization URL: `https://secure.soundcloud.com/authorize` with `client_id`,
//!   `redirect_uri`, `response_type=code`, `code_challenge`, `code_challenge_method=S256`,
//!   `state` (guide) and `scope` (OpenAPI query parameter; guide example omits it, and
//!   `scope` is blank by default). Configured non-empty scopes are sent space-separated.
//! - Token endpoint: `POST https://secure.soundcloud.com/oauth/token` with
//!   `Content-Type: application/x-www-form-urlencoded`. The guide's authorization-code exchange
//!   sends `grant_type=authorization_code`, `client_id`, `client_secret`, `redirect_uri`,
//!   `code_verifier`, `code`; the OpenAPI `OAuthToken` schema requires `grant_type`,
//!   `client_id`, and `client_secret`.
//! - The guide states: "All clients are currently treated as confidential rather than public,
//!   meaning a secret is required to obtain a token." Token exchange and refresh therefore
//!   require a configured `client_secret`; authorization URL construction does not.
//! - Refresh uses `grant_type=refresh_token`, `client_id`, `client_secret`, `refresh_token`
//!   (guide and auth skill). Refresh tokens are single-use; callers must replace the stored
//!   refresh token with the returned one. The guide's refresh example omits `redirect_uri`
//!   even though a comment in the OpenAPI `OAuthToken` schema says it is required on
//!   `refresh_token`; this implementation follows the guide and skill example (documented
//!   discrepancy, unverified live).
//! - API requests require `Authorization: OAuth ACCESS_TOKEN` (guide key facts, OpenAPI
//!   `securitySchemes.AuthHeader`, and skills). `Bearer` is not the documented scheme, so this
//!   module always sends `OAuth`. JSON endpoints use `Accept: application/json; charset=utf-8`.
//! - Search: `GET https://api.soundcloud.com/tracks` with `q`, `access=playable`, `limit`
//!   (OpenAPI: `1..=200`, default 50), and `linked_partitioning=true` (guide, OpenAPI,
//!   discovery skill). Responses are `{"collection": [...]}` (`Track` fields include `urn`,
//!   legacy numeric `id`, `title`, `user.username`, `duration` in milliseconds,
//!   `permalink_url`, `streamable`, `access`); the deprecated top-level array shape is also
//!   accepted defensively.
//! - Streams: `GET https://api.soundcloud.com/tracks/{track_urn}/streams` returns `Streams`:
//!   `hls_aac_160_url`, `hls_mp3_128_url`, and `preview_mp3_128_url` (OpenAPI schema; summary
//!   "Returns a track's streamable URLs (needs to keep using authentication)"). Path
//!   parameters use URNs such as `soundcloud:tracks:308946187`; numeric ids are deprecated, so
//!   [`SoundCloudProvider::resolve_stream`] converts a numeric id to its URN and accepts full
//!   track URNs directly. The progressive `http_mp3_128_url` was removed in the 2026-08-14
//!   release and is intentionally ignored. `preview_mp3_128_url` is a short preview snippet and
//!   is never selected as a full track; it only produces a clear preview-only error. Highest
//!   documented full quality is HLS AAC 160, then HLS MP3 128.
//!
//! # Stream URL fetching caveat (unverified live)
//!
//! The `/streams` response returns URLs on `api.soundcloud.com` (per the OpenAPI example), and
//! the docs require `Authorization: OAuth ACCESS_TOKEN` on API requests; the endpoint summary
//! also says it "needs to keep using authentication". Fetching the returned URL and any
//! redirects it issues is therefore expected to require the same `Authorization` header and
//! authenticated redirect resolution. The exact live behavior (redirect chain to a CDN,
//! whether the header is required on the API origin, the final CDN host, or a cookie, and URL
//! lifetime) is not verified without real credentials. Downloads must carry the `Authorization`
//! header and re-resolve redirects with authentication; this module does not download files or
//! write to disk. HLS URLs are playlists, not progressive audio files. Private tracks may
//! additionally require a `secret_token`, which this API does not expose.
//!
//! # Unverified / caveats
//!
//! - The guide lists `access_token`, `refresh_token`, `expires_in`, and `scope` in token
//!   responses but does not document `token_type`; when absent it defaults to `"bearer"` and is
//!   never used to build the API `Authorization` header. A missing or empty `scope` becomes an
//!   empty string.
//! - Live token response status codes and error payloads are mapped conservatively (only HTTP
//!   200 is accepted; any other status becomes [`MediaError::Upstream`]).
//! - The documented Client Credentials flow for public-only tokens is not implemented here.
//! - SoundCloud documents custom-scheme redirect URIs for mobile/desktop apps; per product
//!   requirements this module accepts only `https` redirects or loopback `http` redirects.
//! - `/streams` documents no expiry field, so [`SoundCloudStream::expires_at`] is always `None`.
//! - All tests are offline and use [`SoundCloudHttp`] fakes; no live credentials or network calls
//!   are used.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::discovery::{QualityInfo, quality_from_transcoding};
use crate::http::{HttpProfile, shared_http_agent};
use crate::provider::{
    MediaError, SearchRequest, SearchResult, bounded_excerpt, clamp_limit, non_empty_str,
    normalize_query, value_to_u64,
};
use crate::soundcloud_anon::{resolve_soundcloud_permalink_url, soundcloud_thumbnail_url};
use crate::urls::ResolvedUrlTrack;

/// SoundCloud API base URL.
pub const API_BASE_URL: &str = "https://api.soundcloud.com";

/// SoundCloud authorization host root.
pub const AUTH_BASE_URL: &str = "https://secure.soundcloud.com";

/// OAuth 2.1 authorization endpoint.
pub const AUTHORIZE_URL: &str = "https://secure.soundcloud.com/authorize";

/// OAuth 2.1 token endpoint used for code exchange and refresh.
pub const TOKEN_URL: &str = "https://secure.soundcloud.com/oauth/token";

/// Stable provider identifier used in [`SearchResult::provider`].
pub const PROVIDER_NAME: &str = "soundcloud";

/// Default timeout for SoundCloud HTTP requests, in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 10;

const JSON_ACCEPT: &str = "application/json; charset=utf-8";
const FORM_CONTENT_TYPE: &str = "application/x-www-form-urlencoded";
const AUTHORIZATION_SCHEME: &str = "OAuth";
const MAX_ERROR_BODY_EXCERPT_CHARS: usize = 200;

const PKCE_VERIFIER_MIN_CHARS: usize = 43;
const PKCE_VERIFIER_MAX_CHARS: usize = 128;
const PKCE_RANDOM_BYTES: usize = 32;

/// Highest-quality-first full-stream candidates from the OpenAPI `Streams` schema.
///
/// Tuple fields: JSON key, MIME type, quality label. The 2026-08-14 release removed the
/// progressive `http_mp3_128_url`, and `preview_mp3_128_url` is a short preview snippet that is
/// never selected as a full track.
const STREAM_CANDIDATES: [(&str, &str, &str); 2] = [
    (
        "hls_aac_160_url",
        "application/vnd.apple.mpegurl",
        "hls_aac_160",
    ),
    (
        "hls_mp3_128_url",
        "application/vnd.apple.mpegurl",
        "hls_mp3_128",
    ),
];

/// Configuration for an official SoundCloud OAuth application.
///
/// `client_id` and `redirect_uri` must be non-empty. `redirect_uri` must be an `https` URL or
/// an `http` URL whose host is a loopback host (`localhost`, `127.0.0.1`, or `[::1]`).
/// `scopes` entries must be non-empty and contain no whitespace or control characters; when
/// the list is empty the authorization URL omits the `scope` parameter.
///
/// SoundCloud currently treats every client as confidential, so token exchange and refresh
/// require `client_secret` to be present. The [`fmt::Debug`] implementation redacts both
/// `client_id` and `client_secret`.
#[derive(Clone, PartialEq, Eq)]
pub struct SoundCloudConfig {
    /// Application client id from SoundCloud app registration (redacted in `Debug`).
    pub client_id: String,
    /// Application client secret; required by SoundCloud for token exchange and refresh.
    pub client_secret: Option<String>,
    /// Registered redirect URI: `https` or loopback `http` only.
    pub redirect_uri: String,
    /// Space-separated OAuth scopes sent when non-empty.
    pub scopes: Vec<String>,
}

impl SoundCloudConfig {
    /// Creates a configuration with no client secret and no scopes.
    #[must_use]
    pub fn new(client_id: impl Into<String>, redirect_uri: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            client_secret: None,
            redirect_uri: redirect_uri.into(),
            scopes: Vec::new(),
        }
    }

    /// Sets the confidential client secret required for token exchange and refresh.
    #[must_use]
    pub fn with_client_secret(mut self, client_secret: impl Into<String>) -> Self {
        self.client_secret = Some(client_secret.into());
        self
    }

    /// Replaces the configured OAuth scopes.
    #[must_use]
    pub fn with_scopes<I, S>(mut self, scopes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.scopes = scopes.into_iter().map(Into::into).collect();
        self
    }
}

impl fmt::Debug for SoundCloudConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SoundCloudConfig")
            .field("client_id", &"<redacted>")
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("redirect_uri", &self.redirect_uri)
            .field("scopes", &self.scopes)
            .finish()
    }
}

/// A PKCE verifier/challenge pair (RFC 7636, `S256`).
///
/// Use [`PkcePair::generate`] for production flows. [`PkcePair::from_verifier`] validates an
/// externally supplied verifier (43 to 128 unreserved characters) and derives its challenge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PkcePair {
    /// High-entropy code verifier (43 to 128 unreserved characters per RFC 7636).
    pub verifier: String,
    /// `BASE64URL(SHA-256(ASCII(verifier)))` without padding.
    pub challenge: String,
}

impl PkcePair {
    /// Generates a fresh PKCE pair using 32 bytes from the OS CSPRNG.
    ///
    /// Thirty-two random bytes encode to a 43-character base64url verifier without padding,
    /// the minimum RFC 7636 length and the recommended 256 bits of entropy.
    pub fn generate() -> Result<Self, MediaError> {
        let mut bytes = [0_u8; PKCE_RANDOM_BYTES];
        getrandom::fill(&mut bytes).map_err(|error| {
            MediaError::ProviderUnavailable(format!(
                "secure random generator unavailable for PKCE: {error}"
            ))
        })?;
        let verifier = URL_SAFE_NO_PAD.encode(bytes);
        Self::from_verifier(verifier)
    }

    /// Builds a pair from an existing verifier, validating it per RFC 7636 section 4.1.
    pub fn from_verifier(verifier: impl Into<String>) -> Result<Self, MediaError> {
        let verifier = verifier.into();
        validate_rfc7636_verifier(&verifier)?;
        let challenge = derive_challenge(&verifier);
        Ok(Self {
            verifier,
            challenge,
        })
    }
}

/// A raw HTTP request sent through [`SoundCloudHttp`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundCloudHttpRequest {
    /// HTTP method, upper-case (`GET` or `POST`).
    pub method: String,
    /// Absolute request URL (never includes tokens or secrets in the query string).
    pub url: String,
    /// Request headers as `(name, value)` pairs.
    pub headers: Vec<(String, String)>,
    /// Request body for form posts; `None` for GET requests.
    pub body: Option<String>,
}

impl SoundCloudHttpRequest {
    fn get(url: String, headers: Vec<(String, String)>) -> Self {
        Self {
            method: "GET".to_owned(),
            url,
            headers,
            body: None,
        }
    }

    fn post_form(url: String, headers: Vec<(String, String)>, body: String) -> Self {
        Self {
            method: "POST".to_owned(),
            url,
            headers,
            body: Some(body),
        }
    }
}

/// A raw HTTP response returned by a [`SoundCloudHttp`] implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundCloudHttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response body decoded as UTF-8 text.
    pub body: String,
}

/// Minimal blocking HTTP transport abstraction for SoundCloud OAuth and API calls.
///
/// Implementations must return HTTP error statuses as a normal [`SoundCloudHttpResponse`] so
/// the provider can map them to [`MediaError::Upstream`]. Transport-level failures (DNS,
/// connection, timeout, body decoding) must be reported as [`MediaError::Transport`].
/// Implementations must never log request bodies or headers because they contain secrets and
/// tokens.
pub trait SoundCloudHttp {
    /// Sends one HTTP request and returns status and body.
    fn send(&self, request: SoundCloudHttpRequest) -> Result<SoundCloudHttpResponse, MediaError>;
}

/// Production [`SoundCloudHttp`] implementation backed by `ureq`.
#[derive(Clone, Debug)]
pub struct UreqSoundCloudHttp {
    agent: ureq::Agent,
}

impl Default for UreqSoundCloudHttp {
    fn default() -> Self {
        Self::new(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
    }
}

impl UreqSoundCloudHttp {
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

impl SoundCloudHttp for UreqSoundCloudHttp {
    fn send(&self, request: SoundCloudHttpRequest) -> Result<SoundCloudHttpResponse, MediaError> {
        let mut response = match request.method.as_str() {
            "GET" => {
                let mut builder = self.agent.get(request.url.as_str());
                for (name, value) in &request.headers {
                    builder = builder.header(name.as_str(), value.as_str());
                }
                builder.call().map_err(|error| {
                    MediaError::Transport(format!("SoundCloud GET failed: {error}"))
                })?
            }
            "POST" => {
                let mut builder = self.agent.post(request.url.as_str());
                for (name, value) in &request.headers {
                    builder = builder.header(name.as_str(), value.as_str());
                }
                let body = request.body.as_deref().unwrap_or("");
                builder.send(body).map_err(|error| {
                    MediaError::Transport(format!("SoundCloud POST failed: {error}"))
                })?
            }
            other => {
                return Err(MediaError::Transport(format!(
                    "unsupported SoundCloud HTTP method: {other}"
                )));
            }
        };
        let status = response.status().as_u16();
        let body = response.body_mut().read_to_string().map_err(|error| {
            MediaError::Transport(format!("SoundCloud response body failed: {error}"))
        })?;
        Ok(SoundCloudHttpResponse { status, body })
    }
}

/// OAuth 2.1 + PKCE helper for the official SoundCloud API.
///
/// The transport is generic so tests run offline with a fake implementation. Use
/// [`SoundCloudAuth::new`] in production and [`SoundCloudAuth::with_http`] for custom
/// transports.
pub struct SoundCloudAuth<H = UreqSoundCloudHttp> {
    config: SoundCloudConfig,
    http: H,
}

impl SoundCloudAuth<UreqSoundCloudHttp> {
    /// Validates `config` and creates an auth client using the production `ureq` transport.
    pub fn new(config: SoundCloudConfig) -> Result<Self, MediaError> {
        Self::with_http(config, UreqSoundCloudHttp::default())
    }
}

impl<H: SoundCloudHttp> SoundCloudAuth<H> {
    /// Validates `config` and creates an auth client with a custom HTTP transport.
    pub fn with_http(config: SoundCloudConfig, http: H) -> Result<Self, MediaError> {
        let config = validate_config(&config)?;
        Ok(Self { config, http })
    }

    /// Returns the validated configuration (credentials remain redacted in `Debug`).
    #[must_use]
    pub fn config(&self) -> &SoundCloudConfig {
        &self.config
    }

    /// Builds the authorization URL for redirecting the user's browser to SoundCloud.
    ///
    /// The URL contains `client_id`, `redirect_uri`, `response_type=code`, `code_challenge`,
    /// `code_challenge_method=S256`, `state`, and (when configured) `scope`. The caller must
    /// persist `state` and compare it with the callback before exchanging the code, and must
    /// keep the matching [`PkcePair`] for [`SoundCloudAuth::exchange_code`].
    pub fn authorization_url(&self, state: &str, pkce: &PkcePair) -> Result<String, MediaError> {
        let state = validate_opaque_value(state, "state")?;
        validate_opaque_value(&pkce.verifier, "PKCE code verifier")?;
        let challenge = validate_opaque_value(&pkce.challenge, "PKCE code challenge")?;

        let mut pairs: Vec<(&str, String)> = vec![
            ("client_id", self.config.client_id.clone()),
            ("redirect_uri", self.config.redirect_uri.clone()),
            ("response_type", "code".to_owned()),
            ("code_challenge", challenge.to_owned()),
            ("code_challenge_method", "S256".to_owned()),
            ("state", state.to_owned()),
        ];
        if !self.config.scopes.is_empty() {
            pairs.push(("scope", self.config.scopes.join(" ")));
        }
        let query = pairs
            .into_iter()
            .map(|(key, value)| {
                format!(
                    "{}={}",
                    percent_encode_component(key),
                    percent_encode_component(&value)
                )
            })
            .collect::<Vec<_>>()
            .join("&");
        Ok(format!("{AUTHORIZE_URL}?{query}"))
    }

    /// Exchanges an authorization code and PKCE verifier for OAuth tokens.
    ///
    /// The guide's authorization-code form is sent to [`TOKEN_URL`]: `grant_type`,
    /// `client_id`, `client_secret`, `redirect_uri`, `code_verifier`, and `code`.
    pub fn exchange_code(
        &self,
        code: &str,
        pkce: &PkcePair,
    ) -> Result<SoundCloudTokens, MediaError> {
        let code = validate_opaque_value(code, "authorization code")?;
        let verifier = validate_opaque_value(&pkce.verifier, "PKCE code verifier")?;
        let client_secret = self.require_client_secret()?;
        let body = encode_form(&[
            ("grant_type", "authorization_code"),
            ("client_id", self.config.client_id.as_str()),
            ("client_secret", client_secret),
            ("redirect_uri", self.config.redirect_uri.as_str()),
            ("code_verifier", verifier),
            ("code", code),
        ]);
        let request = SoundCloudHttpRequest::post_form(TOKEN_URL.to_owned(), form_headers(), body);
        let response = self.http.send(request)?;
        ensure_status("token exchange", 200, &response)?;
        parse_token_response(&response.body, unix_now())
    }

    /// Refreshes an expired access token using a single-use refresh token.
    ///
    /// Sends `grant_type=refresh_token`, `client_id`, `client_secret`, and `refresh_token` per
    /// the guide and auth skill. The old refresh token is single-use: callers must persist the
    /// newly returned `refresh_token` when present and discard the old one.
    pub fn refresh(&self, refresh_token: &str) -> Result<SoundCloudTokens, MediaError> {
        let refresh_token = validate_opaque_value(refresh_token, "refresh token")?;
        let client_secret = self.require_client_secret()?;
        let body = encode_form(&[
            ("grant_type", "refresh_token"),
            ("client_id", self.config.client_id.as_str()),
            ("client_secret", client_secret),
            ("refresh_token", refresh_token),
        ]);
        let request = SoundCloudHttpRequest::post_form(TOKEN_URL.to_owned(), form_headers(), body);
        let response = self.http.send(request)?;
        ensure_status("token refresh", 200, &response)?;
        parse_token_response(&response.body, unix_now())
    }

    fn require_client_secret(&self) -> Result<&str, MediaError> {
        self.config.client_secret.as_deref().ok_or_else(|| {
            MediaError::InvalidConfig(
                "SoundCloud OAuth requires client_secret: all clients are currently treated as confidential".to_owned(),
            )
        })
    }
}

impl<H> fmt::Debug for SoundCloudAuth<H> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SoundCloudAuth")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// OAuth tokens returned by the SoundCloud token endpoint.
///
/// The [`fmt::Debug`] implementation redacts `access_token` and `refresh_token`.
#[derive(Clone, PartialEq, Eq)]
pub struct SoundCloudTokens {
    /// Access token sent as `Authorization: OAuth <access_token>`. Redacted in `Debug`.
    pub access_token: String,
    /// Single-use refresh token from the response, if provided. Redacted in `Debug`.
    pub refresh_token: Option<String>,
    /// Absolute expiry as Unix seconds (`now + expires_in`) when the server provides it.
    pub expires_at_unix: Option<u64>,
    /// Token type reported by the server; defaults to `"bearer"` when omitted/unverified.
    pub token_type: String,
    /// Granted scope string; empty when omitted.
    pub scope: String,
}

impl fmt::Debug for SoundCloudTokens {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SoundCloudTokens")
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_at_unix", &self.expires_at_unix)
            .field("token_type", &self.token_type)
            .field("scope", &self.scope)
            .finish()
    }
}

/// A resolved SoundCloud stream URL.
///
/// The `/streams` response contains HLS playlist URLs (`hls_aac_160_url` preferred, then
/// `hls_mp3_128_url`). The `preview_mp3_128_url` preview snippet is rejected instead of being
/// returned as a full stream. Fetching these URLs is expected to require
/// `Authorization: OAuth <access_token>` plus authenticated redirect resolution; see the module
/// documentation. This module only resolves the URL and never downloads audio or writes files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundCloudStream {
    /// HTTPS URL from the `/streams` response (for example an HLS `.m3u8` playlist).
    pub url: String,
    /// Best-effort MIME type for the representation.
    pub mime_type: Option<String>,
    /// Selected transcoding label: `hls_aac_160` or `hls_mp3_128`.
    pub quality: Option<String>,
    /// Unix timestamp in seconds when known; always `None` because `/streams` documents no
    /// expiry field.
    pub expires_at: Option<u64>,
}

/// SoundCloud search and stream-resolution provider backed by the official API.
///
/// Search requires an OAuth access token argument rather than implementing the synchronous
/// [`crate::MediaProvider`] trait, because SoundCloud requests must carry
/// `Authorization: OAuth ACCESS_TOKEN` and tokens are managed by the caller.
#[derive(Clone, Debug)]
pub struct SoundCloudProvider<H = UreqSoundCloudHttp> {
    http: H,
}

impl SoundCloudProvider<UreqSoundCloudHttp> {
    /// Creates a provider using the production `ureq` transport.
    #[must_use]
    pub fn new() -> Self {
        Self {
            http: UreqSoundCloudHttp::default(),
        }
    }
}

impl Default for SoundCloudProvider<UreqSoundCloudHttp> {
    fn default() -> Self {
        Self::new()
    }
}

impl<H: SoundCloudHttp> SoundCloudProvider<H> {
    /// Creates a provider with a custom HTTP transport (used for tests).
    #[must_use]
    pub fn with_http(http: H) -> Self {
        Self { http }
    }

    /// Stable provider identifier, always `"soundcloud"`.
    #[must_use]
    pub fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    /// Searches SoundCloud tracks via `GET /tracks?q=...&access=playable&limit=...`.
    ///
    /// The query is validated with the shared provider rules, the limit is clamped to
    /// `1..=20`, and the token is sent as `Authorization: OAuth <token>`. Entries with
    /// `streamable == false` are skipped; entries missing a title or track identifier are
    /// skipped. `source_id` prefers the current track URN (`urn`) and falls back to the legacy
    /// numeric `id`.
    pub fn search(
        &self,
        token: &str,
        request: SearchRequest,
    ) -> Result<Vec<SearchResult>, MediaError> {
        let token = validate_opaque_value(token, "access token")?;
        let query = normalize_query(&request.query)?;
        let limit = clamp_limit(request.limit);
        let url = format!(
            "{API_BASE_URL}/tracks?q={}&access=playable&limit={limit}&linked_partitioning=true",
            percent_encode_component(&query)
        );
        let http_request = SoundCloudHttpRequest::get(url, api_headers(token));
        let response = self.http.send(http_request)?;
        ensure_status("search", 200, &response)?;
        parse_search(&response.body, limit)
    }

    /// Resolves the highest-quality documented full stream URL for a track.
    ///
    /// `track_id` may be a numeric SoundCloud track id or a `soundcloud:tracks:<id>` URN; the
    /// request path always uses the URN form required by the OpenAPI spec:
    /// `GET /tracks/{track_urn}/streams`. Only HTTPS stream URLs are accepted. Preview snippets
    /// are rejected with a clear preview-only error. The returned URL is expected to need the
    /// same OAuth header when fetched (see module docs).
    pub fn resolve_stream(
        &self,
        token: &str,
        track_id: &str,
    ) -> Result<SoundCloudStream, MediaError> {
        let token = validate_opaque_value(token, "access token")?;
        let track_urn = normalize_track_urn(track_id)?;
        let url = format!("{API_BASE_URL}/tracks/{track_urn}/streams");
        let http_request = SoundCloudHttpRequest::get(url, api_headers(token));
        let response = self.http.send(http_request)?;
        ensure_status("streams", 200, &response)?;
        parse_streams(&response.body)
    }

    /// Returns metadata-only quality information for the best documented full stream.
    ///
    /// The returned stream URL from the `/streams` endpoint is discarded and never exposed,
    /// stored or logged.
    pub fn audio_quality_summary(
        &self,
        token: &str,
        track_id: &str,
    ) -> Result<QualityInfo, MediaError> {
        let stream = self.resolve_stream(token, track_id)?;
        Ok(official_stream_quality(
            stream.quality.as_deref().unwrap_or_default(),
        ))
    }

    /// Resolves a SoundCloud track permalink (or allowlisted `on.soundcloud.com` short link)
    /// through the official `GET /resolve` endpoint and returns metadata plus the numeric track
    /// id. Stream quality is derived best-effort from the documented `/streams` endpoint.
    pub fn url_track_metadata(
        &self,
        token: &str,
        raw_url: &str,
    ) -> Result<ResolvedUrlTrack, MediaError> {
        let token = validate_opaque_value(token, "access token")?;
        let permalink = resolve_soundcloud_permalink_url(raw_url)?;
        let url = format!(
            "{API_BASE_URL}/resolve?url={}",
            percent_encode_component(&permalink)
        );
        let request = SoundCloudHttpRequest::get(url, api_headers(token));
        let response = self.http.send(request)?;
        ensure_status("resolve", 200, &response)?;
        let mut track = parse_resolved_track(&response.body)?;
        if let Ok(stream) = self.resolve_stream(token, &track.source_id) {
            track.quality = Some(official_stream_quality(
                stream.quality.as_deref().unwrap_or_default(),
            ));
        }
        Ok(track)
    }
}

/// Extracts a numeric SoundCloud track id, preferring the legacy numeric `id` over the URN.
fn track_numeric_id(object: &Map<String, Value>) -> Option<String> {
    let direct = match object.get("id") {
        Some(Value::Number(number)) => number
            .as_u64()
            .filter(|id| *id > 0)
            .map(|id| id.to_string()),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            (is_digits(trimmed) && trimmed != "0").then(|| trimmed.to_owned())
        }
        _ => None,
    };
    direct.or_else(|| {
        non_empty_str(object.get("urn"))
            .and_then(|urn| urn.strip_prefix("soundcloud:tracks:"))
            .filter(|digits| is_digits(digits) && *digits != "0")
            .map(str::to_owned)
    })
}

fn parse_resolved_track(body: &str) -> Result<ResolvedUrlTrack, MediaError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| MediaError::Parse(format!("invalid SoundCloud resolve JSON: {error}")))?;
    let object = value.as_object().ok_or_else(|| {
        MediaError::Parse("SoundCloud resolve response must be a JSON object".to_owned())
    })?;
    if object.get("streamable").and_then(Value::as_bool) == Some(false) {
        return Err(MediaError::Upstream(
            "this SoundCloud track is not streamable".to_owned(),
        ));
    }
    let title = non_empty_str(object.get("title"))
        .ok_or_else(|| MediaError::Parse("SoundCloud track has no title".to_owned()))?
        .to_owned();
    let source_id = track_numeric_id(object)
        .ok_or_else(|| MediaError::Parse("SoundCloud track has no id".to_owned()))?;
    let user = object.get("user").and_then(Value::as_object);
    let artist = user
        .and_then(|user| non_empty_str(user.get("username")))
        .map(str::to_owned);
    let duration_secs = object
        .get("duration")
        .and_then(value_to_u64)
        .map(|millis| millis / 1000);
    let thumbnail_url = non_empty_str(object.get("artwork_url"))
        .and_then(|url| soundcloud_thumbnail_url(Some(url)))
        .or_else(|| {
            user.and_then(|user| non_empty_str(user.get("avatar_url")))
                .and_then(|url| soundcloud_thumbnail_url(Some(url)))
        });
    Ok(ResolvedUrlTrack {
        provider: PROVIDER_NAME.to_owned(),
        source_id,
        title,
        artist,
        duration_secs,
        thumbnail_url,
        quality: None,
    })
}

/// Maps a documented official SoundCloud stream label (`hls_aac_160`, `hls_mp3_128`) to quality.
fn official_stream_quality(label: &str) -> QualityInfo {
    let lowered = label.trim().to_ascii_lowercase();
    let mime = if lowered.contains("aac") {
        "audio/mp4; codecs=\"mp4a.40.2\""
    } else if lowered.contains("mp3") {
        "audio/mpeg"
    } else {
        "application/vnd.apple.mpegurl"
    };
    quality_from_transcoding("hls", mime, &lowered, &lowered)
}

/// Validates and normalizes a configuration.
fn validate_config(config: &SoundCloudConfig) -> Result<SoundCloudConfig, MediaError> {
    let client_id = validate_opaque_value(&config.client_id, "client_id")?.to_owned();
    let client_secret = match &config.client_secret {
        None => None,
        Some(secret) => Some(validate_opaque_value(secret, "client_secret")?.to_owned()),
    };
    let redirect_uri = validate_redirect_uri(&config.redirect_uri)?;
    let mut scopes = Vec::with_capacity(config.scopes.len());
    for scope in &config.scopes {
        let trimmed = scope.trim();
        if trimmed.is_empty() {
            return Err(MediaError::InvalidConfig(
                "scope must not be empty".to_owned(),
            ));
        }
        if trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
        {
            return Err(MediaError::InvalidConfig(
                "scope must not contain whitespace or control characters".to_owned(),
            ));
        }
        scopes.push(trimmed.to_owned());
    }
    Ok(SoundCloudConfig {
        client_id,
        client_secret,
        redirect_uri,
        scopes,
    })
}

/// Validates an opaque secret/token-like value: non-empty, no whitespace or control chars.
fn validate_opaque_value<'a>(value: &'a str, label: &str) -> Result<&'a str, MediaError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(MediaError::InvalidConfig(format!(
            "{label} must not be empty"
        )));
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(MediaError::InvalidConfig(format!(
            "{label} must not contain whitespace or control characters"
        )));
    }
    Ok(trimmed)
}

/// Validates an OAuth redirect URI: `https`, or `http` only for loopback hosts.
fn validate_redirect_uri(input: &str) -> Result<String, MediaError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(MediaError::InvalidConfig(
            "redirect_uri must not be empty".to_owned(),
        ));
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return Err(MediaError::InvalidConfig(
            "redirect_uri contains forbidden characters".to_owned(),
        ));
    }
    if trimmed.contains('#') {
        return Err(MediaError::InvalidConfig(
            "redirect_uri must not contain a fragment".to_owned(),
        ));
    }
    let Some((scheme_raw, rest)) = trimmed.split_once("://") else {
        return Err(MediaError::InvalidConfig(
            "redirect_uri must start with https:// (or http:// for loopback hosts)".to_owned(),
        ));
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(MediaError::InvalidConfig(format!(
            "redirect_uri uses unsupported scheme: {scheme_raw}"
        )));
    }
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err(MediaError::InvalidConfig(
            "redirect_uri must include a host".to_owned(),
        ));
    }
    if authority.contains('@') {
        return Err(MediaError::InvalidConfig(
            "redirect_uri must not contain userinfo".to_owned(),
        ));
    }
    let host = extract_host(authority)?;
    if scheme == "http" && !is_loopback_host(&host) {
        return Err(MediaError::InvalidConfig(
            "http redirect_uri is only allowed for loopback hosts (localhost, 127.0.0.1, [::1])"
                .to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Extracts and validates the host portion of a redirect URI authority.
fn extract_host(authority: &str) -> Result<String, MediaError> {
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
        return Ok(format!("[{literal}]"));
    }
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
            "redirect_uri must include a host".to_owned(),
        ));
    }
    if !host
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.')
    {
        return Err(MediaError::InvalidConfig(
            "redirect_uri host contains invalid characters".to_owned(),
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
    Ok(host.to_owned())
}

/// Validates a TCP port as a decimal number in `1..=65535`.
fn validate_port(port: &str) -> Result<(), MediaError> {
    if port.is_empty() || !port.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(MediaError::InvalidConfig(
            "redirect_uri has an invalid port".to_owned(),
        ));
    }
    match port.parse::<u16>() {
        Ok(1..=u16::MAX) => Ok(()),
        _ => Err(MediaError::InvalidConfig(
            "redirect_uri has an invalid port".to_owned(),
        )),
    }
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]"
}

/// Validates an RFC 7636 code verifier (43..=128 unreserved characters).
fn validate_rfc7636_verifier(verifier: &str) -> Result<(), MediaError> {
    let length = verifier.chars().count();
    if !(PKCE_VERIFIER_MIN_CHARS..=PKCE_VERIFIER_MAX_CHARS).contains(&length) {
        return Err(MediaError::InvalidConfig(format!(
            "PKCE code verifier must be {PKCE_VERIFIER_MIN_CHARS} to {PKCE_VERIFIER_MAX_CHARS} characters long, got {length}"
        )));
    }
    if !verifier
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
    {
        return Err(MediaError::InvalidConfig(
            "PKCE code verifier contains characters outside the RFC 7636 unreserved set".to_owned(),
        ));
    }
    Ok(())
}

/// Computes `BASE64URL(SHA-256(ASCII(verifier)))` without padding.
fn derive_challenge(verifier: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    let digest = hasher.finalize();
    URL_SAFE_NO_PAD.encode(digest)
}

/// Parses a token endpoint JSON body, computing `expires_at_unix` against `now_unix`.
fn parse_token_response(body: &str, now_unix: Option<u64>) -> Result<SoundCloudTokens, MediaError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| MediaError::Parse(format!("invalid SoundCloud token JSON: {error}")))?;
    let Some(object) = value.as_object() else {
        return Err(MediaError::Parse(
            "SoundCloud token response must be a JSON object".to_owned(),
        ));
    };
    let Some(access_token) = non_empty_str(object.get("access_token")) else {
        return Err(MediaError::Parse(
            "SoundCloud token response is missing access_token".to_owned(),
        ));
    };
    if access_token.chars().any(char::is_control) {
        return Err(MediaError::Parse(
            "SoundCloud token response access_token contains control characters".to_owned(),
        ));
    }
    let refresh_token = optional_token_field(object.get("refresh_token"), "refresh_token")?;
    if refresh_token
        .as_deref()
        .is_some_and(|token| token.chars().any(char::is_control))
    {
        return Err(MediaError::Parse(
            "SoundCloud token response refresh_token contains control characters".to_owned(),
        ));
    }
    let expires_at_unix = object
        .get("expires_in")
        .and_then(value_to_u64)
        .and_then(|expires_in| now_unix.map(|now| now.saturating_add(expires_in)));
    let token_type = optional_token_field(object.get("token_type"), "token_type")?
        .unwrap_or_else(|| "bearer".to_owned());
    let scope = optional_token_field(object.get("scope"), "scope")?.unwrap_or_default();
    Ok(SoundCloudTokens {
        access_token: access_token.to_owned(),
        refresh_token,
        expires_at_unix,
        token_type,
        scope,
    })
}

fn optional_token_field(value: Option<&Value>, field: &str) -> Result<Option<String>, MediaError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_owned()))
            }
        }
        Some(_) => Err(MediaError::Parse(format!(
            "SoundCloud token response field {field} must be a string"
        ))),
    }
}

/// Parses a `/tracks` search response into provider-agnostic results.
fn parse_search(body: &str, limit: usize) -> Result<Vec<SearchResult>, MediaError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| MediaError::Parse(format!("invalid SoundCloud search JSON: {error}")))?;
    let entries = match &value {
        Value::Array(entries) => entries,
        Value::Object(object) => object
            .get("collection")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                MediaError::Parse(
                    "SoundCloud search response is missing a collection array".to_owned(),
                )
            })?,
        _ => {
            return Err(MediaError::Parse(
                "SoundCloud search response must be a JSON object or array".to_owned(),
            ));
        }
    };
    let mut results = Vec::new();
    for entry in entries {
        if results.len() >= limit {
            break;
        }
        let Some(object) = entry.as_object() else {
            continue;
        };
        if object.get("streamable").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let Some(title) = non_empty_str(object.get("title")) else {
            continue;
        };
        let Some(source_id) = track_source_id(object) else {
            continue;
        };
        let author = object
            .get("user")
            .and_then(Value::as_object)
            .and_then(|user| non_empty_str(user.get("username")))
            .map(str::to_owned);
        let duration_secs = object
            .get("duration")
            .and_then(value_to_u64)
            .map(|millis| millis / 1000);
        let url = non_empty_str(object.get("permalink_url")).map(str::to_owned);
        results.push(SearchResult {
            provider: PROVIDER_NAME.to_owned(),
            source_id,
            title: title.to_owned(),
            artist: author.clone(),
            author,
            duration_secs,
            url,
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

/// Prefers the current track URN, falling back to the legacy numeric `id`.
fn track_source_id(object: &Map<String, Value>) -> Option<String> {
    if let Some(urn) = non_empty_str(object.get("urn"))
        && is_track_urn(urn)
    {
        return Some(urn.to_owned());
    }
    match object.get("id") {
        Some(Value::Number(number)) => number.as_u64().map(|id| id.to_string()),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if is_digits(trimmed) {
                Some(trimmed.to_owned())
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Normalizes a numeric track id or full track URN into a `soundcloud:tracks:<id>` URN.
fn normalize_track_urn(raw: &str) -> Result<String, MediaError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(MediaError::InvalidSourceId(
            "track id must not be empty".to_owned(),
        ));
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(MediaError::InvalidSourceId(
            "track id contains forbidden characters".to_owned(),
        ));
    }
    if is_track_urn(trimmed) {
        return Ok(trimmed.to_owned());
    }
    if is_digits(trimmed) {
        return Ok(format!("soundcloud:tracks:{trimmed}"));
    }
    Err(MediaError::InvalidSourceId(
        "track id must be a numeric SoundCloud track id or a soundcloud:tracks:<id> URN".to_owned(),
    ))
}

fn is_track_urn(value: &str) -> bool {
    value
        .strip_prefix("soundcloud:tracks:")
        .is_some_and(is_digits)
}

fn is_digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// Parses a `/tracks/{track_urn}/streams` payload, preferring HLS AAC 160.
fn parse_streams(body: &str) -> Result<SoundCloudStream, MediaError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| MediaError::Parse(format!("invalid SoundCloud streams JSON: {error}")))?;
    let Some(object) = value.as_object() else {
        return Err(MediaError::Parse(
            "SoundCloud streams response must be a JSON object".to_owned(),
        ));
    };
    for (field, mime_type, quality) in STREAM_CANDIDATES {
        let Some(raw) = object.get(field) else {
            continue;
        };
        let url = match raw {
            Value::Null => continue,
            Value::String(text) => text.trim(),
            _ => {
                return Err(MediaError::Parse(format!(
                    "SoundCloud streams field {field} must be a string"
                )));
            }
        };
        if url.is_empty() {
            continue;
        }
        validate_stream_url(url)?;
        return Ok(SoundCloudStream {
            url: url.to_owned(),
            mime_type: Some(mime_type.to_owned()),
            quality: Some(quality.to_owned()),
            expires_at: None,
        });
    }
    let preview_offered = match object.get("preview_mp3_128_url") {
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Null) | None => false,
        Some(_) => {
            return Err(MediaError::Parse(
                "SoundCloud streams field preview_mp3_128_url must be a string".to_owned(),
            ));
        }
    };
    if preview_offered {
        return Err(MediaError::Upstream(
            "SoundCloud only provides a preview snippet for this track; full track playback is not supported"
                .to_owned(),
        ));
    }
    Err(MediaError::Upstream(
        "SoundCloud streams response contains no playable stream URL".to_owned(),
    ))
}

/// Validates that a returned stream URL is an absolute HTTPS URL with a host.
fn validate_stream_url(url: &str) -> Result<(), MediaError> {
    if url.is_empty() || url.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(MediaError::Parse(
            "SoundCloud stream URL contains forbidden characters".to_owned(),
        ));
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(MediaError::Parse(
            "SoundCloud stream URL must be an absolute https URL".to_owned(),
        ));
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(MediaError::Parse(
            "SoundCloud stream URL must use https".to_owned(),
        ));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.starts_with(':') || authority.contains('@') {
        return Err(MediaError::Parse(
            "SoundCloud stream URL must include a host".to_owned(),
        ));
    }
    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((literal, _remainder)) = bracketed.split_once(']') else {
            return Err(MediaError::Parse(
                "SoundCloud stream URL has an invalid IPv6 host".to_owned(),
            ));
        };
        if literal.is_empty() {
            return Err(MediaError::Parse(
                "SoundCloud stream URL must include a host".to_owned(),
            ));
        }
    } else {
        let host = authority.split(':').next().unwrap_or_default();
        if host.is_empty() {
            return Err(MediaError::Parse(
                "SoundCloud stream URL must include a host".to_owned(),
            ));
        }
    }
    Ok(())
}

fn api_headers(token: &str) -> Vec<(String, String)> {
    vec![
        ("Accept".to_owned(), JSON_ACCEPT.to_owned()),
        (
            "Authorization".to_owned(),
            format!("{AUTHORIZATION_SCHEME} {token}"),
        ),
    ]
}

fn form_headers() -> Vec<(String, String)> {
    vec![
        ("Accept".to_owned(), JSON_ACCEPT.to_owned()),
        ("Content-Type".to_owned(), FORM_CONTENT_TYPE.to_owned()),
    ]
}

fn encode_form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(key, value)| {
            format!(
                "{}={}",
                percent_encode_component(key),
                percent_encode_component(value)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Percent-encodes a query/form component (RFC 3986 unreserved characters are kept).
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
fn ensure_status(
    context: &str,
    expected: u16,
    response: &SoundCloudHttpResponse,
) -> Result<(), MediaError> {
    if response.status == expected {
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

fn unix_now() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    use super::*;
    use crate::provider::MAX_QUERY_CHARS;

    const CLIENT_ID: &str = "test-client-id";
    const CLIENT_SECRET: &str = "test-client-secret";
    const REDIRECT_URI: &str = "https://app.example/callback";
    const RFC_VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const RFC_CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    #[derive(Debug)]
    enum FakeReply {
        Ok(SoundCloudHttpResponse),
        Err(String),
    }

    #[derive(Clone, Debug, Default)]
    struct FakeHttp {
        calls: Rc<RefCell<Vec<SoundCloudHttpRequest>>>,
        replies: Rc<RefCell<VecDeque<FakeReply>>>,
    }

    impl FakeHttp {
        fn new() -> Self {
            Self::default()
        }

        fn with_ok(self, status: u16, body: impl Into<String>) -> Self {
            self.replies
                .borrow_mut()
                .push_back(FakeReply::Ok(SoundCloudHttpResponse {
                    status,
                    body: body.into(),
                }));
            self
        }

        fn with_transport_error(self, message: &str) -> Self {
            self.replies
                .borrow_mut()
                .push_back(FakeReply::Err(message.to_owned()));
            self
        }

        fn calls(&self) -> Vec<SoundCloudHttpRequest> {
            self.calls.borrow().clone()
        }
    }

    impl SoundCloudHttp for FakeHttp {
        fn send(
            &self,
            request: SoundCloudHttpRequest,
        ) -> Result<SoundCloudHttpResponse, MediaError> {
            self.calls.borrow_mut().push(request);
            match self.replies.borrow_mut().pop_front() {
                Some(FakeReply::Ok(response)) => Ok(response),
                Some(FakeReply::Err(message)) => Err(MediaError::Transport(message)),
                None => Err(MediaError::Transport("no fake response queued".to_owned())),
            }
        }
    }

    fn test_config() -> SoundCloudConfig {
        SoundCloudConfig::new(CLIENT_ID, REDIRECT_URI)
            .with_client_secret(CLIENT_SECRET)
            .with_scopes(["non-expiring"])
    }

    fn test_auth(http: FakeHttp) -> SoundCloudAuth<FakeHttp> {
        SoundCloudAuth::with_http(test_config(), http).expect("test config should be valid")
    }

    fn test_provider(http: FakeHttp) -> SoundCloudProvider<FakeHttp> {
        SoundCloudProvider::with_http(http)
    }

    fn rfc_pkce() -> PkcePair {
        PkcePair::from_verifier(RFC_VERIFIER).expect("RFC verifier should be valid")
    }

    fn header_value<'a>(request: &'a SoundCloudHttpRequest, name: &str) -> Option<&'a str> {
        request
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn percent_decode(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'%' && index + 2 < bytes.len() {
                let high = (bytes[index + 1] as char).to_digit(16);
                let low = (bytes[index + 2] as char).to_digit(16);
                if let (Some(high), Some(low)) = (high, low) {
                    out.push(((high << 4) | low) as u8);
                    index += 3;
                    continue;
                }
            }
            out.push(bytes[index]);
            index += 1;
        }
        String::from_utf8(out).unwrap_or_default()
    }

    fn parse_query(query: &str) -> Vec<(String, String)> {
        query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (percent_decode(key), percent_decode(value))
            })
            .collect()
    }

    fn param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
        params
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn pkce_rfc7636_appendix_b_test_vector() {
        let pair = rfc_pkce();
        assert_eq!(pair.verifier, RFC_VERIFIER);
        assert_eq!(pair.challenge, RFC_CHALLENGE);
    }

    #[test]
    fn pkce_generate_produces_secure_rfc7636_pairs() {
        let first = PkcePair::generate().expect("PKCE generation should succeed");
        let second = PkcePair::generate().expect("PKCE generation should succeed");
        assert_eq!(first.verifier.len(), 43);
        assert_eq!(first.challenge.len(), 43);
        assert!(!first.verifier.contains('='));
        assert!(!first.challenge.contains('='));
        assert!(first.verifier.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
        }));
        let expected =
            PkcePair::from_verifier(first.verifier.clone()).expect("generated verifier is valid");
        assert_eq!(first.challenge, expected.challenge);
        assert_ne!(first.verifier, second.verifier);
        assert_ne!(first.challenge, second.challenge);
    }

    #[test]
    fn pkce_from_verifier_rejects_invalid_verifiers() {
        let too_short = "a".repeat(42);
        let too_long = "a".repeat(129);
        let mut invalid_chars = "a".repeat(42);
        invalid_chars.push('+');
        let mut whitespace = "a".repeat(42);
        whitespace.push(' ');
        for verifier in [
            String::new(),
            too_short,
            too_long,
            invalid_chars,
            whitespace,
            "é".repeat(43),
        ] {
            let error = PkcePair::from_verifier(verifier).expect_err("invalid verifier must fail");
            assert!(matches!(error, MediaError::InvalidConfig(_)), "{error:?}");
        }
    }

    #[test]
    fn config_validation_accepts_https_and_loopback_redirects_and_rejects_others() {
        let http = FakeHttp::new();
        for redirect in [
            "https://app.example/callback",
            "https://app.example/cb?x=1",
            "http://localhost:8080/cb",
            "http://127.0.0.1:3000/cb",
            "http://[::1]:3000/cb",
        ] {
            let config = SoundCloudConfig::new(CLIENT_ID, redirect);
            assert!(
                SoundCloudAuth::with_http(config, http.clone()).is_ok(),
                "redirect {redirect}"
            );
        }
        for redirect in [
            "",
            "   ",
            "http://example.com/cb",
            "http://localhost.evil.example/cb",
            "https://",
            "https://user@app.example/cb",
            "https://app.example/cb#frag",
            "my-app://soundcloud/callback",
            "ftp://app.example/cb",
            "https://app.example:99999/cb",
        ] {
            let config = SoundCloudConfig::new(CLIENT_ID, redirect);
            let error = SoundCloudAuth::with_http(config, http.clone())
                .expect_err("invalid redirect must fail");
            assert!(
                matches!(error, MediaError::InvalidConfig(_)),
                "redirect {redirect}: {error:?}"
            );
        }
        for config in [
            SoundCloudConfig::new("", REDIRECT_URI),
            SoundCloudConfig::new("   ", REDIRECT_URI),
            SoundCloudConfig::new("client id", REDIRECT_URI),
            SoundCloudConfig::new(CLIENT_ID, REDIRECT_URI).with_client_secret(""),
            SoundCloudConfig::new(CLIENT_ID, REDIRECT_URI).with_scopes(["valid", "bad scope"]),
            SoundCloudConfig::new(CLIENT_ID, REDIRECT_URI).with_scopes([""]),
        ] {
            let error = SoundCloudAuth::with_http(config, http.clone())
                .expect_err("invalid config must fail");
            assert!(matches!(error, MediaError::InvalidConfig(_)), "{error:?}");
        }
    }

    #[test]
    fn config_and_auth_debug_redact_credentials() {
        let config = test_config();
        let debug = format!("{config:?}");
        assert!(!debug.contains(CLIENT_ID));
        assert!(!debug.contains(CLIENT_SECRET));
        assert!(debug.contains("<redacted>"));
        assert!(debug.contains(REDIRECT_URI));
        let auth = test_auth(FakeHttp::new());
        let auth_debug = format!("{auth:?}");
        assert!(!auth_debug.contains(CLIENT_ID));
        assert!(!auth_debug.contains(CLIENT_SECRET));
        assert!(auth_debug.contains("SoundCloudAuth"));
    }

    #[test]
    fn authorization_url_contains_required_oauth_pkce_parameters() {
        let auth = test_auth(FakeHttp::new());
        let pkce = rfc_pkce();
        let url = auth
            .authorization_url("state-123", &pkce)
            .expect("authorization URL should be built");
        assert!(url.starts_with("https://secure.soundcloud.com/authorize?"));
        let query = url.split_once('?').expect("query string").1;
        let params = parse_query(query);
        assert_eq!(param(&params, "client_id"), Some(CLIENT_ID));
        assert_eq!(param(&params, "redirect_uri"), Some(REDIRECT_URI));
        assert_eq!(param(&params, "response_type"), Some("code"));
        assert_eq!(param(&params, "code_challenge"), Some(RFC_CHALLENGE));
        assert_eq!(param(&params, "code_challenge_method"), Some("S256"));
        assert_eq!(param(&params, "state"), Some("state-123"));
        assert_eq!(param(&params, "scope"), Some("non-expiring"));
        assert!(!url.contains(RFC_VERIFIER));
        assert!(!url.contains(CLIENT_SECRET));
    }

    #[test]
    fn authorization_url_joins_scopes_and_omits_empty_scope() {
        let config =
            SoundCloudConfig::new(CLIENT_ID, REDIRECT_URI).with_scopes(["non-expiring", "profile"]);
        let auth = SoundCloudAuth::with_http(config, FakeHttp::new()).expect("valid config");
        let url = auth
            .authorization_url("s", &rfc_pkce())
            .expect("url should be built");
        let params = parse_query(url.split_once('?').expect("query").1);
        assert_eq!(param(&params, "scope"), Some("non-expiring profile"));

        let no_scope_config = SoundCloudConfig::new(CLIENT_ID, REDIRECT_URI);
        let no_scope_auth =
            SoundCloudAuth::with_http(no_scope_config, FakeHttp::new()).expect("valid config");
        let no_scope_url = no_scope_auth
            .authorization_url("s", &rfc_pkce())
            .expect("url should be built");
        assert!(!no_scope_url.contains("scope="));
    }

    #[test]
    fn authorization_url_rejects_empty_state_or_pkce_fields() {
        let auth = test_auth(FakeHttp::new());
        let pkce = rfc_pkce();
        for state in ["", "   ", "bad state", "line\nbreak"] {
            let error = auth
                .authorization_url(state, &pkce)
                .expect_err("invalid state must fail");
            assert!(matches!(error, MediaError::InvalidConfig(_)));
        }
        let empty_challenge = PkcePair {
            verifier: RFC_VERIFIER.to_owned(),
            challenge: String::new(),
        };
        let error = auth
            .authorization_url("state", &empty_challenge)
            .expect_err("empty challenge must fail");
        assert!(matches!(error, MediaError::InvalidConfig(_)));
        let empty_verifier = PkcePair {
            verifier: String::new(),
            challenge: RFC_CHALLENGE.to_owned(),
        };
        let error = auth
            .authorization_url("state", &empty_verifier)
            .expect_err("empty verifier must fail");
        assert!(matches!(error, MediaError::InvalidConfig(_)));
    }

    #[test]
    fn exchange_code_posts_form_and_parses_tokens_with_redacted_debug() {
        let body = r#"{"access_token":"access-token-secret","refresh_token":"refresh-token-secret","expires_in":3600,"scope":"non-expiring","token_type":"bearer"}"#;
        let http = FakeHttp::new().with_ok(200, body);
        let auth = test_auth(http.clone());
        let pkce = rfc_pkce();
        let before = unix_now().expect("system clock after epoch");
        let tokens = auth
            .exchange_code("auth-code-123", &pkce)
            .expect("token exchange should succeed");
        let after = unix_now().expect("system clock after epoch");
        assert_eq!(tokens.access_token, "access-token-secret");
        assert_eq!(
            tokens.refresh_token.as_deref(),
            Some("refresh-token-secret")
        );
        assert_eq!(tokens.token_type, "bearer");
        assert_eq!(tokens.scope, "non-expiring");
        let expires = tokens
            .expires_at_unix
            .expect("expires_at should be computed");
        assert!(expires >= before + 3600 && expires <= after + 3600);

        let calls = http.calls();
        assert_eq!(calls.len(), 1);
        let request = &calls[0];
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://secure.soundcloud.com/oauth/token");
        assert_eq!(
            header_value(request, "Accept"),
            Some("application/json; charset=utf-8")
        );
        assert_eq!(
            header_value(request, "Content-Type"),
            Some("application/x-www-form-urlencoded")
        );
        assert_eq!(header_value(request, "Authorization"), None);
        let expected_body = format!(
            "grant_type=authorization_code&client_id={CLIENT_ID}&client_secret={CLIENT_SECRET}&redirect_uri=https%3A%2F%2Fapp.example%2Fcallback&code_verifier={RFC_VERIFIER}&code=auth-code-123"
        );
        assert_eq!(request.body.as_deref(), Some(expected_body.as_str()));

        let debug = format!("{tokens:?}");
        assert!(!debug.contains("access-token-secret"));
        assert!(!debug.contains("refresh-token-secret"));
        assert!(debug.contains("<redacted>"));
        assert!(debug.contains("Some(\"<redacted>\")"));
    }

    #[test]
    fn exchange_code_and_refresh_require_confidential_client_secret() {
        let config = SoundCloudConfig::new(CLIENT_ID, REDIRECT_URI);
        let http = FakeHttp::new();
        let auth = SoundCloudAuth::with_http(config, http.clone())
            .expect("config without secret can still build auth URLs");
        let error = auth
            .exchange_code("code", &rfc_pkce())
            .expect_err("missing secret must fail");
        assert!(matches!(error, MediaError::InvalidConfig(_)));
        let error = auth
            .refresh("refresh")
            .expect_err("missing secret must fail");
        assert!(matches!(error, MediaError::InvalidConfig(_)));
        assert!(http.calls().is_empty());
        assert!(auth.authorization_url("state", &rfc_pkce()).is_ok());
    }

    #[test]
    fn token_errors_are_mapped_upstream_without_leaking_request_secrets() {
        let http = FakeHttp::new().with_ok(
            401,
            r#"{"error":"invalid_grant","error_description":"code expired"}"#,
        );
        let auth = test_auth(http);
        let error = auth
            .exchange_code("auth-code-secret", &rfc_pkce())
            .expect_err("401 must fail");
        match &error {
            MediaError::Upstream(message) => {
                assert!(message.contains("401"));
                assert!(message.contains("invalid_grant"));
                assert!(!message.contains(CLIENT_SECRET));
                assert!(!message.contains("auth-code-secret"));
                assert!(!message.contains(RFC_VERIFIER));
            }
            other => panic!("expected upstream error, got {other:?}"),
        }
    }

    #[test]
    fn token_response_parsing_rejects_malformed_payloads() {
        for body in [
            "not json",
            "[]",
            "{}",
            r#"{"access_token":""}"#,
            r#"{"access_token":null}"#,
            r#"{"access_token":"tok","refresh_token":42}"#,
            r#"{"access_token":"tok","token_type":42}"#,
            r#"{"access_token":"tok","scope":42}"#,
            r#"{"access_token":"bad\ntoken"}"#,
            r#"{"access_token":"tok","refresh_token":"bad\ntoken"}"#,
        ] {
            let error = parse_token_response(body, Some(1_000))
                .expect_err("malformed token response must fail");
            assert!(
                matches!(error, MediaError::Parse(_)),
                "body {body}: {error:?}"
            );
        }
    }

    #[test]
    fn token_response_parsing_defaults_optional_fields_and_computes_expiry() {
        let tokens =
            parse_token_response(r#"{"access_token":"tok","expires_in":3600}"#, Some(1_000))
                .expect("minimal token response");
        assert_eq!(tokens.access_token, "tok");
        assert_eq!(tokens.refresh_token, None);
        assert_eq!(tokens.expires_at_unix, Some(4_600));
        assert_eq!(tokens.token_type, "bearer");
        assert_eq!(tokens.scope, "");

        let tokens = parse_token_response(
            r#"{"access_token":"tok","refresh_token":null,"expires_in":12.4,"scope":"a b","token_type":"mac"}"#,
            Some(100),
        )
        .expect("token response");
        assert_eq!(tokens.refresh_token, None);
        assert_eq!(tokens.expires_at_unix, Some(112));
        assert_eq!(tokens.token_type, "mac");
        assert_eq!(tokens.scope, "a b");

        let tokens = parse_token_response(r#"{"access_token":"tok","expires_in":3600}"#, None)
            .expect("token response without clock");
        assert_eq!(tokens.expires_at_unix, None);
    }

    #[test]
    fn refresh_posts_refresh_grant_and_returns_rotated_tokens() {
        let body = r#"{"access_token":"new-access","refresh_token":"new-refresh","expires_in":1800,"scope":"non-expiring"}"#;
        let http = FakeHttp::new().with_ok(200, body);
        let auth = test_auth(http.clone());
        let tokens = auth
            .refresh("old-refresh-token")
            .expect("refresh should succeed");
        assert_eq!(tokens.access_token, "new-access");
        assert_eq!(tokens.refresh_token.as_deref(), Some("new-refresh"));
        assert_eq!(tokens.scope, "non-expiring");
        let calls = http.calls();
        assert_eq!(calls.len(), 1);
        let request = &calls[0];
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://secure.soundcloud.com/oauth/token");
        assert_eq!(
            header_value(request, "Content-Type"),
            Some("application/x-www-form-urlencoded")
        );
        let expected_body = format!(
            "grant_type=refresh_token&client_id={CLIENT_ID}&client_secret={CLIENT_SECRET}&refresh_token=old-refresh-token"
        );
        assert_eq!(request.body.as_deref(), Some(expected_body.as_str()));
        assert!(!expected_body.contains("redirect_uri"));
    }

    #[test]
    fn refresh_rejects_invalid_token_and_maps_transport_errors() {
        let http = FakeHttp::new();
        let auth = test_auth(http.clone());
        for token in ["", "   ", "bad token", "line\nbreak"] {
            let error = auth
                .refresh(token)
                .expect_err("invalid refresh token must fail");
            assert!(matches!(error, MediaError::InvalidConfig(_)));
        }
        assert!(http.calls().is_empty());

        let http = FakeHttp::new().with_transport_error("connection reset");
        let auth = test_auth(http);
        let error = auth
            .refresh("refresh-token")
            .expect_err("transport error must fail");
        assert!(matches!(error, MediaError::Transport(message) if message == "connection reset"));
    }

    #[test]
    fn maps_documented_stream_labels_to_metadata_only_quality() {
        let aac = official_stream_quality("hls_aac_160");
        assert_eq!(aac.tier, crate::discovery::QualityTier::High);
        assert_eq!(aac.codec.as_deref(), Some("aac"));
        assert_eq!(aac.container.as_deref(), Some("m4a"));
        assert_eq!(aac.bitrate_kbps, Some(160));
        assert_eq!(aac.protocol.as_deref(), Some("hls"));
        let mp3 = official_stream_quality("hls_mp3_128");
        assert_eq!(mp3.tier, crate::discovery::QualityTier::Medium);
        assert_eq!(mp3.codec.as_deref(), Some("mp3"));
        assert_eq!(mp3.bitrate_kbps, Some(128));
        let serialized = serde_json::to_string(&aac).expect("quality json");
        assert!(!serialized.contains("http"));
        assert!(!serialized.contains("url"));
    }

    #[test]
    fn resolves_soundcloud_url_via_official_resolve_endpoint() {
        let track_body = r#"{
            "urn": "soundcloud:tracks:1001",
            "id": 1001,
            "title": "Resolved Track",
            "user": {"username": "Artist One", "avatar_url": "https://i1.sndcdn.com/avatars-a-large.jpg"},
            "duration": 40000,
            "artwork_url": "https://i1.sndcdn.com/artworks-abc-large.jpg",
            "streamable": true
        }"#;
        let streams_body = r#"{
            "hls_aac_160_url": "https://api.soundcloud.com/media/soundcloud:tracks:1001/abc/hls.m3u8",
            "hls_mp3_128_url": null
        }"#;
        let http = FakeHttp::new()
            .with_ok(200, track_body)
            .with_ok(200, streams_body);
        let provider = test_provider(http.clone());
        let resolved = provider
            .url_track_metadata(
                "test-access-token",
                "https://soundcloud.com/artist-one/resolved-track?utm_source=x",
            )
            .expect("resolve should succeed");
        assert_eq!(resolved.provider, "soundcloud");
        assert_eq!(resolved.source_id, "1001");
        assert_eq!(resolved.title, "Resolved Track");
        assert_eq!(resolved.artist.as_deref(), Some("Artist One"));
        assert_eq!(resolved.duration_secs, Some(40));
        assert_eq!(
            resolved.thumbnail_url.as_deref(),
            Some("https://i1.sndcdn.com/artworks-abc-t500x500.jpg")
        );
        let quality = resolved.quality.expect("quality");
        assert_eq!(quality.tier, crate::discovery::QualityTier::High);
        assert_eq!(quality.bitrate_kbps, Some(160));
        assert_eq!(quality.sample_rate_hz, None);

        let calls = http.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0].url,
            "https://api.soundcloud.com/resolve?url=https%3A%2F%2Fsoundcloud.com%2Fartist-one%2Fresolved-track"
        );
        assert_eq!(calls[1].method, "GET");
        assert!(
            calls[1]
                .url
                .contains("/tracks/soundcloud:tracks:1001/streams")
        );
        assert!(
            calls
                .iter()
                .all(|call| header_value(call, "Authorization") == Some("OAuth test-access-token"))
        );

        assert!(matches!(
            parse_resolved_track(r#"{"id":1,"title":"x","streamable":false}"#),
            Err(MediaError::Upstream(_))
        ));
        assert!(matches!(
            parse_resolved_track(r#"{"title":"x"}"#),
            Err(MediaError::Parse(_))
        ));
        assert!(matches!(
            parse_resolved_track("not json"),
            Err(MediaError::Parse(_))
        ));
        let urn_only = parse_resolved_track(r#"{"urn":"soundcloud:tracks:55","title":"URN"}"#)
            .expect("urn fallback");
        assert_eq!(urn_only.source_id, "55");
        assert_eq!(urn_only.title, "URN");
    }

    #[test]
    fn search_uses_official_tracks_endpoint_and_parses_collection() {
        let body = r#"{
            "collection": [
                {
                    "urn": "soundcloud:tracks:1001",
                    "id": 1001,
                    "title": "Modern Track",
                    "user": {"username": "Artist One"},
                    "duration": 40000,
                    "permalink_url": "https://soundcloud.com/artist-one/modern-track",
                    "streamable": true
                },
                {
                    "id": 1002,
                    "title": "Legacy Track",
                    "user": {"username": "Artist Two"},
                    "duration": 185500,
                    "permalink_url": "https://soundcloud.com/artist-two/legacy-track"
                },
                {
                    "id": 1003,
                    "title": "Not Streamable",
                    "streamable": false
                },
                {
                    "urn": "soundcloud:tracks:1004",
                    "title": "Missing Streamable Field Is Accepted",
                    "duration": 999
                }
            ],
            "next_href": "https://api.soundcloud.com/tracks?cursor=next"
        }"#;
        let http = FakeHttp::new().with_ok(200, body);
        let provider = test_provider(http.clone());
        let results = provider
            .search(
                "test-access-token",
                SearchRequest::new("  Daft Punk & é  ", 5),
            )
            .expect("search should succeed");
        assert_eq!(results.len(), 3);
        assert_eq!(
            results[0],
            SearchResult {
                provider: "soundcloud".to_owned(),
                source_id: "soundcloud:tracks:1001".to_owned(),
                title: "Modern Track".to_owned(),
                author: Some("Artist One".to_owned()),
                artist: Some("Artist One".to_owned()),
                duration_secs: Some(40),
                url: Some("https://soundcloud.com/artist-one/modern-track".to_owned()),
                thumbnail_url: None,
                album: None,
                album_artist: None,
                track_number: None,
                year: None,
                quality_hint: None,
            }
        );
        assert_eq!(results[1].source_id, "1002");
        assert_eq!(results[1].duration_secs, Some(185));
        assert_eq!(results[1].author.as_deref(), Some("Artist Two"));
        assert_eq!(results[2].source_id, "soundcloud:tracks:1004");
        assert_eq!(results[2].author, None);
        assert_eq!(results[2].duration_secs, Some(0));

        let calls = http.calls();
        assert_eq!(calls.len(), 1);
        let request = &calls[0];
        assert_eq!(request.method, "GET");
        assert_eq!(
            request.url,
            "https://api.soundcloud.com/tracks?q=Daft%20Punk%20%26%20%C3%A9&access=playable&limit=5&linked_partitioning=true"
        );
        assert_eq!(
            header_value(request, "Accept"),
            Some("application/json; charset=utf-8")
        );
        assert_eq!(
            header_value(request, "Authorization"),
            Some("OAuth test-access-token")
        );
        assert_eq!(header_value(request, "Content-Type"), None);
        assert_eq!(request.body, None);
    }

    #[test]
    fn search_clamps_limit_to_one_through_twenty() {
        let many_tracks = (1..=25)
            .map(|index| format!(r#"{{"id":{index},"title":"Track {index}","streamable":true}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let body = format!(r#"{{"collection":[{many_tracks}]}}"#);
        let http = FakeHttp::new()
            .with_ok(200, body.clone())
            .with_ok(200, body);
        let provider = test_provider(http.clone());
        let low = provider
            .search("token", SearchRequest::new("q", 0))
            .expect("search should succeed");
        assert_eq!(low.len(), 1);
        let high = provider
            .search("token", SearchRequest::new("q", 999))
            .expect("search should succeed");
        assert_eq!(high.len(), 20);
        let calls = http.calls();
        assert!(calls[0].url.contains("limit=1&"));
        assert!(calls[1].url.contains("limit=20&"));
    }

    #[test]
    fn search_accepts_legacy_array_and_rejects_malformed_responses() {
        let body = r#"[{"id":7,"title":"Legacy","user":{"username":"U"},"duration":1000,"permalink_url":"https://soundcloud.com/u/legacy"}]"#;
        let http = FakeHttp::new().with_ok(200, body);
        let results = test_provider(http)
            .search("token", SearchRequest::new("q", 3))
            .expect("legacy array should parse");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].source_id, "7");
        assert_eq!(results[0].duration_secs, Some(1));
        assert_eq!(
            results[0].url.as_deref(),
            Some("https://soundcloud.com/u/legacy")
        );

        for body in ["not json", "{}", r#"{"collection":"nope"}"#, "42"] {
            let http = FakeHttp::new().with_ok(200, body);
            let error = test_provider(http)
                .search("token", SearchRequest::new("q", 3))
                .expect_err("malformed search response must fail");
            assert!(
                matches!(error, MediaError::Parse(_)),
                "body {body}: {error:?}"
            );
        }

        let body = r#"{"collection":[null,5,{"id":1,"title":""},{"id":2,"title":"Ok"}]}"#;
        let http = FakeHttp::new().with_ok(200, body);
        let results = test_provider(http)
            .search("token", SearchRequest::new("q", 3))
            .expect("incomplete entries should be skipped");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Ok");
    }

    #[test]
    fn search_validates_query_token_and_maps_errors() {
        let http = FakeHttp::new();
        let provider = test_provider(http.clone());
        for query in ["", "   ", "bad\tquery", "line\nbreak"] {
            let error = provider
                .search("token", SearchRequest::new(query, 5))
                .expect_err("invalid query must fail");
            assert!(matches!(error, MediaError::InvalidQuery(_)));
        }
        let too_long = "é".repeat(MAX_QUERY_CHARS + 1);
        let error = provider
            .search("token", SearchRequest::new(too_long, 5))
            .expect_err("long query must fail");
        assert!(matches!(error, MediaError::InvalidQuery(_)));
        for token in ["", "   ", "bad token", "line\nbreak"] {
            let error = provider
                .search(token, SearchRequest::new("q", 5))
                .expect_err("invalid token must fail");
            assert!(matches!(error, MediaError::InvalidConfig(_)));
        }
        assert!(http.calls().is_empty());

        let http = FakeHttp::new().with_ok(401, r#"{"code":401,"message":"401 - Unauthorized"}"#);
        let error = test_provider(http)
            .search("token", SearchRequest::new("q", 5))
            .expect_err("401 must fail");
        match error {
            MediaError::Upstream(message) => {
                assert!(message.contains("401"));
                assert!(message.contains("Unauthorized"));
                assert!(!message.contains("token"));
            }
            other => panic!("expected upstream error, got {other:?}"),
        }

        let http = FakeHttp::new().with_transport_error("dns failure");
        let error = test_provider(http)
            .search("token", SearchRequest::new("q", 5))
            .expect_err("transport error must fail");
        assert!(matches!(error, MediaError::Transport(message) if message == "dns failure"));
    }

    #[test]
    fn resolve_stream_prefers_highest_quality_hls_aac_and_sends_oauth_header() {
        let body = r#"{
            "hls_aac_160_url": "https://api.soundcloud.com/tracks/soundcloud:tracks:308946187/streams/aaa/",
            "hls_mp3_128_url": "https://api.soundcloud.com/tracks/soundcloud:tracks:308946187/streams/bbb/",
            "preview_mp3_128_url": "https://api.soundcloud.com/tracks/soundcloud:tracks:308946187/streams/ccc/"
        }"#;
        let http = FakeHttp::new().with_ok(200, body).with_ok(200, body);
        let provider = test_provider(http.clone());
        let stream = provider
            .resolve_stream("test-token", "308946187")
            .expect("stream should resolve");
        assert_eq!(
            stream.url,
            "https://api.soundcloud.com/tracks/soundcloud:tracks:308946187/streams/aaa/"
        );
        assert_eq!(
            stream.mime_type.as_deref(),
            Some("application/vnd.apple.mpegurl")
        );
        assert_eq!(stream.quality.as_deref(), Some("hls_aac_160"));
        assert_eq!(stream.expires_at, None);

        let second = provider
            .resolve_stream("test-token", "soundcloud:tracks:308946187")
            .expect("URN stream should resolve");
        assert_eq!(second, stream);

        let calls = http.calls();
        assert_eq!(calls.len(), 2);
        for request in &calls {
            assert_eq!(request.method, "GET");
            assert_eq!(
                request.url,
                "https://api.soundcloud.com/tracks/soundcloud:tracks:308946187/streams"
            );
            assert_eq!(
                header_value(request, "Accept"),
                Some("application/json; charset=utf-8")
            );
            assert_eq!(
                header_value(request, "Authorization"),
                Some("OAuth test-token")
            );
            assert_eq!(request.body, None);
        }
    }

    #[test]
    fn resolve_stream_falls_back_to_hls_mp3_but_rejects_preview_only_tracks() {
        let mp3_body = r#"{"hls_aac_160_url":null,"hls_mp3_128_url":"https://api.soundcloud.com/streams/mp3.m3u8","preview_mp3_128_url":"https://api.soundcloud.com/streams/preview.mp3"}"#;
        let preview_body = r#"{"hls_aac_160_url":"","preview_mp3_128_url":"https://api.soundcloud.com/streams/preview.mp3"}"#;
        let http = FakeHttp::new()
            .with_ok(200, mp3_body)
            .with_ok(200, preview_body);
        let provider = test_provider(http);
        let stream = provider
            .resolve_stream("token", "42")
            .expect("mp3 fallback should resolve");
        assert_eq!(stream.url, "https://api.soundcloud.com/streams/mp3.m3u8");
        assert_eq!(
            stream.mime_type.as_deref(),
            Some("application/vnd.apple.mpegurl")
        );
        assert_eq!(stream.quality.as_deref(), Some("hls_mp3_128"));

        let error = provider
            .resolve_stream("token", "42")
            .expect_err("preview-only stream must not resolve as a full track");
        match error {
            MediaError::Upstream(message) => {
                assert!(message.contains("preview"), "{message}");
                assert!(message.contains("full track"), "{message}");
            }
            other => panic!("expected preview-only upstream error, got {other:?}"),
        }
    }

    #[test]
    fn resolve_stream_rejects_invalid_ids_insecure_urls_and_missing_streams() {
        let http = FakeHttp::new();
        let provider = test_provider(http.clone());
        for track_id in [
            "",
            "   ",
            "abc",
            "soundcloud:tracks:",
            "soundcloud:tracks:abc",
            "soundcloud:users:1",
            "../tracks/1",
            "soundcloud:tracks:1/streams",
        ] {
            let error = provider
                .resolve_stream("token", track_id)
                .expect_err("invalid track id must fail");
            assert!(
                matches!(error, MediaError::InvalidSourceId(_)),
                "track_id {track_id:?}: {error:?}"
            );
        }
        for token in ["", "bad token", "line\nbreak"] {
            let error = provider
                .resolve_stream(token, "42")
                .expect_err("invalid token must fail");
            assert!(matches!(error, MediaError::InvalidConfig(_)));
        }
        assert!(http.calls().is_empty());

        let http = FakeHttp::new().with_ok(
            200,
            r#"{"hls_aac_160_url":"http://insecure.example/stream.m3u8"}"#,
        );
        let error = test_provider(http)
            .resolve_stream("token", "42")
            .expect_err("http stream URL must fail");
        assert!(matches!(error, MediaError::Parse(_)));

        let http = FakeHttp::new().with_ok(
            200,
            r#"{"http_mp3_128_url":"https://api.soundcloud.com/legacy.mp3"}"#,
        );
        let error = test_provider(http)
            .resolve_stream("token", "42")
            .expect_err("removed progressive field alone must fail");
        assert!(matches!(error, MediaError::Upstream(_)));

        let http = FakeHttp::new().with_ok(404, r#"{"code":404,"message":"404 - Not Found"}"#);
        let error = test_provider(http)
            .resolve_stream("token", "42")
            .expect_err("404 must fail");
        assert!(matches!(error, MediaError::Upstream(message) if message.contains("404")));

        for body in [
            "not json",
            "[]",
            r#"{"hls_aac_160_url":123}"#,
            r#"{"preview_mp3_128_url":123}"#,
        ] {
            let http = FakeHttp::new().with_ok(200, body);
            let error = test_provider(http)
                .resolve_stream("token", "42")
                .expect_err("malformed streams must fail");
            assert!(
                matches!(error, MediaError::Parse(_)),
                "body {body}: {error:?}"
            );
        }

        let http = FakeHttp::new().with_transport_error("timeout");
        let error = test_provider(http)
            .resolve_stream("token", "42")
            .expect_err("transport error must fail");
        assert!(matches!(error, MediaError::Transport(message) if message == "timeout"));
    }

    #[test]
    fn ureq_transport_rejects_unsupported_methods_without_network() {
        let http = UreqSoundCloudHttp::default();
        let request = SoundCloudHttpRequest {
            method: "DELETE".to_owned(),
            url: "https://api.soundcloud.com/tracks".to_owned(),
            headers: Vec::new(),
            body: None,
        };
        let error = http
            .send(request)
            .expect_err("unsupported method must fail");
        assert!(matches!(error, MediaError::Transport(_)));
    }
}
