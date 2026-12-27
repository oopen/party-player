//! Axum router, HTTP handlers and the WebSocket session loop.

use axum::extract::rejection::JsonRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Extension, Path as AxumPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

use crate::actions::{ActionOutcome, ServerMessage, handle_guest_message};
use crate::search::{
    GuestSearchDurationFilter, GuestSearchItem, SEARCH_RESULT_LIMIT, sanitize_provider_error,
    validate_query, validate_source_id,
};
use crate::session::{SessionId, session_cookie_value, session_id_from_headers};
use crate::state::{AppState, collect_presence};

/// Embedded self-contained guest page (HTML + CSS + JavaScript, no external assets).
const GUEST_PAGE: &str = include_str!("guest/index.html");
/// Embedded self-contained read-only TV/party screen page.
const SCREEN_PAGE: &str = include_str!("guest/screen.html");

/// Maximum accepted HTTP request body size (16 KiB).
pub(crate) const MAX_BODY_BYTES: usize = 16 * 1024;
/// Maximum accepted WebSocket message and frame size (8 KiB).
pub(crate) const MAX_WS_MESSAGE_BYTES: usize = 8 * 1024;

/// Self-only Content Security Policy for the embedded guest page.
///
/// Inline script and style are required because the page is a single self-contained document;
/// network access is restricted to the same origin (`'self'` covers `fetch` and WebSocket).
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'unsafe-inline'; \
style-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; \
form-action 'none'; frame-ancestors 'none'";

#[derive(Debug, Serialize)]
struct OkResponse {
    ok: bool,
}

#[derive(Debug, Serialize)]
struct ErrorResponse {
    ok: bool,
    error: String,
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
}

#[derive(Debug, Serialize)]
struct SearchResponse {
    results: Vec<GuestSearchItem>,
    next_cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_filter: Option<GuestSearchDurationFilter>,
}

#[derive(Debug, Deserialize)]
struct SuggestRequest {
    query: String,
}

#[derive(Debug, Serialize)]
struct SuggestResponse {
    suggestions: Vec<String>,
}

fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorResponse {
            ok: false,
            error: message.into(),
        }),
    )
        .into_response()
}

fn unauthorized() -> Response {
    error_response(StatusCode::UNAUTHORIZED, "unauthorized")
}

/// Builds the complete guest application router.
pub(crate) fn build_router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/api/state", get(api_state))
        .route("/api/me", get(api_me))
        .route("/api/playback", get(api_playback))
        .route("/api/lyrics/current", get(api_lyrics_current))
        .route("/api/presence", get(api_presence))
        .route("/api/invite", get(api_invite))
        .route("/api/qr", get(api_qr))
        .route("/api/search", post(api_search))
        .route("/api/suggest", post(api_suggest))
        .route("/ws", get(ws_handler))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_session,
        ));

    Router::new()
        .route("/", get(guest_page))
        .route("/join", get(guest_page))
        .route("/screen", get(screen_page))
        .route("/api/thumbnail/{provider}/{source_id}", get(api_thumbnail))
        .route("/api/session", post(create_session))
        .merge(protected)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Adds defence-in-depth headers to every response (page, API and errors alike).
///
/// Thumbnail responses are intentionally embeddable cross-origin so the Tauri Master WebView
/// (`tauri://localhost`) can display artwork served by the loopback guest server; other
/// responses keep the restrictive same-origin policy.
async fn security_headers(request: Request, next: Next) -> Response {
    let thumbnail_route = request.uri().path().starts_with("/api/thumbnail/");
    let mut response = next.run(request).await;
    let cache_control = if thumbnail_route && response.status() == StatusCode::OK {
        // Thumbnail URLs are immutable for a given provider/source id; caching them avoids
        // re-downloading artwork on every WebSocket-driven list update.
        HeaderValue::from_static("public, max-age=86400")
    } else {
        HeaderValue::from_static("no-store")
    };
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
    headers.insert(header::CACHE_CONTROL, cache_control);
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
    let Some(session_id) = session_id_from_headers(request.headers()) else {
        return unauthorized();
    };
    if !state.sessions.exists(&session_id) {
        return unauthorized();
    }
    // Any authenticated HTTP activity counts as presence for the session's participant.
    if let Some(participant) = state.sessions.participant(&session_id) {
        state.presence.touch(participant.as_str());
    }
    request.extensions_mut().insert(SessionId(session_id));
    next.run(request).await
}

/// Serves the embedded guest page at `/` and `/join`.
async fn guest_page() -> Html<&'static str> {
    Html(GUEST_PAGE)
}

/// Serves the embedded read-only TV/party screen page at `/screen`.
async fn screen_page() -> Html<&'static str> {
    Html(SCREEN_PAGE)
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

    if !state.invite_token.matches(&request.token) {
        return error_response(StatusCode::UNAUTHORIZED, "invalid invite token");
    }

    // Reopening an invite link (or re-exchanging a token) in a browser that already has a valid
    // session cookie must keep that session and its participant mapping instead of overwriting
    // the cookie with a fresh session.
    if let Some(existing_session) = session_id_from_headers(&headers)
        && state.sessions.exists(&existing_session)
    {
        if let Some(participant) = state.sessions.participant(&existing_session) {
            state.presence.touch(participant.as_str());
        }
        return (StatusCode::OK, Json(OkResponse { ok: true })).into_response();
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

    let cookie = match HeaderValue::from_str(&session_cookie_value(&session_id)) {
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

/// Returns the guest-safe playback view (progress, duration, preparing state, waveform peaks).
async fn api_playback(State(state): State<AppState>) -> Response {
    match state.playback.lock() {
        Ok(guard) => Json(guard.clone()).into_response(),
        Err(_) => error_response(StatusCode::INTERNAL_SERVER_ERROR, "playback is unavailable"),
    }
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
    let mut response = state.qr_svg.as_ref().to_owned().into_response();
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
        Err(message) => return error_response(StatusCode::BAD_REQUEST, message),
    };
    let cursor = match request.cursor.as_deref().map(str::trim) {
        Some("") | None => None,
        Some(cursor) => {
            if cursor.len() > 1024 || cursor.chars().any(char::is_control) {
                return error_response(StatusCode::BAD_REQUEST, "invalid search cursor");
            }
            Some(cursor.to_owned())
        }
    };
    let Some(provider) = state.search.clone() else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "search is not configured");
    };
    let duration_filter = provider.duration_filter();
    let Some(_permit) = state.search_gate.try_acquire(&session_id.0) else {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "a search is already in progress",
        );
    };
    let provider_query = query.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        provider.search_page(&provider_query, cursor.as_deref(), SEARCH_RESULT_LIMIT)
    })
    .await;
    match outcome {
        Ok(Ok(mut page)) => {
            page.results.truncate(SEARCH_RESULT_LIMIT);
            Json(SearchResponse {
                results: page.results,
                next_cursor: page.next_cursor,
                duration_filter,
            })
            .into_response()
        }
        Ok(Err(message)) => error_response(
            StatusCode::BAD_GATEWAY,
            sanitize_provider_error(&message, &query),
        ),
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
    let Some(_permit) = state.search_gate.try_acquire(&session_id.0) else {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "a request is already in progress",
        );
    };
    let provider_query = query.clone();
    let outcome =
        tokio::task::spawn_blocking(move || provider.suggestions(&provider_query, 8)).await;
    match outcome {
        Ok(Ok(mut suggestions)) => {
            suggestions.truncate(8);
            Json(SuggestResponse { suggestions }).into_response()
        }
        Ok(Err(message)) => error_response(
            StatusCode::BAD_GATEWAY,
            sanitize_provider_error(&message, &query),
        ),
        Err(_) => error_response(StatusCode::BAD_GATEWAY, "suggestion provider failed"),
    }
}

/// Proxies and caches a provider thumbnail against an allowlisted media host.
async fn api_thumbnail(
    AxumPath((provider, source_id)): AxumPath<(String, String)>,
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
            let mut response = thumbnail.bytes.into_response();
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, content_type);
            response
        }
        Ok(Ok(None)) => error_response(StatusCode::NOT_FOUND, "thumbnail not found"),
        Ok(Err(_)) => error_response(StatusCode::BAD_GATEWAY, "thumbnail unavailable"),
        Err(_) => error_response(StatusCode::BAD_GATEWAY, "thumbnail provider failed"),
    }
}

/// Upgrades an authenticated request to a WebSocket and starts its session loop.
async fn ws_handler(
    ws: WebSocketUpgrade,
    Extension(session_id): Extension<SessionId>,
    State(state): State<AppState>,
) -> Response {
    ws.max_message_size(MAX_WS_MESSAGE_BYTES)
        .max_frame_size(MAX_WS_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_socket(socket, state, session_id))
}

/// Tracks the presence registration of one live WebSocket connection.
struct WsPresence {
    state: AppState,
    participant: Option<String>,
}

impl WsPresence {
    fn new(state: &AppState) -> Self {
        Self {
            state: state.clone(),
            participant: None,
        }
    }

    /// Synchronizes the tracked participant with the session (joining sets it, re-joining after
    /// removal can change it) and refreshes `last_seen` on activity.
    fn sync(&mut self, session_id: &SessionId) {
        let current = self
            .state
            .sessions
            .participant(&session_id.0)
            .map(|participant| participant.as_str().to_owned());
        if self.participant != current {
            if let Some(previous) = &self.participant {
                self.state.presence.ws_disconnected(previous);
            }
            if let Some(next) = &current {
                self.state.presence.ws_connected(next);
            }
            self.participant = current;
            self.state.broadcast_presence();
        } else if let Some(participant) = &self.participant {
            self.state.presence.touch(participant);
        }
    }

    fn touch(&self) {
        if let Some(participant) = &self.participant {
            self.state.presence.touch(participant);
        }
    }
}

impl Drop for WsPresence {
    fn drop(&mut self) {
        if let Some(participant) = &self.participant {
            self.state.presence.ws_disconnected(participant);
            self.state.broadcast_presence();
        }
    }
}

async fn send_server_message(
    sink: &mut SplitSink<WebSocket, Message>,
    message: &ServerMessage,
) -> Result<(), ()> {
    let text = serde_json::to_string(message).map_err(|_| ())?;
    sink.send(Message::Text(text.into())).await.map_err(|_| ())
}

async fn send_current_snapshot(
    sink: &mut SplitSink<WebSocket, Message>,
    state: &AppState,
) -> Result<(), ()> {
    match state.snapshot() {
        Ok(snapshot) => {
            send_server_message(
                sink,
                &ServerMessage::Snapshot {
                    data: Box::new(snapshot),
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

const PRESENCE_TICK: Duration = Duration::from_secs(2);
const HEARTBEAT_TICKS: u32 = 10;
const HEARTBEAT_STALE: Duration = Duration::from_secs(70);

/// Drives one guest WebSocket connection: initial snapshot/playback/presence/invite, then a
/// `select!` over incoming guest messages and real-time broadcasts (snapshots, playback, presence,
/// invite) plus presence expiry ticks and connection heartbeats.
async fn handle_socket(socket: WebSocket, state: AppState, session_id: SessionId) {
    let (mut sink, mut stream) = socket.split();
    let mut shutdown = state.shutdown.subscribe();
    let mut updates = state.updates.subscribe();
    let mut playback_updates = state.playback_updates.subscribe();
    let mut invite_updates = state.invite_updates.subscribe();
    let mut presence_updates = state.presence_updates.subscribe();
    let mut ws_presence = WsPresence::new(&state);
    ws_presence.sync(&session_id);

    if send_current_snapshot(&mut sink, &state).await.is_err() {
        return;
    }
    if send_current_playback(&mut sink, &state).await.is_err() {
        return;
    }
    if send_current_presence(&mut sink, &state).await.is_err() {
        return;
    }
    if send_current_invite(&mut sink, &state).await.is_err() {
        return;
    }

    let mut ticker = tokio::time::interval(PRESENCE_TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut heartbeat_ticks = 0u32;
    let mut last_activity = std::time::Instant::now();

    loop {
        tokio::select! {
            biased;
            changed = shutdown.changed() => {
                let stopping = changed.is_err() || *shutdown.borrow();
                let _ = sink.send(Message::Close(None)).await;
                if stopping {
                    break;
                }
            }
            update = updates.recv() => {
                let delivered = match update {
                    Ok(snapshot) => {
                        let message = ServerMessage::Snapshot {
                            data: Box::new(snapshot),
                        };
                        send_server_message(&mut sink, &message).await
                    }
                    Err(RecvError::Lagged(_)) => send_current_snapshot(&mut sink, &state).await,
                    Err(RecvError::Closed) => break,
                };
                if delivered.is_err() {
                    break;
                }
                state.broadcast_presence();
            }
            playback = playback_updates.recv() => {
                let delivered = match playback {
                    Ok(view) => {
                        send_server_message(&mut sink, &ServerMessage::Playback { data: view }).await
                    }
                    Err(RecvError::Lagged(_)) => send_current_playback(&mut sink, &state).await,
                    Err(RecvError::Closed) => break,
                };
                if delivered.is_err() {
                    break;
                }
            }
            invite = invite_updates.recv() => {
                let delivered = match invite {
                    Ok(view) => {
                        send_server_message(&mut sink, &ServerMessage::Invite { data: view }).await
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
                    Ok(list) => {
                        send_server_message(&mut sink, &ServerMessage::Presence { data: list }).await
                    }
                    Err(RecvError::Lagged(_)) => send_current_presence(&mut sink, &state).await,
                    Err(RecvError::Closed) => break,
                };
                if delivered.is_err() {
                    break;
                }
            }
            _ = ticker.tick() => {
                state.broadcast_presence();
                heartbeat_ticks = heartbeat_ticks.wrapping_add(1);
                if heartbeat_ticks >= HEARTBEAT_TICKS {
                    heartbeat_ticks = 0;
                    if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break;
                    }
                }
                if last_activity.elapsed() > HEARTBEAT_STALE {
                    break;
                }
            }
            incoming = stream.next() => {
                let Some(incoming) = incoming else {
                    break;
                };
                let Ok(message) = incoming else {
                    break;
                };
                last_activity = std::time::Instant::now();
                match message {
                    Message::Text(text) => {
                        ws_presence.touch();
                        let outcome = handle_guest_message(&state, &session_id, text.as_str());
                        // A join message may have attached a participant to the session.
                        ws_presence.sync(&session_id);
                        match outcome {
                            ActionOutcome::Broadcast(snapshot) => {
                                if let Err(tokio::sync::broadcast::error::SendError(snapshot)) =
                                    state.updates.send(*snapshot)
                                {
                                    // No receivers left (race with disconnect): reply directly.
                                    let message = ServerMessage::Snapshot {
                                        data: Box::new(snapshot),
                                    };
                                    if send_server_message(&mut sink, &message).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            ActionOutcome::BroadcastWithAck { snapshot, ack } => {
                                // The join has already mutated server state: broadcast the snapshot
                                // even if sending the direct acknowledgement fails.
                                let ack_sent = send_server_message(&mut sink, &ack).await.is_ok();
                                if let Err(tokio::sync::broadcast::error::SendError(snapshot)) =
                                    state.updates.send(*snapshot)
                                {
                                    // No receivers left (race with disconnect): reply directly.
                                    let message = ServerMessage::Snapshot {
                                        data: Box::new(snapshot),
                                    };
                                    if ack_sent
                                        && send_server_message(&mut sink, &message).await.is_err()
                                    {
                                        break;
                                    }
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
                        }
                    }
                    Message::Binary(_) => {
                        ws_presence.touch();
                        let message = ServerMessage::Error {
                            message: "binary messages are not supported".to_owned(),
                        };
                        if send_server_message(&mut sink, &message).await.is_err() {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    Message::Ping(_) | Message::Pong(_) => {
                        ws_presence.touch();
                    }
                }
            }
        }
    }
}
