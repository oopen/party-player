//! Axum router, HTTP handlers and the WebSocket session loop.

use axum::extract::rejection::JsonRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Extension, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;

use crate::actions::{ActionOutcome, ServerMessage, handle_guest_message};
use crate::search::{
    GuestSearchItem, SEARCH_RESULT_LIMIT, sanitize_provider_error, validate_query,
};
use crate::session::{SessionId, session_cookie_value, session_id_from_headers};
use crate::state::AppState;

/// Embedded self-contained guest page (HTML + CSS + JavaScript, no external assets).
const GUEST_PAGE: &str = include_str!("guest/index.html");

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

#[derive(Debug, Deserialize)]
struct SessionRequest {
    token: String,
}

#[derive(Debug, Deserialize)]
struct SearchRequest {
    query: String,
}

#[derive(Debug, Serialize)]
struct SearchResponse {
    results: Vec<GuestSearchItem>,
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
        .route("/api/search", post(api_search))
        .route("/ws", get(ws_handler))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_session,
        ));

    Router::new()
        .route("/", get(guest_page))
        .route("/join", get(guest_page))
        .route("/api/session", post(create_session))
        .merge(protected)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Adds defence-in-depth headers to every response (page, API and errors alike).
async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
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
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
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
    request.extensions_mut().insert(SessionId(session_id));
    next.run(request).await
}

/// Serves the embedded guest page at `/` and `/join`.
async fn guest_page() -> Html<&'static str> {
    Html(GUEST_PAGE)
}

/// Exchanges a valid invite token for an `HttpOnly` session cookie.
async fn create_session(
    State(state): State<AppState>,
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
    let Some(provider) = state.search.clone() else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "search is not configured");
    };
    let Some(_permit) = state.search_gate.try_acquire(&session_id.0) else {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "a search is already in progress",
        );
    };
    let provider_query = query.clone();
    let outcome =
        tokio::task::spawn_blocking(move || provider.search(&provider_query, SEARCH_RESULT_LIMIT))
            .await;
    match outcome {
        Ok(Ok(mut results)) => {
            results.truncate(SEARCH_RESULT_LIMIT);
            Json(SearchResponse { results }).into_response()
        }
        Ok(Err(message)) => error_response(
            StatusCode::BAD_GATEWAY,
            sanitize_provider_error(&message, &query),
        ),
        Err(_) => error_response(StatusCode::BAD_GATEWAY, "search provider failed"),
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

async fn send_server_message(
    sink: &mut SplitSink<WebSocket, Message>,
    message: &ServerMessage,
) -> Result<(), ()> {
    let text = serde_json::to_string(message).map_err(|_| ())?;
    sink.send(Message::Text(text.into())).await.map_err(|_| ())
}

/// Drives one guest WebSocket connection: initial snapshot, then a `select!` over incoming guest
/// messages, snapshot broadcasts from other clients and server shutdown.
async fn handle_socket(socket: WebSocket, state: AppState, session_id: SessionId) {
    let (mut sink, mut stream) = socket.split();
    let mut shutdown = state.shutdown.subscribe();
    let mut updates = state.updates.subscribe();

    match state.snapshot() {
        Ok(snapshot) => {
            let initial = ServerMessage::Snapshot {
                data: Box::new(snapshot),
            };
            if send_server_message(&mut sink, &initial).await.is_err() {
                return;
            }
        }
        Err(message) => {
            let error = ServerMessage::Error {
                message: message.to_owned(),
            };
            let _ = send_server_message(&mut sink, &error).await;
            return;
        }
    }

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
                match update {
                    Ok(snapshot) => {
                        let message = ServerMessage::Snapshot {
                            data: Box::new(snapshot),
                        };
                        if send_server_message(&mut sink, &message).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        let message = match state.snapshot() {
                            Ok(snapshot) => ServerMessage::Snapshot {
                                data: Box::new(snapshot),
                            },
                            Err(message) => ServerMessage::Error { message: message.to_owned() },
                        };
                        if send_server_message(&mut sink, &message).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            incoming = stream.next() => {
                let Some(incoming) = incoming else {
                    break;
                };
                let Ok(message) = incoming else {
                    break;
                };
                match message {
                    Message::Text(text) => {
                        match handle_guest_message(&state, &session_id, text.as_str()) {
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
                        let message = ServerMessage::Error {
                            message: "binary messages are not supported".to_owned(),
                        };
                        if send_server_message(&mut sink, &message).await.is_err() {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    Message::Ping(_) | Message::Pong(_) => {}
                }
            }
        }
    }
}
