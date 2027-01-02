//! Axum router, HTTP handlers and the WebSocket session loop.

use axum::body::{Body, Bytes};
use axum::extract::rejection::JsonRejection;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Extension, Path as AxumPath, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use party_core::events::{DomainEvent, DomainEventKind, EventBus};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use crate::GUEST_PROTOCOL_VERSION;
use crate::GuestServerTimings;
use crate::actions::{ActionOutcome, ServerMessage, encode_server_message, handle_guest_message};
use crate::relay::{
    GuestRelayStatusRequest, GuestRelayStatusResponse, RelayJobResponse, RelayUploadChunkMeta,
    RelayUploadError, validate_lanes,
};
use crate::search::{
    ERROR_CODE_CURSOR_EXPIRED, ERROR_CODE_INVALID_ARTIST, ERROR_CODE_INVALID_QUALITY_BATCH,
    GuestQualityRequest, GuestQualityResponse, GuestQualityResult, GuestSearchDurationFilter,
    GuestSearchItem, GuestSuggestion, SEARCH_RESULT_LIMIT, provider_error_code,
    sanitize_provider_error, sanitize_quality_result, sanitize_search_item, sanitize_suggestion,
    validate_artist_filter, validate_cursor, validate_music_url, validate_quality_batch,
    validate_query, validate_source_id,
};
use crate::session::{SessionId, hex_encode, session_id_from_headers};
use crate::state::{AppState, CLOSE_STALE_HEARTBEAT, collect_presence};

mod embedded_assets {
    include!(concat!(env!("OUT_DIR"), "/guest_assets.rs"));
}

/// Maximum accepted HTTP request body size for JSON/API requests (16 KiB).
pub(crate) const MAX_BODY_BYTES: usize = 16 * 1024;
/// Maximum accepted raw upload body for `/api/relay/upload` (one relay chunk).
pub(crate) const MAX_RELAY_UPLOAD_BYTES: usize = party_relay::MAX_CHUNK_SIZE as usize;
/// Maximum accepted WebSocket message and frame size (8 KiB).
pub(crate) const MAX_WS_MESSAGE_BYTES: usize = 8 * 1024;
/// How long a rapid repeated search/suggest request waits for the session's in-flight slot.
const SEARCH_GATE_WAIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Strict self-only Content Security Policy for the built Guest/Screen, API and error responses.
///
/// No inline script/style execution is allowed; all assets are same-origin generated files.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self' ws: wss: https://api.ipify.org https://api64.ipify.org https://api6.ipify.org https://ipv4.icanhazip.com https://ipv6.icanhazip.com https://ipv4.seeip.org https://ipv6.seeip.org; manifest-src 'self'; worker-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

#[derive(Debug, Serialize)]
struct OkResponse {
    ok: bool,
}

#[derive(Debug, Serialize)]
struct ErrorResponse {
    ok: bool,
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
}

#[derive(Debug, Serialize)]
struct MeResponse {
    participant: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SessionRequest {
    token: String,
}

#[derive(Debug, Deserialize)]
struct SearchRequest {
    query: String,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    artist: Option<String>,
}

#[derive(Debug, Serialize)]
struct SearchResponse {
    results: Vec<GuestSearchItem>,
    next_cursor: Option<String>,
    artist_filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_filter: Option<GuestSearchDurationFilter>,
}

#[derive(Debug, Deserialize)]
struct SuggestRequest {
    query: String,
}

#[derive(Debug, Serialize)]
struct SuggestResponse {
    suggestions: Vec<GuestSuggestion>,
}

#[derive(Debug, Deserialize)]
struct ResolveUrlRequest {
    url: String,
}

fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
    error_response_with_code(status, None, message)
}

fn error_response_with_code(
    status: StatusCode,
    code: Option<&str>,
    message: impl Into<String>,
) -> Response {
    (
        status,
        Json(ErrorResponse {
            ok: false,
            error: message.into(),
            code: code.map(str::to_owned),
        }),
    )
        .into_response()
}

fn provider_failure_response(message: &str, query: &str) -> Response {
    match provider_error_code(message) {
        Some(code) if code == ERROR_CODE_CURSOR_EXPIRED => error_response_with_code(
            StatusCode::CONFLICT,
            Some(ERROR_CODE_CURSOR_EXPIRED),
            "search results expired — please search again",
        ),
        Some(code) if code == ERROR_CODE_INVALID_ARTIST => error_response_with_code(
            StatusCode::BAD_REQUEST,
            Some(ERROR_CODE_INVALID_ARTIST),
            "invalid artist filter",
        ),
        Some(code) if code == ERROR_CODE_INVALID_QUALITY_BATCH => error_response_with_code(
            StatusCode::BAD_REQUEST,
            Some(ERROR_CODE_INVALID_QUALITY_BATCH),
            "invalid quality request",
        ),
        _ => error_response(
            StatusCode::BAD_GATEWAY,
            sanitize_provider_error(message, query),
        ),
    }
}

fn unauthorized() -> Response {
    error_response(StatusCode::UNAUTHORIZED, "unauthorized")
}

/// Builds the complete guest application router.
pub(crate) fn build_router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/api/state", get(api_state))
        .route("/api/sync", get(api_sync))
        .route("/api/me", get(api_me))
        .route("/api/playback", get(api_playback))
        .route("/api/waveform", get(api_waveform))
        .route("/api/lyrics/current", get(api_lyrics_current))
        .route("/api/presence", get(api_presence))
        .route("/api/invite", get(api_invite))
        .route("/api/qr", get(api_qr))
        .route("/api/search", post(api_search))
        .route("/api/suggest", post(api_suggest))
        .route("/api/quality", post(api_quality))
        .route("/api/relay/status", post(api_relay_status))
        .route("/api/relay/job", get(api_relay_job))
        .route("/api/resolve-url", post(api_resolve_url))
        .route("/ws", get(ws_handler))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_session,
        ))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES));

    let relay_upload = Router::new()
        .route("/api/relay/upload", post(api_relay_upload))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_session,
        ))
        .layer(DefaultBodyLimit::max(MAX_RELAY_UPLOAD_BYTES));

    let public = Router::new()
        .route("/", get(serve_embedded))
        .route("/join", get(serve_embedded))
        .route("/screen", get(serve_embedded))
        .route("/assets/{*path}", get(serve_embedded))
        .route("/manifest.webmanifest", get(serve_embedded))
        .route("/screen.webmanifest", get(serve_embedded))
        .route("/sw.js", get(serve_embedded))
        .route("/icons/{*path}", get(serve_embedded))
        .route("/api/thumbnail/{provider}/{source_id}", get(api_thumbnail))
        .route("/api/session", post(create_session))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES));

    Router::new()
        .merge(public)
        .merge(protected)
        .merge(relay_upload)
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Adds defence-in-depth headers to every response (page, API and errors alike).
///
/// Static handlers set their own content type, ETag and cache policy; the middleware keeps
/// those values and defaults API/error responses to `no-store`. Thumbnail responses are
/// intentionally embeddable cross-origin so the Tauri Master WebView (`tauri://localhost`) can
/// display artwork served by the loopback guest server; other responses keep the restrictive
/// same-origin policy.
async fn security_headers(request: Request, next: Next) -> Response {
    let thumbnail_route = request.uri().path().starts_with("/api/thumbnail/");
    let mut response = next.run(request).await;
    let status = response.status();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if !headers.contains_key(header::CACHE_CONTROL) {
        let cache_control = if thumbnail_route
            && (status == StatusCode::OK || status == StatusCode::NOT_MODIFIED)
        {
            "public, max-age=86400"
        } else {
            "no-store"
        };
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(cache_control),
        );
    }
    headers.insert(
        header::HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static(if thumbnail_route {
            "cross-origin"
        } else {
            "same-origin"
        }),
    );
    response
}

/// Rejects requests without a valid guest session cookie with `401` and a JSON error body.
async fn require_session(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(raw_cookie) = session_id_from_headers(request.headers()) else {
        return unauthorized();
    };
    let Some(session_id) = state.sessions.validate_cookie(&raw_cookie) else {
        return unauthorized();
    };
    // Authenticated HTTP activity intentionally never grants or refreshes presence.
    request.extensions_mut().insert(SessionId(session_id));
    next.run(request).await
}

fn etag_matches(if_none_match: &HeaderValue, current_etag: &str) -> bool {
    let Ok(value) = if_none_match.to_str() else {
        return false;
    };
    let current_trimmed = current_etag.trim().trim_matches('"');
    value.split(',').any(|candidate| {
        let candidate = candidate.trim();
        if candidate == "*" {
            return true;
        }
        let candidate = candidate.strip_prefix("W/").unwrap_or(candidate).trim();
        candidate == current_etag || candidate.trim_matches('"') == current_trimmed
    })
}

fn if_none_match_matches(headers: &HeaderMap, current_etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .any(|value| etag_matches(value, current_etag))
}

/// Serves one exact embedded Guest/Screen build asset, supporting strong ETags and `304`.
async fn serve_embedded(request: Request) -> Response {
    let path = request.uri().path();
    let Some(asset) = embedded_assets::lookup(path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if if_none_match_matches(request.headers(), asset.etag) {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        let headers = response.headers_mut();
        headers.insert(header::ETAG, HeaderValue::from_static(asset.etag));
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(asset.cache_control),
        );
        return response;
    }
    let mut response = Response::new(Body::from(asset.bytes));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(asset.content_type),
    );
    headers.insert(header::ETAG, HeaderValue::from_static(asset.etag));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(asset.cache_control),
    );
    response
}

/// Exchanges a valid invite token for an `HttpOnly` session cookie.
async fn create_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<SessionRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(payload) => payload,
        Err(rejection) => {
            let status = rejection.status();
            let message = if status == StatusCode::PAYLOAD_TOO_LARGE {
                "request body too large"
            } else {
                "invalid request body"
            };
            return error_response(status, message);
        }
    };

    if !state.sessions.matches_invite(&request.token) {
        return error_response(StatusCode::UNAUTHORIZED, "invalid invite token");
    }

    // Reopening an invite link (or re-exchanging a token) in a browser that already has a valid
    // signed session cookie must keep that session and its participant mapping instead of
    // overwriting the cookie with a fresh session. Reissue the same signed cookie to refresh
    // its persistent `Max-Age` for the party lifetime.
    if let Some(existing_cookie) = session_id_from_headers(&headers)
        && let Some(session_id) = state.sessions.validate_cookie(&existing_cookie)
    {
        return match HeaderValue::from_str(&state.sessions.cookie_value(&session_id)) {
            Ok(cookie) => {
                let mut response = (StatusCode::OK, Json(OkResponse { ok: true })).into_response();
                response.headers_mut().insert(header::SET_COOKIE, cookie);
                response
            }
            Err(_) => error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not refresh session",
            ),
        };
    }

    let session_id = match state.sessions.create() {
        Ok(Some(session_id)) => session_id,
        Ok(None) => {
            return error_response(StatusCode::SERVICE_UNAVAILABLE, "too many active sessions");
        }
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not create session",
            );
        }
    };

    let cookie = match HeaderValue::from_str(&state.sessions.cookie_value(&session_id)) {
        Ok(cookie) => cookie,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not create session",
            );
        }
    };

    let mut response = (StatusCode::OK, Json(OkResponse { ok: true })).into_response();
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    response
}

/// Returns the current party snapshot to an authenticated session.
async fn api_state(State(state): State<AppState>) -> Response {
    match state.snapshot() {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(message) => error_response(StatusCode::INTERNAL_SERVER_ERROR, message),
    }
}

/// Returns which participant the authenticated session belongs to, if any.
///
/// Guests use this to recover their identity after a reload or in a new tab even when
/// `sessionStorage` is unavailable; the server-side session mapping is authoritative.
async fn api_me(
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
) -> Response {
    let participant = state
        .sessions
        .participant(&session_id.0)
        .map(|participant| participant.as_str().to_owned());
    Json(MeResponse { participant }).into_response()
}

/// Returns the complete atomic state used by WebSocket `sync` and REST fallback.
async fn api_sync(State(state): State<AppState>) -> Response {
    match state.sync_view() {
        Ok(view) => Json(view).into_response(),
        Err(message) => error_response(StatusCode::INTERNAL_SERVER_ERROR, message),
    }
}

/// Returns the lightweight guest-safe playback state and position anchor (no waveform peaks).
async fn api_playback(State(state): State<AppState>) -> Response {
    match state.playback.lock() {
        Ok(guard) => Json(guard.clone()).into_response(),
        Err(_) => error_response(StatusCode::INTERNAL_SERVER_ERROR, "playback is unavailable"),
    }
}

/// Returns the cached waveform peaks for the current playback, if ready.
async fn api_waveform(State(state): State<AppState>) -> Response {
    Json(state.current_waveform().unwrap_or_default()).into_response()
}

/// Looks up lyrics for the currently playing track through the host-provided backend.
///
/// Only the server-side snapshot and playback view determine what is looked up; guest-supplied
/// provider/title query parameters are ignored.
async fn api_lyrics_current(State(state): State<AppState>) -> Response {
    let snapshot = match state.snapshot() {
        Ok(snapshot) => snapshot,
        Err(message) => return error_response(StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    let Some(current) = snapshot.current_playback else {
        return error_response(StatusCode::NOT_FOUND, "no track is currently playing");
    };
    let Some(lyrics) = state.lyrics.clone() else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "lyrics are not configured");
    };
    let duration_secs = state
        .playback
        .lock()
        .ok()
        .and_then(|view| view.duration_secs);
    let provider = current.provider;
    let source_id = current.source_id;
    let title = current.title;
    let outcome = tokio::task::spawn_blocking(move || {
        lyrics.lyrics(&provider, &source_id, &title, duration_secs)
    })
    .await;
    match outcome {
        Ok(Ok(Some(lyrics))) => Json(lyrics).into_response(),
        Ok(Ok(None)) => error_response(StatusCode::NOT_FOUND, "lyrics not found"),
        Ok(Err(_)) => error_response(StatusCode::BAD_GATEWAY, "lyrics unavailable"),
        Err(_) => error_response(StatusCode::BAD_GATEWAY, "lyrics provider failed"),
    }
}

/// Returns the lightweight presence list for all visible approved party members.
async fn api_presence(State(state): State<AppState>) -> Response {
    Json(collect_presence(&state.party, &state.presence)).into_response()
}

/// Returns the LAN/tunnel invite links and QR codes for the authenticated screen client.
async fn api_invite(State(state): State<AppState>) -> Response {
    Json(state.invite_view()).into_response()
}

/// Serves the LAN invite QR code as a same-origin SVG image.
async fn api_qr(State(state): State<AppState>) -> Response {
    let mut response = state.invite_view().lan_qr_svg.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("image/svg+xml"),
    );
    response
}

/// Runs a guest search query through the host-provided provider on a blocking worker thread.
async fn api_search(
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
    payload: Result<Json<SearchRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(payload) => payload,
        Err(rejection) => {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                return error_response(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
            }
            return error_response(StatusCode::BAD_REQUEST, "invalid request body");
        }
    };
    let query = match validate_query(&request.query) {
        Ok(query) => query,
        Err(message) => {
            return error_response_with_code(
                StatusCode::BAD_REQUEST,
                Some("invalid_query"),
                message,
            );
        }
    };
    let artist = match validate_artist_filter(request.artist.as_deref()) {
        Ok(artist) => artist,
        Err(message) => {
            return error_response_with_code(
                StatusCode::BAD_REQUEST,
                Some(ERROR_CODE_INVALID_ARTIST),
                message,
            );
        }
    };
    let cursor = match validate_cursor(request.cursor.as_deref()) {
        Ok(cursor) => cursor,
        Err(message) => {
            return error_response_with_code(
                StatusCode::BAD_REQUEST,
                Some("invalid_cursor"),
                message,
            );
        }
    };
    let Some(provider) = state.search.clone() else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "search is not configured");
    };
    let duration_filter = provider.duration_filter();
    let Some(_permit) = state
        .search_gate
        .acquire(&session_id.0, SEARCH_GATE_WAIT_TIMEOUT)
        .await
    else {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "search is busy right now — try again",
        );
    };
    let provider_query = query.clone();
    let provider_artist = artist.clone();
    let provider_cursor = cursor.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        provider.search_page_with_artist(
            &provider_query,
            provider_artist.as_deref(),
            provider_cursor.as_deref(),
            SEARCH_RESULT_LIMIT,
        )
    })
    .await;
    match outcome {
        Ok(Ok(mut page)) => {
            // Guards against a provider echoing the exact same cursor forever.
            if cursor.is_some() && page.next_cursor.as_deref() == cursor.as_deref() {
                page.next_cursor = None;
            }
            let results = page
                .results
                .into_iter()
                .take(SEARCH_RESULT_LIMIT)
                .filter_map(sanitize_search_item)
                .collect();
            Json(SearchResponse {
                results,
                next_cursor: page.next_cursor,
                artist_filter: artist,
                duration_filter,
            })
            .into_response()
        }
        Ok(Err(message)) => provider_failure_response(&message, &query),
        Err(_) => error_response(StatusCode::BAD_GATEWAY, "search provider failed"),
    }
}

/// Returns autocomplete suggestions for a partially typed query.
async fn api_suggest(
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
    payload: Result<Json<SuggestRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(payload) => payload,
        Err(rejection) => {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                return error_response(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
            }
            return error_response(StatusCode::BAD_REQUEST, "invalid request body");
        }
    };
    let query = match validate_query(&request.query) {
        Ok(query) => query,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let Some(provider) = state.search.clone() else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "search is not configured");
    };
    let Some(_permit) = state
        .search_gate
        .acquire(&session_id.0, SEARCH_GATE_WAIT_TIMEOUT)
        .await
    else {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "suggestions are busy right now — try again",
        );
    };
    let provider_query = query.clone();
    let outcome =
        tokio::task::spawn_blocking(move || provider.suggest_structured(&provider_query, 8)).await;
    match outcome {
        Ok(Ok(suggestions)) => {
            let suggestions = suggestions
                .into_iter()
                .filter_map(sanitize_suggestion)
                .take(8)
                .collect();
            Json(SuggestResponse { suggestions }).into_response()
        }
        Ok(Err(message)) => provider_failure_response(&message, &query),
        Err(_) => error_response(StatusCode::BAD_GATEWAY, "suggestion provider failed"),
    }
}

async fn api_resolve_url(
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
    payload: Result<Json<ResolveUrlRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(payload) => payload,
        Err(rejection) => {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                return error_response(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
            }
            return error_response(StatusCode::BAD_REQUEST, "invalid request body");
        }
    };
    let url = match validate_music_url(&request.url) {
        Ok(url) => url,
        Err(message) => {
            return error_response_with_code(StatusCode::BAD_REQUEST, Some("invalid_url"), message);
        }
    };
    let Some(provider) = state.search.clone() else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "search is not configured");
    };
    let Some(_permit) = state
        .search_gate
        .acquire(&session_id.0, SEARCH_GATE_WAIT_TIMEOUT)
        .await
    else {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "search is busy right now — try again",
        );
    };
    let provider_url = url.clone();
    let outcome = tokio::task::spawn_blocking(move || provider.resolve_url(&provider_url)).await;
    match outcome {
        Ok(Ok(Some(item))) => Json(SearchResponse {
            results: vec![item],
            next_cursor: None,
            artist_filter: None,
            duration_filter: None,
        })
        .into_response(),
        Ok(Ok(None)) => error_response_with_code(
            StatusCode::NOT_FOUND,
            Some("url_unavailable"),
            "No track was found for this link",
        ),
        Ok(Err(message)) => provider_failure_response(&message, &url),
        Err(_) => error_response(StatusCode::BAD_GATEWAY, "URL resolution provider failed"),
    }
}

/// Resolves structured quality metadata for a validated batch of at most 20 guest items.
async fn api_quality(
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
    payload: Result<Json<GuestQualityRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(payload) => payload,
        Err(rejection) => {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                return error_response(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
            }
            return error_response_with_code(
                StatusCode::BAD_REQUEST,
                Some(ERROR_CODE_INVALID_QUALITY_BATCH),
                "invalid request body",
            );
        }
    };
    let items = match validate_quality_batch(&request.items) {
        Ok(items) => items,
        Err(message) => {
            return error_response_with_code(
                StatusCode::BAD_REQUEST,
                Some(ERROR_CODE_INVALID_QUALITY_BATCH),
                message,
            );
        }
    };
    let Some(provider) = state.search.clone() else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "quality is not configured");
    };
    let Some(_permit) = state
        .quality_gate
        .acquire(&session_id.0, SEARCH_GATE_WAIT_TIMEOUT)
        .await
    else {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "quality is busy right now — try again",
        );
    };
    let batch = items.clone();
    let outcome = tokio::task::spawn_blocking(move || provider.quality_batch(&batch)).await;
    match outcome {
        Ok(Ok(results)) => {
            let mut lookup: HashMap<(String, String), GuestQualityResult> = HashMap::new();
            for result in results {
                let provider_key = result.provider.trim().to_ascii_lowercase();
                let source_key = result.source_id.trim().to_owned();
                lookup.insert((provider_key, source_key), result);
            }
            let resolved = items
                .iter()
                .map(|item| {
                    let key = (item.provider.clone(), item.source_id.clone());
                    let result = lookup.get(&key).cloned();
                    sanitize_quality_result(item, result)
                })
                .collect();
            Json(GuestQualityResponse { results: resolved }).into_response()
        }
        Ok(Err(message)) => provider_failure_response(&message, ""),
        Err(_) => error_response(StatusCode::BAD_GATEWAY, "quality provider failed"),
    }
}

/// Receives validated per-family relay lane reports (hashes only) from an authenticated guest.
///
/// Request bodies, hashes and raw values are never logged or echoed. When relay is disabled or
/// no provider is configured the shape is still validated and an empty prompt list is returned.
async fn api_relay_status(
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
    payload: Result<Json<GuestRelayStatusRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(payload) => payload,
        Err(rejection) => {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                return error_response(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
            }
            return error_response(StatusCode::BAD_REQUEST, "invalid request body");
        }
    };
    if let Err(message) = validate_lanes(&request.lanes) {
        return error_response(StatusCode::BAD_REQUEST, message);
    }
    let config = state.relay_config();
    let Some(provider) = state.relay.clone() else {
        return Json(GuestRelayStatusResponse {
            prompt_families: Vec::new(),
        })
        .into_response();
    };
    if !config.enabled {
        return Json(GuestRelayStatusResponse {
            prompt_families: Vec::new(),
        })
        .into_response();
    }
    let Some(participant) = state.sessions.participant(&session_id.0) else {
        return unauthorized();
    };
    let prompt_families = provider.report_status(participant.as_str(), &request.lanes);
    Json(GuestRelayStatusResponse { prompt_families }).into_response()
}

/// Returns a pending signed relay job for the authenticated participant, if any.
///
/// Jobs are only offered while the host has enabled relay support; provider details are never
/// logged here and the response contains only the signed job envelope.
async fn api_relay_job(
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
) -> Response {
    let config = state.relay_config();
    if !config.enabled {
        return Json(RelayJobResponse { job: None }).into_response();
    }
    let Some(provider) = state.relay.clone() else {
        return Json(RelayJobResponse { job: None }).into_response();
    };
    let Some(participant) = state.sessions.participant(&session_id.0) else {
        return unauthorized();
    };
    let job = provider.next_job(participant.as_str());
    Json(RelayJobResponse { job }).into_response()
}

fn relay_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn relay_upload_error_response(error: RelayUploadError) -> Response {
    match error {
        RelayUploadError::Disabled => error_response_with_code(
            StatusCode::FORBIDDEN,
            Some("relay_disabled"),
            "relay is disabled",
        ),
        RelayUploadError::Unsupported => error_response_with_code(
            StatusCode::SERVICE_UNAVAILABLE,
            Some("relay_unavailable"),
            "relay uploads are unavailable",
        ),
        RelayUploadError::JobNotFound => error_response_with_code(
            StatusCode::NOT_FOUND,
            Some("relay_job_not_found"),
            "relay job not found",
        ),
        RelayUploadError::InvalidToken => error_response_with_code(
            StatusCode::FORBIDDEN,
            Some("invalid_relay_token"),
            "invalid relay job token",
        ),
        RelayUploadError::InvalidJob => error_response_with_code(
            StatusCode::BAD_REQUEST,
            Some("invalid_relay_job"),
            "invalid relay job",
        ),
        RelayUploadError::InvalidChunk(message) => error_response_with_code(
            StatusCode::BAD_REQUEST,
            Some("invalid_relay_chunk"),
            message,
        ),
        RelayUploadError::Conflict(message) => {
            error_response_with_code(StatusCode::CONFLICT, Some("relay_chunk_conflict"), message)
        }
        RelayUploadError::TooLarge => error_response_with_code(
            StatusCode::PAYLOAD_TOO_LARGE,
            Some("relay_chunk_too_large"),
            "relay chunk is too large",
        ),
        RelayUploadError::QuotaExceeded => error_response_with_code(
            StatusCode::TOO_MANY_REQUESTS,
            Some("relay_quota_exceeded"),
            "relay quota exceeded",
        ),
        RelayUploadError::Internal => {
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "relay upload failed")
        }
    }
}

/// Accepts one authenticated raw chunk upload for a signed relay job.
///
/// The body is a bounded binary chunk; all job/offset/sequence/replay/size checks are delegated
/// to the host provider, which owns the transient job registry and `.part` reassembly state.
async fn api_relay_upload(
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let config = state.relay_config();
    if !config.enabled {
        return relay_upload_error_response(RelayUploadError::Disabled);
    }
    let Some(provider) = state.relay.clone() else {
        return relay_upload_error_response(RelayUploadError::Unsupported);
    };
    let Some(participant) = state.sessions.participant(&session_id.0) else {
        return unauthorized();
    };
    let Some(job_id) = relay_header(&headers, "x-relay-job-id") else {
        return error_response(StatusCode::BAD_REQUEST, "missing relay job id");
    };
    let Some(relay_device_id) = relay_header(&headers, "x-relay-device-id") else {
        return error_response(StatusCode::BAD_REQUEST, "missing relay device id");
    };
    let Some(token) = relay_header(&headers, "x-relay-token") else {
        return error_response(StatusCode::BAD_REQUEST, "missing relay token");
    };
    let Some(sequence_raw) = relay_header(&headers, "x-relay-sequence") else {
        return error_response(StatusCode::BAD_REQUEST, "missing relay sequence");
    };
    let Some(offset_raw) = relay_header(&headers, "x-relay-offset") else {
        return error_response(StatusCode::BAD_REQUEST, "missing relay offset");
    };
    if job_id.len() > 128
        || relay_device_id.len() > 128
        || token.len() != 64
        || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return error_response(StatusCode::BAD_REQUEST, "invalid relay upload metadata");
    }
    let Ok(sequence) = sequence_raw.parse::<u32>() else {
        return error_response(StatusCode::BAD_REQUEST, "invalid relay sequence");
    };
    let Ok(offset) = offset_raw.parse::<u64>() else {
        return error_response(StatusCode::BAD_REQUEST, "invalid relay offset");
    };
    let total_size = match relay_header(&headers, "x-relay-total-size") {
        Some(raw) => match raw.parse::<u64>() {
            Ok(value) if value > 0 => Some(value),
            _ => return error_response(StatusCode::BAD_REQUEST, "invalid relay total size"),
        },
        None => None,
    };
    if body.is_empty() {
        return error_response(StatusCode::BAD_REQUEST, "empty relay chunk");
    }
    let meta = RelayUploadChunkMeta {
        job_id: job_id.to_owned(),
        relay_device_id: relay_device_id.to_owned(),
        token: token.to_ascii_lowercase(),
        sequence,
        offset,
        total_size,
    };
    match provider.upload_chunk(participant.as_str(), &meta, body.as_ref()) {
        Ok(ack) => Json(ack).into_response(),
        Err(error) => relay_upload_error_response(error),
    }
}

/// Proxies and caches a provider thumbnail against an allowlisted media host.
async fn api_thumbnail(
    AxumPath((provider, source_id)): AxumPath<(String, String)>,
    request_headers: HeaderMap,
    State(state): State<AppState>,
) -> Response {
    let provider = provider.trim().to_ascii_lowercase();
    if provider != "youtube" && provider != "soundcloud" {
        return error_response(StatusCode::BAD_REQUEST, "unsupported thumbnail provider");
    }
    let source_id = match validate_source_id(&source_id) {
        Ok(source_id) => source_id.to_owned(),
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let Some(thumbnails) = state.thumbnails.clone() else {
        return error_response(StatusCode::NOT_FOUND, "thumbnail not found");
    };
    let lookup_provider = provider.clone();
    let outcome =
        tokio::task::spawn_blocking(move || thumbnails.thumbnail(&lookup_provider, &source_id))
            .await;
    match outcome {
        Ok(Ok(Some(thumbnail))) => {
            let Ok(content_type) = HeaderValue::from_str(&thumbnail.content_type) else {
                return error_response(StatusCode::BAD_GATEWAY, "invalid thumbnail type");
            };
            let digest = Sha256::digest(thumbnail.bytes.as_slice());
            let etag = format!("\"{}\"", hex_encode(&digest));
            let Ok(etag_header) = HeaderValue::from_str(&etag) else {
                return error_response(StatusCode::BAD_GATEWAY, "invalid thumbnail etag");
            };
            if if_none_match_matches(&request_headers, &etag) {
                let mut response = StatusCode::NOT_MODIFIED.into_response();
                let headers = response.headers_mut();
                headers.insert(header::ETAG, etag_header);
                headers.insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=86400"),
                );
                return response;
            }
            let mut response = thumbnail.bytes.into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, content_type);
            headers.insert(header::ETAG, etag_header);
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=86400"),
            );
            response
        }
        Ok(Ok(None)) => error_response(StatusCode::NOT_FOUND, "thumbnail not found"),
        Ok(Err(_)) => error_response(StatusCode::BAD_GATEWAY, "thumbnail unavailable"),
        Err(_) => error_response(StatusCode::BAD_GATEWAY, "thumbnail provider failed"),
    }
}

#[derive(Debug, Deserialize, Default)]
struct WsQuery {
    #[serde(default)]
    screen: Option<String>,
}

fn ws_query_is_screen(query: &WsQuery) -> bool {
    matches!(
        query.screen.as_deref().map(str::trim),
        Some("1" | "true" | "yes")
    )
}

/// Upgrades an authenticated request to a WebSocket and starts its session loop.
async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
) -> Response {
    let is_screen = ws_query_is_screen(&query);
    ws.max_message_size(MAX_WS_MESSAGE_BYTES)
        .max_frame_size(MAX_WS_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_socket(socket, state, session_id, is_screen))
}

/// Tracks the presence registration of one live WebSocket connection.
struct WsPresence {
    state: AppState,
    connection_id: u64,
    session_id: SessionId,
    is_screen: bool,
    participant: Option<String>,
}

impl WsPresence {
    fn new(state: &AppState, connection_id: u64, session_id: SessionId, is_screen: bool) -> Self {
        if !is_screen {
            state.presence.connect(connection_id, Instant::now());
        }
        Self {
            state: state.clone(),
            connection_id,
            session_id,
            is_screen,
            participant: None,
        }
    }

    /// Synchronizes the tracked participant with the session (joining/leaving can change it).
    /// Returns `true` when the connection binding changed.
    fn sync(&mut self, now: Instant) -> bool {
        if self.is_screen {
            return false;
        }
        let current = self
            .state
            .sessions
            .participant(&self.session_id.0)
            .map(|participant| participant.as_str().to_owned());
        if self.participant == current {
            return false;
        }
        let changed =
            self.state
                .presence
                .bind_participant(self.connection_id, current.as_deref(), now);
        self.participant = current;
        changed
    }
}

impl Drop for WsPresence {
    fn drop(&mut self) {
        if !self.is_screen {
            let now = Instant::now();
            let went_offline = self.state.presence.disconnect(self.connection_id, now);
            if self.state.sync_party_reachability(now) {
                self.state.broadcast_current_snapshot();
            }
            if went_offline {
                self.state.broadcast_presence();
            }
        }
        self.state.connections.unregister(self.connection_id);
    }
}

async fn send_server_message(
    sink: &mut SplitSink<WebSocket, Message>,
    message: &ServerMessage,
) -> Result<(), ()> {
    let text = serde_json::to_string(message).map_err(|_| ())?;
    sink.send(Message::Text(text.into())).await.map_err(|_| ())
}

async fn send_encoded_message(
    sink: &mut SplitSink<WebSocket, Message>,
    encoded: Arc<String>,
) -> Result<(), ()> {
    sink.send(Message::Text((*encoded).clone().into()))
        .await
        .map_err(|_| ())
}

async fn send_close_frame(sink: &mut SplitSink<WebSocket, Message>, code: u16, reason: &str) {
    let _ = sink
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: Utf8Bytes::from(reason.to_owned()),
        })))
        .await;
}

async fn send_current_sync(
    sink: &mut SplitSink<WebSocket, Message>,
    state: &AppState,
) -> Result<(), ()> {
    match state.sync_view() {
        Ok(data) => {
            send_server_message(
                sink,
                &ServerMessage::Sync {
                    protocol: GUEST_PROTOCOL_VERSION,
                    data: Box::new(data),
                },
            )
            .await
        }
        Err(message) => {
            let _ = send_server_message(
                sink,
                &ServerMessage::Error {
                    message: message.to_owned(),
                },
            )
            .await;
            Err(())
        }
    }
}

async fn send_current_playback(
    sink: &mut SplitSink<WebSocket, Message>,
    state: &AppState,
) -> Result<(), ()> {
    let playback = state
        .playback
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();
    send_server_message(sink, &ServerMessage::Playback { data: playback }).await
}

async fn send_current_waveform(
    sink: &mut SplitSink<WebSocket, Message>,
    state: &AppState,
) -> Result<(), ()> {
    let waveform = state.current_waveform().unwrap_or_default();
    send_server_message(sink, &ServerMessage::Waveform { data: waveform }).await
}

async fn send_current_invite(
    sink: &mut SplitSink<WebSocket, Message>,
    state: &AppState,
) -> Result<(), ()> {
    send_server_message(
        sink,
        &ServerMessage::Invite {
            data: state.invite_view(),
        },
    )
    .await
}

async fn send_current_presence(
    sink: &mut SplitSink<WebSocket, Message>,
    state: &AppState,
) -> Result<(), ()> {
    let presence = collect_presence(&state.party, &state.presence);
    send_server_message(sink, &ServerMessage::Presence { data: presence }).await
}

/// Drains queued broadcast frames (latest wins) so a slow client receives the newest state
/// instead of replaying intermediate updates.
fn drain_latest(
    receiver: &mut broadcast::Receiver<Arc<String>>,
    mut latest: Arc<String>,
) -> Arc<String> {
    loop {
        match receiver.try_recv() {
            Ok(next) => latest = next,
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
            Err(
                tokio::sync::broadcast::error::TryRecvError::Empty
                | tokio::sync::broadcast::error::TryRecvError::Closed,
            ) => break,
        }
    }
    latest
}

/// Drives one guest or screen WebSocket connection: initial sync, incoming messages, real-time
/// broadcasts, native Ping/Pong heartbeats, stale-heartbeat closes and active close commands.
async fn handle_socket(socket: WebSocket, state: AppState, session_id: SessionId, is_screen: bool) {
    let (mut sink, mut stream) = socket.split();
    let (connection_id, mut control_rx) = state.connections.register(session_id.0.clone());
    let mut shutdown = state.shutdown.subscribe();
    let mut updates = state.updates.subscribe();
    let mut playback_updates = state.playback_updates.subscribe();
    let mut waveform_updates = state.waveform_updates.subscribe();
    let mut invite_updates = state.invite_updates.subscribe();
    let mut presence_updates = state.presence_updates.subscribe();
    let mut ws_presence = WsPresence::new(&state, connection_id, session_id.clone(), is_screen);
    let now = Instant::now();
    if ws_presence.sync(now) {
        state.broadcast_presence();
    }
    if state.sync_party_reachability(now) {
        state.broadcast_current_snapshot();
    }

    if send_current_sync(&mut sink, &state).await.is_err() {
        return;
    }

    let check_period = state
        .timings
        .housekeeping_tick
        .min(state.timings.ping_interval)
        .min(state.timings.stale_timeout / 3)
        .max(Duration::from_millis(1));
    let mut ticker = tokio::time::interval(check_period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_pong_at = Instant::now();
    let mut last_ping_at = Instant::now();

    loop {
        tokio::select! {
            biased;
            control = control_rx.recv() => {
                match control {
                    Some(close) => {
                        send_close_frame(&mut sink, close.code, &close.reason).await;
                    }
                    None => {
                        let _ = sink.send(Message::Close(None)).await;
                    }
                }
                break;
            }
            changed = shutdown.changed() => {
                let stopping = changed.is_err() || *shutdown.borrow();
                let _ = sink.send(Message::Close(None)).await;
                if stopping {
                    break;
                }
            }
            update = updates.recv() => {
                let delivered = match update {
                    Ok(encoded) => {
                        let encoded = drain_latest(&mut updates, encoded);
                        send_encoded_message(&mut sink, encoded).await
                    }
                    Err(RecvError::Lagged(_)) => send_current_sync(&mut sink, &state).await,
                    Err(RecvError::Closed) => break,
                };
                if delivered.is_err() {
                    break;
                }
                state.broadcast_presence();
            }
            playback = playback_updates.recv() => {
                let delivered = match playback {
                    Ok(encoded) => {
                        let encoded = drain_latest(&mut playback_updates, encoded);
                        send_encoded_message(&mut sink, encoded).await
                    }
                    Err(RecvError::Lagged(_)) => send_current_playback(&mut sink, &state).await,
                    Err(RecvError::Closed) => break,
                };
                if delivered.is_err() {
                    break;
                }
            }
            waveform = waveform_updates.recv() => {
                let delivered = match waveform {
                    Ok(encoded) => {
                        let encoded = drain_latest(&mut waveform_updates, encoded);
                        send_encoded_message(&mut sink, encoded).await
                    }
                    Err(RecvError::Lagged(_)) => send_current_waveform(&mut sink, &state).await,
                    Err(RecvError::Closed) => break,
                };
                if delivered.is_err() {
                    break;
                }
            }
            invite = invite_updates.recv() => {
                let delivered = match invite {
                    Ok(encoded) => {
                        let encoded = drain_latest(&mut invite_updates, encoded);
                        send_encoded_message(&mut sink, encoded).await
                    }
                    Err(RecvError::Lagged(_)) => send_current_invite(&mut sink, &state).await,
                    Err(RecvError::Closed) => break,
                };
                if delivered.is_err() {
                    break;
                }
            }
            presence = presence_updates.recv() => {
                let delivered = match presence {
                    Ok(encoded) => {
                        let encoded = drain_latest(&mut presence_updates, encoded);
                        send_encoded_message(&mut sink, encoded).await
                    }
                    Err(RecvError::Lagged(_)) => send_current_presence(&mut sink, &state).await,
                    Err(RecvError::Closed) => break,
                };
                if delivered.is_err() {
                    break;
                }
            }
            _ = ticker.tick() => {
                let now = Instant::now();
                if now.saturating_duration_since(last_pong_at) > state.timings.stale_timeout {
                    if state.sync_party_reachability(now) {
                        state.broadcast_current_snapshot();
                    }
                    send_close_frame(&mut sink, CLOSE_STALE_HEARTBEAT, "stale-heartbeat").await;
                    break;
                }
                if now.saturating_duration_since(last_ping_at) >= state.timings.ping_interval {
                    last_ping_at = now;
                    if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break;
                    }
                }
            }
            incoming = stream.next() => {
                let Some(incoming) = incoming else {
                    break;
                };
                let Ok(message) = incoming else {
                    break;
                };
                let now = Instant::now();
                match message {
                    Message::Text(text) => {
                        let outcome = handle_guest_message(&state, &session_id, text.as_str());
                        let changed = ws_presence.sync(now);
                        if changed {
                            state.broadcast_presence();
                        }
                        if state.sync_party_reachability(now) {
                            state.broadcast_current_snapshot();
                        }
                        match outcome {
                            ActionOutcome::Broadcast(snapshot) => {
                                let encoded = encode_server_message(&ServerMessage::Snapshot {
                                    data: snapshot,
                                });
                                if let Some(encoded) = encoded
                                    && state.updates.send(Arc::clone(&encoded)).is_err()
                                    && send_encoded_message(&mut sink, encoded).await.is_err()
                                {
                                    break;
                                }
                            }
                            ActionOutcome::BroadcastWithAck { snapshot, ack } => {
                                // The join has already mutated server state: broadcast the snapshot
                                // even if sending the direct acknowledgement fails.
                                let ack_sent = send_server_message(&mut sink, &ack).await.is_ok();
                                let encoded = encode_server_message(&ServerMessage::Snapshot {
                                    data: snapshot,
                                });
                                if let Some(encoded) = encoded
                                    && state.updates.send(Arc::clone(&encoded)).is_err()
                                    && ack_sent
                                    && send_encoded_message(&mut sink, encoded).await.is_err()
                                {
                                    break;
                                }
                                if !ack_sent {
                                    break;
                                }
                            }
                            ActionOutcome::Direct(snapshot) => {
                                let message = ServerMessage::Snapshot { data: snapshot };
                                if send_server_message(&mut sink, &message).await.is_err() {
                                    break;
                                }
                            }
                            ActionOutcome::Error(message) => {
                                let message = ServerMessage::Error { message };
                                if send_server_message(&mut sink, &message).await.is_err() {
                                    break;
                                }
                            }
                            ActionOutcome::Close {
                                snapshot,
                                code,
                                reason,
                            } => {
                                if let Some(snapshot) = snapshot {
                                    let encoded = encode_server_message(&ServerMessage::Snapshot {
                                        data: snapshot,
                                    });
                                    if let Some(encoded) = encoded {
                                        let _ = state.updates.send(encoded);
                                    }
                                }
                                send_close_frame(&mut sink, code, reason).await;
                                break;
                            }
                        }
                    }
                    Message::Binary(_) => {
                        let message = ServerMessage::Error {
                            message: "binary messages are not supported".to_owned(),
                        };
                        if send_server_message(&mut sink, &message).await.is_err() {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    Message::Pong(_) => {
                        last_pong_at = now;
                        if !is_screen {
                            state.presence.pong(connection_id, now);
                            if state.sync_party_reachability(now) {
                                state.broadcast_current_snapshot();
                            }
                        }
                    }
                    Message::Ping(_) => {
                        // Client Ping frames do not refresh heartbeat liveness.
                    }
                }
            }
        }
    }
}

fn unix_millis_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn party_names_and_bus(
    party: &crate::state::SharedParty,
) -> (HashMap<String, String>, Option<Arc<EventBus>>) {
    let guard = match party.lock() {
        Ok(guard) => guard,
        Err(_) => return (HashMap::new(), None),
    };
    let snapshot = guard.snapshot();
    let event_bus = guard.event_bus();
    let mut names = HashMap::new();
    for member in snapshot.members {
        names.insert(member.participant.as_str().to_owned(), member.display_name);
    }
    for pending in snapshot.pending_joins {
        names
            .entry(pending.participant.as_str().to_owned())
            .or_insert(pending.display_name);
    }
    (names, Some(event_bus))
}

fn publish_offline_events(state: &AppState, participants: &[String]) {
    let (names, event_bus) = party_names_and_bus(&state.party);
    let Some(event_bus) = event_bus else {
        return;
    };
    let timestamp_secs = unix_millis_now();
    for participant in participants {
        let Some(display_name) = names.get(participant) else {
            continue;
        };
        let event = DomainEvent::new(timestamp_secs, DomainEventKind::GuestOffline)
            .with_actor(participant.clone(), Some(display_name.clone()));
        event_bus.publish(event);
    }
}

fn housekeeping_tick(state: &AppState) {
    state.reconcile_removed_participants();
    let now = Instant::now();
    if state.sync_party_reachability(now) {
        state.broadcast_current_snapshot();
    }
    let due = state.presence.take_due_offline_notifications(now);
    if !due.is_empty() {
        publish_offline_events(state, &due);
    }
    state.broadcast_presence();
}

/// Periodic server-runtime housekeeping: reconcile memberships, publish stable offline events
/// and coalesce visible presence broadcasts. Offline guests are never auto-removed; their
/// session cookie and pending queue entries stay available until the party stops or the host
/// removes them explicitly.
pub(crate) async fn housekeeping_loop(
    state: AppState,
    timings: GuestServerTimings,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) {
    let period = timings
        .housekeeping_tick
        .min(timings.offline_debounce / 2)
        .min(timings.offline_grace / 2)
        .max(Duration::from_millis(1));
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = ticker.tick() => {
                if *shutdown_rx.borrow() {
                    break;
                }
                housekeeping_tick(&state);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_security_policy_is_strict_and_self_only() {
        let expected = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self' ws: wss: https://api.ipify.org https://api64.ipify.org https://api6.ipify.org https://ipv4.icanhazip.com https://ipv6.icanhazip.com https://ipv4.seeip.org https://ipv6.seeip.org; manifest-src 'self'; worker-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";
        assert_eq!(CONTENT_SECURITY_POLICY, expected);
        assert!(!CONTENT_SECURITY_POLICY.contains("unsafe-inline"));
        assert!(!CONTENT_SECURITY_POLICY.contains("unsafe-eval"));
        let connect_src = CONTENT_SECURITY_POLICY
            .split(';')
            .map(str::trim)
            .find_map(|directive| directive.strip_prefix("connect-src "))
            .expect("connect-src directive");
        let connect_sources: Vec<&str> = connect_src.split_whitespace().collect();
        assert_eq!(
            connect_sources,
            vec![
                "'self'",
                "ws:",
                "wss:",
                "https://api.ipify.org",
                "https://api64.ipify.org",
                "https://api6.ipify.org",
                "https://ipv4.icanhazip.com",
                "https://ipv6.icanhazip.com",
                "https://ipv4.seeip.org",
                "https://ipv6.seeip.org",
            ]
        );
        assert!(!connect_sources.contains(&"http:"));
        assert!(!connect_sources.contains(&"https:"));
        for directive in [
            "default-src 'none'",
            "script-src 'self'",
            "style-src 'self'",
            "img-src 'self' data: blob:",
            "font-src 'self'",
            "connect-src 'self' ws: wss: https://api.ipify.org https://api64.ipify.org https://api6.ipify.org https://ipv4.icanhazip.com https://ipv6.icanhazip.com https://ipv4.seeip.org https://ipv6.seeip.org",
            "manifest-src 'self'",
            "worker-src 'self'",
            "object-src 'none'",
            "base-uri 'self'",
            "form-action 'self'",
            "frame-ancestors 'none'",
        ] {
            assert!(
                CONTENT_SECURITY_POLICY.contains(directive),
                "missing directive: {directive}"
            );
        }
    }

    #[test]
    fn etag_matching_handles_strong_weak_lists_and_star() {
        let etag = "\"abc123\"";
        assert!(etag_matches(&HeaderValue::from_static("\"abc123\""), etag));
        assert!(etag_matches(
            &HeaderValue::from_static("W/\"abc123\""),
            etag
        ));
        assert!(etag_matches(
            &HeaderValue::from_static("\"other\", \"abc123\""),
            etag
        ));
        assert!(etag_matches(&HeaderValue::from_static("*"), etag));
        assert!(!etag_matches(&HeaderValue::from_static("\"other\""), etag));
    }

    #[test]
    fn embedded_lookup_serves_exact_routes_and_rejects_traversal() {
        assert!(embedded_assets::lookup("/").is_some());
        assert!(embedded_assets::lookup("/join").is_some());
        assert!(embedded_assets::lookup("/screen").is_some());
        assert!(embedded_assets::lookup("/manifest.webmanifest").is_some());
        assert!(embedded_assets::lookup("/screen.webmanifest").is_some());
        assert!(embedded_assets::lookup("/sw.js").is_some());
        assert!(embedded_assets::lookup("/index.html").is_none());
        assert!(embedded_assets::lookup("/assets/../index.html").is_none());
        assert!(embedded_assets::lookup("/assets/%2e%2e/index.html").is_none());
        assert!(embedded_assets::lookup("/icons/../sw.js").is_none());
        assert!(embedded_assets::lookup("/unknown").is_none());
        assert!(!embedded_assets::BUILD_ID.is_empty());
        assert!(!embedded_assets::VERSION.is_empty());
    }
}
