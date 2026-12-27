//! Offline integration tests for the embedded guest server.
//!
//! Every server binds an ephemeral loopback port and uses `advertised_host = "127.0.0.1"`, so
//! no test depends on LAN interfaces, multicast DNS, or internet access.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use party_core::VoteOutcome;
use party_node::{PartyService, PartySnapshot};
use party_server::{
    GuestInviteView, GuestLyrics, GuestLyricsLine, GuestLyricsProvider, GuestPlaybackView,
    GuestPresence, GuestSearchItem, GuestSearchPage, GuestSearchProvider, GuestServer,
    GuestServerConfig, GuestServerHandle, GuestServerInfo, GuestThumbnail, GuestThumbnailProvider,
    SharedParty, qr_svg,
};
use serde_json::{Value, json};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

type WsStream = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

struct TestServer {
    party: SharedParty,
    handle: Option<GuestServerHandle>,
    token: String,
    agent: ureq::Agent,
}

impl TestServer {
    fn start_with(enable_mdns: bool, advertised_host: Option<&str>, bind_addr: IpAddr) -> Self {
        Self::start_with_search(enable_mdns, advertised_host, bind_addr, None)
    }

    fn start_with_search(
        enable_mdns: bool,
        advertised_host: Option<&str>,
        bind_addr: IpAddr,
        search: Option<Arc<dyn GuestSearchProvider>>,
    ) -> Self {
        Self::start_with_services(enable_mdns, advertised_host, bind_addr, search, None, None)
    }

    fn start_with_services(
        enable_mdns: bool,
        advertised_host: Option<&str>,
        bind_addr: IpAddr,
        search: Option<Arc<dyn GuestSearchProvider>>,
        thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
        lyrics: Option<Arc<dyn GuestLyricsProvider>>,
    ) -> Self {
        // These guest-server tests exercise the host-approval lobby flow explicitly; the service
        // default is an open lobby.
        let party = Arc::new(Mutex::new(PartyService::new_with_policy(
            "Test Party",
            party_core::JoinPolicy::ApprovalRequired,
        )));
        let config = GuestServerConfig {
            bind_addr,
            port: 0,
            enable_mdns,
            advertised_host: advertised_host.map(str::to_owned),
        };
        let handle = GuestServer::start_with_services(
            Arc::clone(&party),
            config,
            search,
            thumbnails,
            lyrics,
        )
        .expect("start guest server");
        let token = handle
            .info()
            .invite_url
            .split_once("/join#")
            .expect("invite URL fragment")
            .1
            .to_owned();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        Self {
            party,
            handle: Some(handle),
            token,
            agent,
        }
    }

    fn start() -> Self {
        Self::start_with(false, Some("127.0.0.1"), IpAddr::V4(Ipv4Addr::LOCALHOST))
    }

    fn start_search(search: Arc<dyn GuestSearchProvider>) -> Self {
        Self::start_with_search(
            false,
            Some("127.0.0.1"),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            Some(search),
        )
    }

    fn start_services(
        search: Option<Arc<dyn GuestSearchProvider>>,
        thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
    ) -> Self {
        Self::start_with_services(
            false,
            Some("127.0.0.1"),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            search,
            thumbnails,
            None,
        )
    }

    fn start_lyrics(lyrics: Arc<dyn GuestLyricsProvider>) -> Self {
        Self::start_with_services(
            false,
            Some("127.0.0.1"),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            None,
            None,
            Some(lyrics),
        )
    }

    fn handle(&self) -> &GuestServerHandle {
        self.handle.as_ref().expect("server handle")
    }

    fn info(&self) -> &GuestServerInfo {
        self.handle().info()
    }

    fn port(&self) -> u16 {
        self.info().port
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.info().base_url, path)
    }

    fn shutdown(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown();
        }
    }

    fn post_session_raw(&self, body: &str) -> ureq::http::Response<ureq::Body> {
        self.agent
            .post(&self.url("/api/session"))
            .header("Content-Type", "application/json")
            .send(body)
            .expect("POST /api/session")
    }

    fn post_session(&self, body: &Value) -> ureq::http::Response<ureq::Body> {
        self.post_session_raw(&body.to_string())
    }

    fn create_session(&self) -> String {
        let mut response = self.post_session(&json!({ "token": self.token }));
        assert_eq!(response.status(), 200, "session exchange succeeds");
        assert_eq!(json_body(&mut response), json!({ "ok": true }));
        let set_cookie = response
            .headers()
            .get("set-cookie")
            .and_then(|value| value.to_str().ok())
            .expect("Set-Cookie header")
            .to_owned();
        let cookie_pair = set_cookie
            .split(';')
            .next()
            .expect("cookie pair")
            .trim()
            .to_owned();
        assert!(cookie_pair.starts_with("pp_session="));
        cookie_pair
    }

    fn state(&self, cookie: Option<&str>) -> ureq::http::Response<ureq::Body> {
        let mut request = self.agent.get(&self.url("/api/state"));
        if let Some(cookie) = cookie {
            request = request.header("Cookie", cookie);
        }
        request.call().expect("GET /api/state")
    }

    fn post_search_raw(
        &self,
        cookie: Option<&str>,
        body: &str,
    ) -> ureq::http::Response<ureq::Body> {
        let mut request = self
            .agent
            .post(&self.url("/api/search"))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        if let Some(cookie) = cookie {
            request = request.header("Cookie", cookie);
        }
        request.send(body).expect("POST /api/search")
    }

    fn post_search(&self, cookie: Option<&str>, body: &Value) -> ureq::http::Response<ureq::Body> {
        self.post_search_raw(cookie, &body.to_string())
    }

    fn lyrics_current(&self, cookie: Option<&str>) -> ureq::http::Response<ureq::Body> {
        let mut request = self.agent.get(&self.url("/api/lyrics/current"));
        if let Some(cookie) = cookie {
            request = request.header("Cookie", cookie);
        }
        request.call().expect("GET /api/lyrics/current")
    }
}

/// Starts a track on `party` through the normal join -> approve -> propose -> play flow.
fn start_playing_track(party: &SharedParty, provider: &str, source_id: &str, title: &str) {
    let mut party = party.lock().expect("party");
    let join = party.request_join("Alice").expect("join");
    party.approve_join(&join.participant).expect("approve");
    party
        .submit_external_proposal(&join.participant, title, provider, source_id)
        .expect("proposal");
    party.start_next_round().expect("round");
    party.next_turn().expect("turn").expect("turn exists");
}

type FakeSearchBehavior = dyn Fn(&str, usize) -> Result<Vec<GuestSearchItem>, String> + Send + Sync;

struct FakeSearchProvider {
    calls: Mutex<Vec<(String, usize)>>,
    behavior: Box<FakeSearchBehavior>,
}

impl FakeSearchProvider {
    fn new(
        behavior: impl Fn(&str, usize) -> Result<Vec<GuestSearchItem>, String> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            behavior: Box::new(behavior),
        })
    }

    fn calls(&self) -> Vec<(String, usize)> {
        self.calls.lock().expect("search calls").clone()
    }
}

impl GuestSearchProvider for FakeSearchProvider {
    fn search(&self, query: &str, limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        self.calls
            .lock()
            .expect("search calls")
            .push((query.to_owned(), limit));
        (self.behavior)(query, limit)
    }
}

fn sample_item(
    source_id: &str,
    title: &str,
    author: Option<&str>,
    duration_secs: Option<u64>,
) -> GuestSearchItem {
    GuestSearchItem {
        provider: "youtube".to_owned(),
        source_id: source_id.to_owned(),
        title: title.to_owned(),
        author: author.map(str::to_owned),
        duration_secs,
        thumbnail_url: None,
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn json_body(response: &mut ureq::http::Response<ureq::Body>) -> Value {
    let text = response.body_mut().read_to_string().expect("response body");
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("invalid JSON body ({err}): {text}"))
}

fn connect_request(
    port: u16,
    cookie: Option<&str>,
) -> tokio_tungstenite::tungstenite::http::Request<()> {
    let mut request = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("websocket request");
    if let Some(cookie) = cookie {
        request
            .headers_mut()
            .insert("Cookie", cookie.parse().expect("cookie header value"));
    }
    request
}

async fn connect_ws(port: u16, cookie: &str) -> WsStream {
    let (stream, response) = connect_async(connect_request(port, Some(cookie)))
        .await
        .expect("websocket handshake");
    assert_eq!(response.status(), 101);
    stream
}

async fn send_json(stream: &mut WsStream, message: Value) {
    stream
        .send(WsMessage::Text(message.to_string().into()))
        .await
        .expect("send websocket message");
}

async fn next_json(stream: &mut WsStream) -> Value {
    loop {
        let message = timeout(Duration::from_secs(5), stream.next())
            .await
            .expect("websocket message timeout")
            .expect("websocket stream ended")
            .expect("websocket message");
        match message {
            WsMessage::Text(text) => {
                return serde_json::from_str(text.as_str()).expect("websocket JSON payload");
            }
            // Server heartbeat control frames are not JSON app messages.
            WsMessage::Ping(_) | WsMessage::Pong(_) => continue,
            other => panic!("unexpected websocket message: {other:?}"),
        }
    }
}

fn is_realtime_update(message_type: Option<&str>) -> bool {
    matches!(message_type, Some("playback" | "presence" | "invite"))
}

async fn expect_snapshot(stream: &mut WsStream) -> PartySnapshot {
    loop {
        let message = next_json(stream).await;
        let message_type = message["type"].as_str();
        if message_type == Some("joined") || is_realtime_update(message_type) {
            continue;
        }
        assert_eq!(
            message["type"], "snapshot",
            "expected snapshot message, got {message}"
        );
        return serde_json::from_value(message["data"].clone()).expect("snapshot payload");
    }
}

async fn expect_joined(stream: &mut WsStream) -> Value {
    loop {
        let message = next_json(stream).await;
        if message["type"] == "joined" {
            return message;
        }
        if is_realtime_update(message["type"].as_str()) {
            continue;
        }
        panic!("expected joined acknowledgement, got {message}");
    }
}

async fn expect_error(stream: &mut WsStream) -> String {
    loop {
        let message = next_json(stream).await;
        if message["type"] == "joined" || is_realtime_update(message["type"].as_str()) {
            continue;
        }
        assert_eq!(
            message["type"], "error",
            "expected error message, got {message}"
        );
        return message["message"]
            .as_str()
            .expect("error message string")
            .to_owned();
    }
}

async fn expect_initial_messages(
    stream: &mut WsStream,
) -> (
    PartySnapshot,
    GuestPlaybackView,
    Vec<GuestPresence>,
    GuestInviteView,
) {
    let snapshot_message = next_json(stream).await;
    assert_eq!(
        snapshot_message["type"], "snapshot",
        "first message must be snapshot, got {snapshot_message}"
    );
    let snapshot: PartySnapshot =
        serde_json::from_value(snapshot_message["data"].clone()).expect("snapshot payload");

    let playback_message = next_json(stream).await;
    assert_eq!(
        playback_message["type"], "playback",
        "second message must be playback, got {playback_message}"
    );
    let playback: GuestPlaybackView =
        serde_json::from_value(playback_message["data"].clone()).expect("playback payload");

    let presence_message = next_json(stream).await;
    assert_eq!(
        presence_message["type"], "presence",
        "third message must be presence, got {presence_message}"
    );
    let presence: Vec<GuestPresence> =
        serde_json::from_value(presence_message["data"].clone()).expect("presence payload");

    let invite_message = next_json(stream).await;
    assert_eq!(
        invite_message["type"], "invite",
        "fourth message must be invite, got {invite_message}"
    );
    let invite: GuestInviteView =
        serde_json::from_value(invite_message["data"].clone()).expect("invite payload");

    (snapshot, playback, presence, invite)
}

async fn expect_realtime_message(stream: &mut WsStream, expected_type: &str) -> Value {
    loop {
        let message = next_json(stream).await;
        let message_type = message["type"].as_str().expect("message type string");
        assert_ne!(
            message_type, "ping",
            "server must not send ping messages: {message}"
        );
        if message_type == expected_type {
            return message;
        }
        if message_type == "joined" || is_realtime_update(Some(message_type)) {
            continue;
        }
        panic!("expected {expected_type} message, got {message}");
    }
}

async fn expect_presence_matching<F>(stream: &mut WsStream, predicate: F) -> Vec<GuestPresence>
where
    F: Fn(&[GuestPresence]) -> bool,
{
    loop {
        let message = next_json(stream).await;
        let message_type = message["type"].as_str().expect("message type string");
        assert_ne!(
            message_type, "ping",
            "server must not send ping messages: {message}"
        );
        if message_type == "presence" {
            let entries: Vec<GuestPresence> =
                serde_json::from_value(message["data"].clone()).expect("presence payload");
            if predicate(&entries) {
                return entries;
            }
        } else if message_type == "joined" || is_realtime_update(Some(message_type)) {
            // Skip unrelated realtime updates while waiting for a matching presence broadcast.
        } else if message_type != "snapshot" {
            panic!("unexpected message while waiting for presence: {message}");
        }
    }
}

#[test]
fn invite_info_contains_urls_qr_and_token_fragment() {
    let server = TestServer::start();
    let info = server.info();

    assert_eq!(info.base_url, format!("http://127.0.0.1:{}", info.port));
    assert_eq!(info.local_url, info.base_url);
    assert_ne!(info.port, 0);
    assert_eq!(
        info.invite_url,
        format!("{}/join#{}", info.base_url, server.token)
    );
    assert_eq!(server.token.len(), 32);
    assert!(
        server
            .token
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
    );
    assert_eq!(
        info.screen_url,
        format!("{}/screen#{}", info.base_url, server.token)
    );
    assert_eq!(info.qr_svg, qr_svg(&info.invite_url).expect("qr svg"));
    assert!(info.qr_svg.contains("<svg"));
    assert_eq!(info.mdns_service_name, None);
    assert_eq!(info.mdns_host, None);
    assert_eq!(info.mdns_error, None);
}

#[test]
fn guest_page_is_embedded_self_contained_and_hardened() {
    let server = TestServer::start();

    for path in ["/", "/join"] {
        let mut response = server
            .agent
            .get(&server.url(path))
            .call()
            .expect("GET page");
        assert_eq!(response.status(), 200);
        let headers = response.headers().clone();
        let content_type = headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        assert!(
            content_type.starts_with("text/html"),
            "content type: {content_type}"
        );
        let csp = headers
            .get("content-security-policy")
            .and_then(|value| value.to_str().ok())
            .expect("CSP header");
        assert!(csp.contains("default-src 'none'"));
        assert!(csp.contains("connect-src 'self'"));
        assert!(!csp.contains("http:") && !csp.contains("https:"));
        assert_eq!(
            headers
                .get("x-content-type-options")
                .and_then(|value| value.to_str().ok()),
            Some("nosniff")
        );
        assert_eq!(
            headers
                .get("referrer-policy")
                .and_then(|value| value.to_str().ok()),
            Some("no-referrer")
        );
        assert_eq!(
            headers
                .get("cache-control")
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
        assert!(headers.get("access-control-allow-origin").is_none());

        let body = response.body_mut().read_to_string().expect("page body");
        assert!(body.contains("<!doctype html>"));
        assert!(
            body.contains("location.hash"),
            "reads the invite token from the fragment"
        );
        assert!(body.contains("t="));
        assert!(body.contains("/api/session"));
        assert!(body.contains("/api/state"));
        assert!(body.contains("/api/me"));
        assert!(body.contains("fetchMe"));
        assert!(body.contains("restoreSessionIdentity"));
        assert!(body.contains("/api/playback"));
        assert!(body.contains("/api/presence"));
        assert!(body.contains("/api/search"));
        assert!(body.contains("/ws"));
        assert!(body.contains("id=\"join-form\""));
        assert!(body.contains("id=\"search-form\""));
        assert!(body.contains("id=\"search-results\""));
        assert!(!body.contains("id=\"propose-form\""));
        assert!(!body.contains("Or add manually"));
        assert!(body.contains("id=\"skip-card\""));
        assert!(body.contains("id=\"player-bar\""));
        assert!(body.contains("id=\"player-sheet\""));
        assert!(body.contains("id=\"bottom-dock\""));
        assert!(body.contains("id=\"bar-likes\""));
        assert!(body.contains("id=\"bar-like-count\""));
        assert!(body.contains("id=\"sheet-like\""));
        assert!(body.contains("id=\"sheet-like-count\""));
        assert!(body.contains("aria-pressed"));
        assert!(body.contains("toggle_like"));
        assert!(body.contains("like_count"));
        assert!(body.contains("liked_by"));
        assert!(body.contains("Like this track"));
        assert!(body.contains("Unlike this track"));
        assert!(body.contains("id=\"sheet-lyrics\""));
        assert!(body.contains("id=\"sheet-lyrics-source\""));
        assert!(body.contains("id=\"sheet-lyrics-body\""));
        assert!(body.contains("id=\"sheet-lyrics-message\""));
        assert!(body.contains("id=\"sheet-lyrics-lines\""));
        assert!(body.contains("/api/lyrics/current"));
        assert!(body.contains("lyricsCache"));
        assert!(body.contains("lyricsKey"));
        assert!(body.contains("updateLyricsSync"));
        assert!(body.contains("No lyrics found for this track."));
        assert!(body.contains("This track is instrumental — no lyrics to display."));
        assert!(body.contains("Lyrics are unavailable right now — retrying automatically."));
        assert!(body.contains("via "));
        assert!(body.contains("aria-live=\"polite\""));
        assert!(!body.contains("grace period"));
        assert!(body.contains("Search"));
        assert!(body.contains("Room"));
        assert!(body.contains("Who's here"));
        assert!(body.contains("Host"));
        assert!(body.contains("Show TV screen"));
        assert!(body.contains("join-screen-link"));
        assert!(body.contains("room-screen-link"));
        assert!(body.contains("/screen#"));
        assert!(body.contains("request_skip"));
        assert!(body.contains("Voted skip"));
        assert!(body.contains("Voted keep"));
        assert!(body.contains("Keep"));
        assert!(body.contains("up next"));
        assert!(body.contains("peaks"));
        assert!(!body.contains("The host pinged you"));
        assert!(!body.contains("message.type === 'ping'"));
        assert!(!body.contains("STATE_POLL_MS"));
        assert!(!body.contains("PLAYBACK_POLL_MS"));
        assert!(body.contains("FALLBACK_POLL_MS"));
        assert!(body.contains("message.type === 'playback'"));
        assert!(body.contains("message.type === 'presence'"));
        assert!(body.contains("message.type === 'invite'"));
        assert!(body.contains("startFallbackPolling"));
        assert!(body.contains("stopFallbackPolling"));
        assert!(body.contains("bindThumbImage"));
        assert!(body.contains("is-loaded"));
        assert!(
            !body.contains("img.hidden = true"),
            "thumbnails must fade in via is-loaded instead of toggling hidden"
        );
        assert!(body.contains("queue-round"));
        assert!(body.contains("qbadge-bpm"));
        assert!(body.contains("qbadge-style"));
        assert!(body.contains("Strict majority"));
        assert!(
            !body.contains("innerHTML"),
            "upstream data must be rendered with textContent only"
        );
        assert!(
            body.contains("class=\"brand-mark\" aria-hidden=\"true\""),
            "guest header must keep the accessible brand-mark wrapper"
        );
        assert!(body.contains("id=\"ppLogoBg\""));
        assert!(body.contains("id=\"ppLogoGlow\""));
        assert!(body.contains("id=\"ppLogoVinyl\""));
        assert!(body.contains("id=\"ppLogoLabel\""));
        assert_eq!(
            body.matches("id=\"ppLogoBg\"").count(),
            1,
            "inline logo gradient IDs must be unique"
        );
        assert!(
            !body.contains("M12 2.5a9.5 9.5 0 0 1 9.5 9.5"),
            "old simple circle-arc brand mark must be replaced"
        );
        assert!(!body.contains("http://"), "no external assets or links");
        assert!(!body.contains("https://"), "no external assets or links");
        assert!(!body.contains("cdn."), "no CDN references");
    }
}

#[test]
fn session_exchange_sets_cookie_and_state_requires_it() {
    let server = TestServer::start();

    let response = server.post_session(&json!({ "token": server.token }));
    let set_cookie = response
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .expect("Set-Cookie header")
        .to_owned();
    assert!(set_cookie.starts_with("pp_session="));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Path=/"));
    assert!(!set_cookie.contains("Secure"), "LAN listener is plain HTTP");
    let session_id = set_cookie
        .split(';')
        .next()
        .and_then(|pair| pair.strip_prefix("pp_session="))
        .expect("session id");
    assert_eq!(session_id.len(), 32);

    // Without a cookie: 401 JSON.
    let mut unauthorized = server.state(None);
    assert_eq!(unauthorized.status(), 401);
    assert_eq!(
        unauthorized
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body = json_body(&mut unauthorized);
    assert_eq!(body["ok"], false);
    assert!(body["error"].is_string());
    assert!(body.get("party_name").is_none());

    // Unknown session id: 401 JSON.
    let mut bogus = server.state(Some("pp_session=00000000000000000000000000000000"));
    assert_eq!(bogus.status(), 401);
    assert_eq!(json_body(&mut bogus)["ok"], false);

    // Valid session cookie: snapshot JSON matching the party service.
    let cookie = format!("pp_session={session_id}");
    let mut authorized = server.state(Some(&cookie));
    assert_eq!(authorized.status(), 200);
    let snapshot: PartySnapshot =
        serde_json::from_value(json_body(&mut authorized)).expect("snapshot JSON");
    assert_eq!(snapshot, server.party.lock().expect("party").snapshot());
    assert_eq!(snapshot.party_name, "Test Party");
    assert!(snapshot.members.is_empty());
    assert!(snapshot.pending_joins.is_empty());
    assert!(snapshot.pending_proposals.is_empty());
    assert_eq!(snapshot.current_playback, None);

    // Multiple cookies in one header still find pp_session.
    let mixed = format!("theme=dark; pp_session={session_id}; lang=en");
    assert_eq!(server.state(Some(&mixed)).status(), 200);
}

#[test]
fn invalid_or_malformed_tokens_are_rejected_with_json_errors() {
    let server = TestServer::start();

    let mut wrong = server.token.clone().into_bytes();
    wrong[0] = if wrong[0] == b'0' { b'1' } else { b'0' };
    let wrong = String::from_utf8(wrong).expect("utf8");
    assert_ne!(wrong, server.token);

    for candidate in [wrong.as_str(), "", "short", &format!("{}0", server.token)] {
        let mut response = server.post_session(&json!({ "token": candidate }));
        assert_eq!(
            response.status(),
            401,
            "token candidate length {}",
            candidate.len()
        );
        assert!(response.headers().get("set-cookie").is_none());
        let body = json_body(&mut response);
        assert_eq!(body["ok"], false);
        assert_eq!(body["error"], "invalid invite token");
        let body_text = body.to_string();
        assert!(
            !body_text.contains(&server.token),
            "server must not echo the real token"
        );
    }

    // Malformed body: 4xx JSON error.
    let mut malformed = server.post_session_raw("{not json");
    let status = malformed.status();
    assert!(status.is_client_error(), "status {status}");
    let body = json_body(&mut malformed);
    assert_eq!(body["ok"], false);
    assert!(body["error"].is_string());

    // Missing field: 4xx JSON error.
    let mut missing = server.post_session(&json!({ "nope": "value" }));
    assert!(missing.status().is_client_error());
    assert_eq!(json_body(&mut missing)["ok"], false);
}

#[test]
fn oversized_session_body_is_rejected_with_413_json() {
    let server = TestServer::start();
    let padding = "x".repeat(20 * 1024);
    let body = json!({ "token": server.token, "padding": padding }).to_string();
    assert!(body.len() > 16 * 1024);

    let mut response = server.post_session_raw(&body);
    assert_eq!(response.status(), 413);
    let payload = json_body(&mut response);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"], "request body too large");
    assert!(response.headers().get("set-cookie").is_none());

    // The server remains healthy for normal requests.
    let cookie = server.create_session();
    assert_eq!(server.state(Some(&cookie)).status(), 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_requires_valid_session_cookie() {
    let server = TestServer::start();

    // Plain HTTP request to /ws without a session: 401 JSON.
    let mut response = server
        .agent
        .get(&server.url("/ws"))
        .call()
        .expect("GET /ws");
    assert_eq!(response.status(), 401);
    assert_eq!(json_body(&mut response)["ok"], false);

    // Websocket handshakes without or with an unknown cookie are rejected with 401.
    for cookie in [None, Some("pp_session=ffffffffffffffffffffffffffffffff")] {
        let error = connect_async(connect_request(server.port(), cookie))
            .await
            .expect_err("handshake must be rejected");
        match error {
            tokio_tungstenite::tungstenite::Error::Http(response) => {
                assert_eq!(response.status(), 401);
            }
            other => panic!("unexpected handshake error: {other:?}"),
        }
    }

    // A valid session is upgraded and receives the initial snapshot.
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    let snapshot = expect_snapshot(&mut stream).await;
    assert_eq!(snapshot.party_name, "Test Party");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_join_approval_proposal_and_skip_votes() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;

    let initial = expect_snapshot(&mut stream).await;
    assert_eq!(initial.party_name, "Test Party");
    assert!(initial.pending_joins.is_empty());

    // Join -> pending snapshot.
    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let joined = expect_snapshot(&mut stream).await;
    assert_eq!(joined.pending_joins.len(), 1);
    assert_eq!(joined.pending_joins[0].display_name, "Alice");
    assert!(joined.members.is_empty());
    let alice = joined.pending_joins[0].participant.clone();

    // Pending guests cannot propose yet.
    send_json(
        &mut stream,
        json!({
            "type": "submit_proposal",
            "title": "Too early",
            "source_id": "A2VpR8HahKc"
        }),
    )
    .await;
    let error = expect_error(&mut stream).await;
    assert!(error.contains("not an approved member"), "error: {error}");

    // Host approves outside the server; notify_state_changed pushes the new snapshot.
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&alice)
        .expect("approve");
    server.handle().notify_state_changed();
    let approved = expect_snapshot(&mut stream).await;
    assert!(approved.pending_joins.is_empty());
    assert_eq!(approved.members.len(), 1);
    assert_eq!(approved.members[0].display_name, "Alice");
    assert_eq!(approved.members[0].participant, alice);

    // HTTP state also reflects the host mutation.
    let mut state_response = server.state(Some(&cookie));
    assert_eq!(state_response.status(), 200);
    let state_snapshot: PartySnapshot =
        serde_json::from_value(json_body(&mut state_response)).expect("snapshot");
    assert_eq!(state_snapshot.members.len(), 1);

    // Submit a YouTube proposal -> snapshot with the pending proposal.
    send_json(
        &mut stream,
        json!({
            "type": "submit_proposal",
            "title": "Daft Punk - One More Time",
            "source_id": "A2VpR8HahKc"
        }),
    )
    .await;
    let proposed = expect_snapshot(&mut stream).await;
    assert_eq!(proposed.pending_proposals.len(), 1);
    assert_eq!(
        proposed.pending_proposals[0].title,
        "Daft Punk - One More Time"
    );
    assert_eq!(proposed.pending_proposals[0].display_name, "Alice");

    // Host starts playback and opens a skip motion; guests receive the snapshot.
    {
        let mut party = server.party.lock().expect("party");
        party.start_next_round().expect("round");
        party.next_turn().expect("turn").expect("turn exists");
        party.open_skip_motion(60.0).expect("open skip motion");
    }
    server.handle().notify_state_changed();
    let playing = expect_snapshot(&mut stream).await;
    assert_eq!(
        playing.current_playback.as_ref().expect("playback").title,
        "Daft Punk - One More Time"
    );
    let skip = playing.skip.as_ref().expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.eligible_voters, 1);

    // Vote yes -> motion passes.
    send_json(&mut stream, json!({ "type": "vote", "choice": "yes" })).await;
    let passed = expect_snapshot(&mut stream).await;
    let skip = passed.skip.as_ref().expect("skip view");
    assert_eq!(skip.outcome, VoteOutcome::Passed);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(skip.no_votes, 0);
    assert!(!skip.open);

    // A second motion for the same playback: vote no -> rejected.
    server
        .party
        .lock()
        .expect("party")
        .open_skip_motion(60.0)
        .expect("reopen skip motion");
    server.handle().notify_state_changed();
    let reopened = expect_snapshot(&mut stream).await;
    let skip = reopened.skip.as_ref().expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.yes_votes, 0);

    send_json(&mut stream, json!({ "type": "vote", "choice": "no" })).await;
    let rejected = expect_snapshot(&mut stream).await;
    let skip = rejected.skip.as_ref().expect("skip view");
    assert_eq!(skip.outcome, VoteOutcome::Rejected);
    assert_eq!(skip.yes_votes, 0);
    assert_eq!(skip.no_votes, 1);
    assert!(!skip.open);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_broadcasts_to_concurrent_clients() {
    let server = TestServer::start();

    // Alice joins and is approved.
    let alice_cookie = server.create_session();
    let mut alice = connect_ws(server.port(), &alice_cookie).await;
    expect_snapshot(&mut alice).await;
    send_json(
        &mut alice,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let snapshot = expect_snapshot(&mut alice).await;
    let alice_id = snapshot.pending_joins[0].participant.clone();
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&alice_id)
        .expect("approve alice");
    server.handle().notify_state_changed();
    let snapshot = expect_snapshot(&mut alice).await;
    assert_eq!(snapshot.members.len(), 1);

    // Bob connects and joins; both clients receive the broadcast.
    let bob_cookie = server.create_session();
    let mut bob = connect_ws(server.port(), &bob_cookie).await;
    let bob_initial = expect_snapshot(&mut bob).await;
    assert_eq!(bob_initial.members.len(), 1);

    send_json(&mut bob, json!({ "type": "join", "display_name": "Bob" })).await;
    let bob_view = expect_snapshot(&mut bob).await;
    assert_eq!(bob_view.pending_joins.len(), 1);
    assert_eq!(bob_view.pending_joins[0].display_name, "Bob");
    let bob_id = bob_view.pending_joins[0].participant.clone();
    let alice_view = expect_snapshot(&mut alice).await;
    assert_eq!(alice_view.pending_joins.len(), 1);
    assert_eq!(alice_view.pending_joins[0].display_name, "Bob");

    // Host approves Bob: both receive the update.
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&bob_id)
        .expect("approve bob");
    server.handle().notify_state_changed();
    assert_eq!(expect_snapshot(&mut alice).await.members.len(), 2);
    assert_eq!(expect_snapshot(&mut bob).await.members.len(), 2);

    // Alice proposes; Bob receives the broadcast even though he did not act.
    send_json(
        &mut alice,
        json!({
            "type": "submit_proposal",
            "title": "Alice's track",
            "source_id": "A2VpR8HahKc"
        }),
    )
    .await;
    let alice_view = expect_snapshot(&mut alice).await;
    let bob_view = expect_snapshot(&mut bob).await;
    assert_eq!(alice_view.pending_proposals.len(), 1);
    assert_eq!(bob_view.pending_proposals.len(), 1);
    assert_eq!(bob_view.pending_proposals[0].title, "Alice's track");

    // Bob refreshes: he gets a direct snapshot.
    send_json(&mut bob, json!({ "type": "refresh" })).await;
    let refreshed = expect_snapshot(&mut bob).await;
    assert_eq!(refreshed.pending_proposals.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_guest_errors_and_no_admin_operations() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;

    // Host/admin-like message types are unknown to the guest protocol.
    for forbidden in [
        json!({ "type": "approve_join", "participant": "p-0" }),
        json!({ "type": "reject_join", "participant": "p-0" }),
        json!({ "type": "host_skip" }),
        json!({ "type": "set_join_policy", "policy": "open" }),
        json!({ "type": "toolchain_update" }),
        json!({ "type": "bogus" }),
    ] {
        send_json(&mut stream, forbidden).await;
        assert_eq!(expect_error(&mut stream).await, "unknown message type");
    }

    // Malformed JSON and unknown variants.
    stream
        .send(WsMessage::Text("{not json".into()))
        .await
        .expect("send malformed");
    assert_eq!(expect_error(&mut stream).await, "invalid message");

    send_json(&mut stream, json!({ "payload": 1 })).await;
    assert_eq!(expect_error(&mut stream).await, "invalid message");

    send_json(&mut stream, json!({ "type": "join" })).await;
    assert_eq!(expect_error(&mut stream).await, "invalid message");

    // Binary frames are refused with a JSON error.
    stream
        .send(WsMessage::Binary(vec![1, 2, 3].into()))
        .await
        .expect("send binary");
    assert_eq!(
        expect_error(&mut stream).await,
        "binary messages are not supported"
    );

    // Actions that require a participant.
    send_json(
        &mut stream,
        json!({ "type": "submit_proposal", "title": "Track" }),
    )
    .await;
    assert_eq!(expect_error(&mut stream).await, "not joined");
    send_json(&mut stream, json!({ "type": "vote", "choice": "yes" })).await;
    assert_eq!(expect_error(&mut stream).await, "not joined");

    // Invalid display names surface service/lobby errors.
    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "   " }),
    )
    .await;
    let error = expect_error(&mut stream).await;
    assert!(error.contains("display name"), "error: {error}");

    // Joining twice in one session is idempotent and returns the same participant identity.
    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let ack = expect_joined(&mut stream).await;
    assert_eq!(ack["pending"], true);
    assert_eq!(ack["role"], "pending");
    let snapshot = expect_snapshot(&mut stream).await;
    let alice = snapshot.pending_joins[0].participant.clone();
    assert_eq!(ack["participant"].as_str(), Some(alice.as_str()));
    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Alice2" }),
    )
    .await;
    let duplicate_ack = expect_joined(&mut stream).await;
    assert_eq!(duplicate_ack["participant"].as_str(), Some(alice.as_str()));
    assert_eq!(duplicate_ack["display_name"], "Alice");
    assert_eq!(duplicate_ack["pending"], true);
    expect_snapshot(&mut stream).await;

    // Invalid vote choice.
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&alice)
        .expect("approve");
    server.handle().notify_state_changed();
    expect_snapshot(&mut stream).await;

    send_json(&mut stream, json!({ "type": "vote", "choice": "maybe" })).await;
    assert_eq!(expect_error(&mut stream).await, "invalid vote choice");

    // Valid choice but no playback / motion yet.
    send_json(&mut stream, json!({ "type": "vote", "choice": "yes" })).await;
    let error = expect_error(&mut stream).await;
    assert!(
        error.contains("no track is currently playing"),
        "error: {error}"
    );

    // Refresh still works and returns the current snapshot.
    send_json(&mut stream, json!({ "type": "refresh" })).await;
    let refreshed = expect_snapshot(&mut stream).await;
    assert_eq!(refreshed.members.len(), 1);
    assert_eq!(refreshed.members[0].display_name, "Alice");

    // Host side was never mutated by any forbidden message.
    let party = server.party.lock().expect("party");
    let snapshot = party.snapshot();
    assert_eq!(
        snapshot.join_policy,
        party_core::JoinPolicy::ApprovalRequired
    );
    assert_eq!(snapshot.members.len(), 1);
    assert!(snapshot.pending_proposals.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_oversized_message_is_rejected_without_killing_server() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_initial_messages(&mut stream).await;

    let oversized = json!({
        "type": "join",
        "display_name": "Alice",
        "padding": "x".repeat(9 * 1024),
    })
    .to_string();
    assert!(oversized.len() > 8 * 1024);
    // The client may observe the close while sending or afterwards, depending on timing.
    let _ = stream.send(WsMessage::Text(oversized.into())).await;

    let outcome = timeout(Duration::from_secs(5), stream.next())
        .await
        .expect("server closes oversized connection");
    match outcome {
        Some(Ok(WsMessage::Text(text))) => {
            panic!("oversized message must not be processed: {text}");
        }
        Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => {}
        Some(Ok(other)) => panic!("unexpected message after oversized frame: {other:?}"),
    }

    // The party was not mutated and the server still accepts new sessions.
    assert!(
        server
            .party
            .lock()
            .expect("party")
            .snapshot()
            .pending_joins
            .is_empty()
    );
    let fresh_cookie = server.create_session();
    let mut fresh = connect_ws(server.port(), &fresh_cookie).await;
    let snapshot = expect_snapshot(&mut fresh).await;
    assert!(snapshot.pending_joins.is_empty());
}

#[test]
fn shutdown_releases_port_and_closes_listener() {
    // Plain thread without a Tokio runtime: start and shutdown work without runtime context.
    let mut server = TestServer::start();
    let port = server.port();

    // The listener accepts connections before shutdown.
    TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_secs(2),
    )
    .expect("server accepts connections before shutdown");

    server.shutdown();

    let refused = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_secs(1),
    );
    assert!(
        refused.is_err(),
        "server must stop accepting after shutdown"
    );
    let rebound = TcpListener::bind((Ipv4Addr::LOCALHOST, port));
    assert!(
        rebound.is_ok(),
        "port must be free immediately after shutdown: {rebound:?}"
    );
    drop(rebound);
    assert!(server.handle.is_none());

    // Dropping a handle without calling shutdown also releases the port.
    let server = TestServer::start();
    let port = server.port();
    drop(server);
    let rebound = TcpListener::bind((Ipv4Addr::LOCALHOST, port));
    assert!(
        rebound.is_ok(),
        "port must be released when the handle is dropped: {rebound:?}"
    );
}

#[test]
fn loopback_bind_with_mdns_enabled_skips_advertisement_without_failing() {
    let mut server = TestServer::start_with(true, None, IpAddr::V4(Ipv4Addr::LOCALHOST));
    let info = server.info().clone();
    assert_eq!(info.base_url, format!("http://127.0.0.1:{}", info.port));
    assert_eq!(info.local_url, info.base_url);
    assert_eq!(info.mdns_service_name, None);
    assert_eq!(info.mdns_host, None);
    let mdns_error = info.mdns_error.as_deref().expect("skip reason recorded");
    assert!(mdns_error.contains("skipped"), "mdns error: {mdns_error}");
    // The HTTP server still works.
    assert_eq!(server.state(None).status(), 401);
    server.shutdown();
}

#[test]
fn invalid_advertised_host_is_rejected_before_binding() {
    let party = Arc::new(Mutex::new(PartyService::new("Test Party")));
    let config = GuestServerConfig {
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: 0,
        enable_mdns: false,
        advertised_host: Some("http://example.test/path".to_owned()),
    };
    let error = GuestServer::start(party, config)
        .err()
        .expect("invalid host rejected");
    assert!(matches!(error, party_server::ServerError::Config(_)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_closes_open_websocket_and_stops_listener() {
    let mut server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_initial_messages(&mut stream).await;

    let port = server.port();
    server.shutdown();

    // The server closes the WebSocket when shutting down.
    let outcome = timeout(Duration::from_secs(5), stream.next())
        .await
        .expect("websocket close within timeout");
    match outcome {
        Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => {}
        Some(Ok(other)) => panic!("unexpected message after shutdown: {other:?}"),
    }

    // The listener stops accepting before shutdown returns.
    let refused = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_millis(200),
    );
    assert!(
        refused.is_err(),
        "listener must stop accepting immediately after shutdown"
    );
}

#[tokio::test]
async fn shutdown_releases_port_inside_current_thread_runtime() {
    // Calling shutdown from inside a current-thread Tokio runtime must still free the port
    // synchronously: the server runs on its own dedicated runtime thread.
    let mut server = TestServer::start();
    let port = server.port();
    assert!(
        TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            Duration::from_secs(2),
        )
        .is_ok(),
        "server accepts connections before shutdown"
    );
    server.shutdown();

    let refused = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_millis(200),
    );
    assert!(refused.is_err(), "listener must be gone after shutdown");
    let rebound = TcpListener::bind((Ipv4Addr::LOCALHOST, port));
    assert!(
        rebound.is_ok(),
        "port must be reusable right after shutdown: {rebound:?}"
    );
}

async fn join_and_approve(
    server: &TestServer,
    stream: &mut WsStream,
    display_name: &str,
) -> party_core::ParticipantId {
    send_json(
        stream,
        json!({ "type": "join", "display_name": display_name }),
    )
    .await;
    let joined = expect_snapshot(stream).await;
    let participant = joined.pending_joins[0].participant.clone();
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&participant)
        .expect("approve");
    server.handle().notify_state_changed();
    let approved = expect_snapshot(stream).await;
    assert_eq!(approved.members.len(), 1);
    assert_eq!(approved.members[0].participant, participant);
    assert_eq!(approved.members[0].display_name, display_name);
    participant
}

#[test]
fn search_requires_valid_session_cookie() {
    let provider = FakeSearchProvider::new(|_, _| Ok(vec![]));
    let server = TestServer::start_search(provider.clone());

    let mut response = server.post_search(None, &json!({ "query": "daft punk" }));
    assert_eq!(response.status(), 401);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body = json_body(&mut response);
    assert_eq!(body["ok"], false);
    assert!(body["error"].is_string());
    assert!(body.get("results").is_none());

    let mut bogus = server.post_search(
        Some("pp_session=ffffffffffffffffffffffffffffffff"),
        &json!({ "query": "daft punk" }),
    );
    assert_eq!(bogus.status(), 401);
    assert_eq!(json_body(&mut bogus)["ok"], false);
    assert!(provider.calls().is_empty());
}

#[test]
fn search_returns_provider_results_with_limit_and_trimmed_query() {
    let provider = FakeSearchProvider::new(|query, limit| {
        if query == "many" {
            Ok((0..limit + 2)
                .map(|index| {
                    sample_item(
                        &format!("vid-{index}"),
                        &format!("Track {index}"),
                        None,
                        Some(60 + index as u64),
                    )
                })
                .collect())
        } else {
            Ok(vec![
                sample_item(
                    "A2VpR8HahKc",
                    "Daft Punk - One More Time",
                    Some("Daft Punk"),
                    Some(321),
                ),
                sample_item(
                    "dQw4w9WgXcQ",
                    "Rick Astley - Never Gonna Give You Up",
                    Some("Rick Astley"),
                    None,
                ),
            ])
        }
    });
    let server = TestServer::start_search(provider.clone());
    let cookie = server.create_session();

    let mut response = server.post_search(Some(&cookie), &json!({ "query": "  daft punk  " }));
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body = json_body(&mut response);
    let results: Vec<GuestSearchItem> =
        serde_json::from_value(body["results"].clone()).expect("results");
    assert_eq!(
        results,
        vec![
            sample_item(
                "A2VpR8HahKc",
                "Daft Punk - One More Time",
                Some("Daft Punk"),
                Some(321)
            ),
            sample_item(
                "dQw4w9WgXcQ",
                "Rick Astley - Never Gonna Give You Up",
                Some("Rick Astley"),
                None
            ),
        ]
    );
    assert_eq!(body["results"][0]["source_id"], "A2VpR8HahKc");
    assert_eq!(body["results"][0]["author"], "Daft Punk");
    assert_eq!(body["results"][0]["duration_secs"], 321);
    assert!(body["results"][1]["duration_secs"].is_null());

    // Results beyond the limit of 8 are truncated even if the provider over-returns.
    let mut many = server.post_search(Some(&cookie), &json!({ "query": "many" }));
    assert_eq!(many.status(), 200);
    let many_body = json_body(&mut many);
    let many_results: Vec<GuestSearchItem> =
        serde_json::from_value(many_body["results"].clone()).expect("results");
    assert_eq!(many_results.len(), 8);
    assert_eq!(many_results[0].source_id, "vid-0");
    assert_eq!(many_results[7].source_id, "vid-7");

    assert_eq!(
        provider.calls(),
        vec![("daft punk".to_owned(), 8), ("many".to_owned(), 8)]
    );
}

#[test]
fn search_rejects_invalid_queries_malformed_bodies_and_oversized_bodies() {
    let provider = FakeSearchProvider::new(|_, _| Ok(vec![]));
    let server = TestServer::start_search(provider.clone());
    let cookie = server.create_session();

    for query in [
        String::new(),
        "   ".to_owned(),
        "line\nbreak".to_owned(),
        "tab\there".to_owned(),
        "x".repeat(201),
        "é".repeat(201),
    ] {
        let mut response = server.post_search(Some(&cookie), &json!({ "query": query }));
        assert_eq!(response.status(), 400, "query: {query:?}");
        assert_eq!(
            response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        let body = json_body(&mut response);
        assert_eq!(body["ok"], false);
        assert!(body["error"].is_string());
        assert!(body.get("results").is_none());
    }
    assert!(provider.calls().is_empty());

    // Malformed JSON and missing fields are 400 JSON errors.
    let mut malformed = server.post_search_raw(Some(&cookie), "{not json");
    assert_eq!(malformed.status(), 400);
    assert_eq!(json_body(&mut malformed)["ok"], false);
    let mut missing = server.post_search(Some(&cookie), &json!({ "q": "daft punk" }));
    assert_eq!(missing.status(), 400);
    assert_eq!(json_body(&mut missing)["ok"], false);

    // Bodies over 16 KiB are rejected before parsing.
    let oversized = json!({ "query": "daft punk", "padding": "x".repeat(17 * 1024) }).to_string();
    assert!(oversized.len() > 16 * 1024);
    let mut too_large = server.post_search_raw(Some(&cookie), &oversized);
    assert_eq!(too_large.status(), 413);
    let body = json_body(&mut too_large);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "request body too large");
    assert!(provider.calls().is_empty());

    // Exactly 200 characters is accepted.
    let boundary = "a".repeat(200);
    let mut ok = server.post_search(Some(&cookie), &json!({ "query": boundary }));
    assert_eq!(ok.status(), 200);
    assert_eq!(
        json_body(&mut ok),
        json!({ "results": [], "next_cursor": null })
    );
    assert_eq!(provider.calls(), vec![(boundary, 8)]);
}

#[test]
fn search_without_provider_returns_503_json() {
    let server = TestServer::start();
    let cookie = server.create_session();

    let mut response = server.post_search(Some(&cookie), &json!({ "query": "daft punk" }));
    assert_eq!(response.status(), 503);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body = json_body(&mut response);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "search is not configured");
    assert!(body.get("results").is_none());
}

#[test]
fn search_provider_error_returns_bounded_sanitized_502_json() {
    let provider = FakeSearchProvider::new(|query, _| {
        if query == "blank" {
            Err(" \n\t ".to_owned())
        } else {
            Err(format!(
                "upstream exploded for {query}\n\t{}",
                "e".repeat(500)
            ))
        }
    });
    let server = TestServer::start_search(provider.clone());
    let cookie = server.create_session();

    let mut response = server.post_search(Some(&cookie), &json!({ "query": "secret song" }));
    assert_eq!(response.status(), 502);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body = json_body(&mut response);
    assert_eq!(body["ok"], false);
    assert!(body.get("results").is_none());
    let error = body["error"].as_str().expect("error string");
    assert!(
        error.chars().count() <= 200,
        "error must be bounded: {error}"
    );
    assert!(
        !error.chars().any(char::is_control),
        "error must not contain control characters: {error:?}"
    );
    assert!(
        !error.contains("secret song"),
        "query must be redacted: {error}"
    );
    assert!(error.contains("[redacted]"), "error: {error}");

    let mut blank = server.post_search(Some(&cookie), &json!({ "query": "blank" }));
    assert_eq!(blank.status(), 502);
    let body = json_body(&mut blank);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "search provider failed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_external_proposal_queues_youtube_source() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;
    let alice = join_and_approve(&server, &mut stream, "Alice").await;

    send_json(
        &mut stream,
        json!({
            "type": "submit_proposal",
            "title": "Daft Punk - One More Time",
            "source_id": "A2VpR8HahKc"
        }),
    )
    .await;
    let proposed = expect_snapshot(&mut stream).await;
    assert_eq!(proposed.pending_proposals.len(), 1);
    assert_eq!(
        proposed.pending_proposals[0].title,
        "Daft Punk - One More Time"
    );
    assert_eq!(proposed.pending_proposals[0].display_name, "Alice");
    assert_eq!(proposed.pending_proposals[0].participant, alice);

    {
        let mut party = server.party.lock().expect("party");
        party.start_next_round().expect("round");
        let turn = party.next_turn().expect("turn").expect("turn exists");
        assert_eq!(turn.proposal.track.provider, "youtube");
        assert_eq!(turn.proposal.track.source_id, "A2VpR8HahKc");
    }
    server.handle().notify_state_changed();
    let playing = expect_snapshot(&mut stream).await;
    let playback = playing.current_playback.expect("current playback");
    assert_eq!(playback.title, "Daft Punk - One More Time");
    assert_eq!(playback.provider, "youtube");
    assert_eq!(playback.source_id, "A2VpR8HahKc");
    assert_eq!(playback.display_name.as_deref(), Some("Alice"));
    assert!(playing.pending_proposals.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_external_proposal_queues_soundcloud_source() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;
    join_and_approve(&server, &mut stream, "Alice").await;

    send_json(
        &mut stream,
        json!({
            "type": "submit_proposal",
            "title": "Daft Punk - Around the World",
            "provider": "soundcloud",
            "source_id": "254112221"
        }),
    )
    .await;
    let proposed = expect_snapshot(&mut stream).await;
    assert_eq!(proposed.pending_proposals.len(), 1);
    assert_eq!(
        proposed.pending_proposals[0].title,
        "Daft Punk - Around the World"
    );

    {
        let mut party = server.party.lock().expect("party");
        party.start_next_round().expect("round");
        let turn = party.next_turn().expect("turn").expect("turn exists");
        assert_eq!(turn.proposal.track.provider, "soundcloud");
        assert_eq!(turn.proposal.track.source_id, "254112221");
    }
    server.handle().notify_state_changed();
    let playing = expect_snapshot(&mut stream).await;
    let playback = playing.current_playback.expect("current playback");
    assert_eq!(playback.provider, "soundcloud");
    assert_eq!(playback.source_id, "254112221");

    // Legacy clients that omit `provider` still queue numeric SoundCloud ids correctly.
    send_json(
        &mut stream,
        json!({
            "type": "submit_proposal",
            "title": "Daft Punk - Voyager",
            "source_id": "254112005"
        }),
    )
    .await;
    let proposed = expect_snapshot(&mut stream).await;
    assert_eq!(proposed.pending_proposals.len(), 1);
    let proposal = &proposed.pending_proposals[0];
    assert_eq!(proposal.title, "Daft Punk - Voyager");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_manual_proposal_without_source_is_rejected() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;
    join_and_approve(&server, &mut stream, "Alice").await;

    for message in [
        json!({ "type": "submit_proposal", "title": "Manual One" }),
        json!({ "type": "submit_proposal", "title": "Manual Two", "source_id": "   " }),
        json!({ "type": "submit_proposal", "title": "Manual Three", "provider": "youtube" }),
    ] {
        send_json(&mut stream, message).await;
        assert_eq!(expect_error(&mut stream).await, "source_id is required");
    }
    let snapshot = server.party.lock().expect("party").snapshot();
    assert!(snapshot.pending_proposals.is_empty());
    assert!(snapshot.current_playback.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_external_proposal_validates_title_and_source_id() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;
    join_and_approve(&server, &mut stream, "Alice").await;

    let cases = [
        (
            json!({ "type": "submit_proposal", "source_id": "A2VpR8HahKc" }),
            "title is required",
        ),
        (
            json!({ "type": "submit_proposal", "title": "   ", "source_id": "A2VpR8HahKc" }),
            "title is required",
        ),
        (
            json!({
                "type": "submit_proposal",
                "title": "x".repeat(121),
                "source_id": "A2VpR8HahKc"
            }),
            "proposal title must contain 1..=120 characters",
        ),
        (
            json!({ "type": "submit_proposal", "title": "bad\ntitle", "source_id": "A2VpR8HahKc" }),
            "invalid proposal title",
        ),
        (
            json!({ "type": "submit_proposal", "title": "Valid", "source_id": "bad\nid" }),
            "invalid source id",
        ),
        (
            json!({ "type": "submit_proposal", "title": "Valid", "source_id": "x".repeat(257) }),
            "invalid source id",
        ),
        (
            json!({ "type": "submit_proposal", "title": "Valid", "source_id": 42 }),
            "invalid message",
        ),
        (
            json!({
                "type": "submit_proposal",
                "title": "Valid",
                "provider": "manual",
                "source_id": "A2VpR8HahKc"
            }),
            "unsupported media provider",
        ),
        (
            json!({ "type": "submit_proposal", "title": "No source" }),
            "source_id is required",
        ),
        (json!({ "type": "submit_proposal" }), "title is required"),
    ];
    for (message, expected) in cases {
        send_json(&mut stream, message).await;
        assert_eq!(expect_error(&mut stream).await, expected);
    }
    let snapshot = server.party.lock().expect("party").snapshot();
    assert!(snapshot.pending_proposals.is_empty());

    // Exactly 120 Unicode scalar values is the accepted maximum (clients truncate longer titles).
    let max_title = "é".repeat(120);
    send_json(
        &mut stream,
        json!({
            "type": "submit_proposal",
            "title": max_title,
            "provider": "soundcloud",
            "source_id": "123"
        }),
    )
    .await;
    let accepted = expect_snapshot(&mut stream).await;
    assert_eq!(accepted.pending_proposals.len(), 1);
    assert_eq!(
        accepted.pending_proposals[0].title.chars().count(),
        120,
        "120-char title must be accepted verbatim"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_pending_guest_external_proposal_is_rejected() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;

    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Bob" }),
    )
    .await;
    let joined = expect_snapshot(&mut stream).await;
    assert_eq!(joined.pending_joins.len(), 1);
    assert!(joined.members.is_empty());

    send_json(
        &mut stream,
        json!({
            "type": "submit_proposal",
            "title": "Too early",
            "source_id": "A2VpR8HahKc"
        }),
    )
    .await;
    let error = expect_error(&mut stream).await;
    assert!(error.contains("not an approved member"), "error: {error}");
    assert!(
        server
            .party
            .lock()
            .expect("party")
            .snapshot()
            .pending_proposals
            .is_empty()
    );
}

#[test]
fn screen_page_is_public_read_only_and_uses_session_and_playback_apis() {
    let server = TestServer::start();
    let mut response = server
        .agent
        .get(&server.url("/screen"))
        .call()
        .expect("GET /screen");
    assert_eq!(response.status(), 200);
    let headers = response.headers().clone();
    let content_type = headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    assert!(content_type.starts_with("text/html"));
    let csp = headers
        .get("content-security-policy")
        .and_then(|value| value.to_str().ok())
        .expect("CSP header");
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains("connect-src 'self'"));
    assert!(!csp.contains("http:") && !csp.contains("https:"));
    assert_eq!(
        headers
            .get("x-content-type-options")
            .and_then(|value| value.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        headers
            .get("referrer-policy")
            .and_then(|value| value.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        headers
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        headers
            .get("cross-origin-resource-policy")
            .and_then(|value| value.to_str().ok()),
        Some("same-origin")
    );
    assert!(headers.get("access-control-allow-origin").is_none());

    let body = response.body_mut().read_to_string().expect("screen body");
    assert!(body.contains("<!doctype html>"));
    assert!(body.contains("/api/session"), "session bootstrap");
    assert!(body.contains("/api/state"));
    assert!(body.contains("/api/playback"));
    assert!(body.contains("/api/presence"));
    assert!(body.contains("/api/invite"));
    assert!(body.contains("/api/thumbnail/"));
    assert!(body.contains("/api/lyrics/current"));
    assert!(body.contains("location.hash"));
    assert!(body.contains("new WebSocket"));
    assert!(body.contains("/ws"));
    assert!(body.contains("id=\"route-lan\"") || body.contains("route-lan"));
    assert!(body.contains("id=\"route-tunnel\"") || body.contains("route-tunnel"));
    assert!(
        !body.contains("selectedRoute: 'lan'"),
        "screen must not hardcode LAN as the default invite route"
    );
    assert!(
        body.contains("routePreference: 'auto'"),
        "route preference starts in automatic tunnel-first mode"
    );
    assert!(
        body.contains("function tunnelAvailable(invite)")
            && body.contains(
                "return Boolean(invite && invite.public_invite_url && invite.public_qr_svg);"
            ),
        "tunnel availability requires both the public URL and its QR SVG"
    );
    assert!(
        body.contains("function activeRoute()")
            && body.contains("if (!tunnelAvailable(state.invite)) return 'lan';")
            && body.contains("if (state.routePreference === 'lan') return 'lan';")
            && body.contains("return 'tunnel';"),
        "activeRoute must default to tunnel whenever available and fall back to LAN"
    );
    assert!(
        body.contains("var selected = activeRoute();"),
        "renderInvite must render the effective selected route"
    );
    assert!(
        body.contains(
            "if (activeRoute() === 'tunnel' && invite.public_invite_url) return invite.public_invite_url;"
        ),
        "copy/share must use the selected tunnel URL when tunnel is active"
    );
    assert!(
        body.contains("state.routePreference = 'lan';")
            && body.contains("state.routePreference = 'tunnel';"),
        "route toggle clicks must record explicit user choices"
    );
    let lan_btn_start = body.find("id=\"route-lan\"").expect("route-lan button");
    let lan_btn_end = body[lan_btn_start..].find('>').expect("route-lan tag end") + lan_btn_start;
    let lan_btn_tag = &body[lan_btn_start..=lan_btn_end];
    assert!(
        !lan_btn_tag.contains("is-active") && lan_btn_tag.contains("aria-pressed=\"false\""),
        "LAN button must not be hardcoded as active before invite state arrives: {lan_btn_tag}"
    );
    assert!(
        body.contains("el.routeTunnel.disabled = !hasTunnel;"),
        "Tunnel button is enabled only when both tunnel URL and QR are available"
    );
    assert!(
        body.contains("el.routeLan.disabled = false;"),
        "LAN remains available as fallback"
    );
    assert!(body.contains("copyInviteUrl"));
    assert!(body.contains("shareInviteUrl"));
    assert!(body.contains("navigator.clipboard"));
    assert!(body.contains("navigator.share"));
    assert!(body.contains("data:image/svg+xml"));
    assert!(body.contains("qr-frame"));
    assert!(body.contains("qr-img"));
    assert!(body.contains("stopFallbackPolling"));
    assert!(!body.contains("pollTimer"));
    assert!(body.contains("Up next"));
    assert!(body.contains("Scan to join"));
    assert!(body.contains("Join the party"));
    // Party screen layout: compact Now playing strip on top of the left column, lyrics take all
    // remaining left-column height, and Up next fills the right column.
    let main_rule_start = body
        .find("main {\n    display: grid;")
        .expect("main grid rule");
    let main_rule_end = body[main_rule_start..]
        .find('}')
        .expect("main grid rule end")
        + main_rule_start;
    let main_css = &body[main_rule_start..=main_rule_end];
    assert!(main_css.contains("grid-template-areas"));
    assert!(main_css.contains("\"hero queue\""));
    assert!(main_css.contains("\"lyrics queue\""));
    assert!(main_css.contains("\"invite queue\""));
    assert!(
        main_css.contains("grid-template-rows: auto minmax(0, 1fr) auto;"),
        "lyrics row must take all remaining height after compact hero and invite rows: {main_css}"
    );
    assert!(
        !main_css.contains("grid-template-rows: minmax(0, 1fr) auto auto;"),
        "hero must not own the flexible grid row ahead of lyrics"
    );
    let hero_rule_start = body.find("\n  .hero {\n").expect("hero rule");
    let hero_rule_end = body[hero_rule_start..].find('}').expect("hero rule end") + hero_rule_start;
    let hero_css = &body[hero_rule_start..=hero_rule_end];
    assert!(
        hero_css.contains("gap: clamp(6px, 0.7vh, 12px);")
            && hero_css.contains("padding: clamp(10px, 1.1vh, 16px) clamp(14px, 1.6vw, 24px);"),
        "hero must stay a compact auto-height strip: {hero_css}"
    );
    let art_rule_start = body.find("\n  .art {\n").expect("art rule");
    let art_rule_end = body[art_rule_start..].find('}').expect("art rule end") + art_rule_start;
    let art_css = &body[art_rule_start..=art_rule_end];
    assert!(
        art_css.contains("width: clamp(92px, min(12vw, 15vh), 190px);"),
        "hero artwork must be compact to leave vertical room for lyrics: {art_css}"
    );
    let title_rule_start = body.find("\n  .title {\n").expect("title rule");
    let title_rule_end =
        body[title_rule_start..].find('}').expect("title rule end") + title_rule_start;
    let title_css = &body[title_rule_start..=title_rule_end];
    assert!(
        title_css.contains("font-size: clamp(22px, min(3vw, 4.2vh), 54px);")
            && title_css.contains("-webkit-line-clamp: 2;"),
        "hero title must be compact: {title_css}"
    );
    assert!(
        body.contains(".wave { width: 100%; height: clamp(30px, 4vw, 58px); display: block; }"),
        "waveform height must be compact"
    );
    let lyrics_panel_start = body
        .find("\n  .lyrics-panel {\n")
        .expect("lyrics panel rule");
    let lyrics_panel_end = body[lyrics_panel_start..]
        .find('}')
        .expect("lyrics panel rule end")
        + lyrics_panel_start;
    let lyrics_panel_css = &body[lyrics_panel_start..=lyrics_panel_end];
    assert!(
        lyrics_panel_css.contains("height: 100%;") && lyrics_panel_css.contains("min-height: 0;"),
        "lyrics panel must stretch across the flexible grid row: {lyrics_panel_css}"
    );
    assert!(
        !lyrics_panel_css.contains("height: clamp(132px, 20vh, 204px);"),
        "lyrics panel must not use a short fixed desktop height cap"
    );
    assert!(
        !body.contains(".lyrics-panel.is-idle {\n    height: auto;"),
        "idle lyrics panel must stay expanded to fill the available height"
    );
    let lyrics_body_start = body.find("\n  .lyrics-body {\n").expect("lyrics body rule");
    let lyrics_body_end = body[lyrics_body_start..]
        .find('}')
        .expect("lyrics body rule end")
        + lyrics_body_start;
    let lyrics_body_css = &body[lyrics_body_start..=lyrics_body_end];
    assert!(
        lyrics_body_css.contains("flex: 1;")
            && lyrics_body_css.contains("min-height: 0;")
            && lyrics_body_css.contains("overflow-y: auto;"),
        "lyrics body must fill and scroll inside the panel: {lyrics_body_css}"
    );
    assert!(body.contains("class=\"invite-controls\""));
    assert!(body.contains(".invite-feedback:empty"));
    assert!(body.contains("id=\"lyrics-panel\""));
    assert!(body.contains("id=\"lyrics-lines\""));
    assert!(body.contains("id=\"lyrics-source\""));
    assert!(body.contains("id=\"like-badge\""));
    assert!(body.contains("like_count"));
    assert!(
        body.contains("class=\"brand-mark\" aria-hidden=\"true\""),
        "screen header must keep the accessible brand-mark wrapper"
    );
    assert!(body.contains("id=\"ppLogoBg\""));
    assert!(body.contains("id=\"ppLogoGlow\""));
    assert!(body.contains("id=\"ppLogoVinyl\""));
    assert!(body.contains("id=\"ppLogoLabel\""));
    assert_eq!(
        body.matches("id=\"ppLogoBg\"").count(),
        1,
        "inline logo gradient IDs must be unique"
    );
    assert!(
        !body.contains("M12 2.5a9.5 9.5 0 0 1 9.5 9.5"),
        "old simple circle-arc brand mark must be replaced"
    );
    assert!(body.contains("via '"));
    assert!(body.contains("LRCLIB"));
    assert!(body.contains("lyricsCache"));
    assert!(body.contains("lyricsKey"));
    assert!(body.contains("updateLyricsSync"));
    assert!(body.contains("renderLyrics"));
    assert!(body.contains("textContent"));
    let now_index = body.find("id=\"now-card\"").expect("now card");
    let lyrics_index = body.find("id=\"lyrics-panel\"").expect("lyrics panel");
    let invite_index = body
        .find("class=\"panel invite-panel\"")
        .expect("invite panel");
    let queue_index = body
        .find("class=\"panel queue-panel\"")
        .expect("queue panel");
    assert!(
        now_index < lyrics_index && lyrics_index < invite_index && invite_index < queue_index,
        "DOM order must stack Now playing -> Lyrics -> Scan to join -> Up next on narrow screens"
    );
    let side_block = &body[body.find("<aside class=\"side\">").expect("side column")..];
    let side_end = side_block.find("</aside>").expect("side end");
    let side_html = &side_block[..side_end];
    assert!(
        side_html.contains("queue-panel"),
        "side column holds Up next"
    );
    assert!(
        !side_html.contains("invite-panel"),
        "invite panel moved out of the right column"
    );
    let mobile_block = &body[body
        .find("@media (max-width: 920px)")
        .expect("narrow media")..];
    let mobile_css = &mobile_block[..mobile_block.find("\n  }\n").expect("narrow media end")];
    assert!(mobile_css.contains("\"hero\""));
    assert!(mobile_css.contains("\"lyrics\""));
    assert!(mobile_css.contains("\"invite\""));
    assert!(mobile_css.contains("\"queue\""));
    assert!(
        !mobile_css.contains("min-height: min(72vh, 680px)"),
        "mobile hero must not reserve most of the viewport height"
    );
    assert!(
        mobile_css.contains(".hero { min-height: 0; }"),
        "mobile hero stays auto-height and compact"
    );
    assert!(
        mobile_css.contains(".lyrics-panel { height: clamp(240px, 55vh, 600px); }"),
        "mobile lyrics panel must keep a generous share of the viewport"
    );
    assert!(
        !mobile_css.contains(".lyrics-panel.is-idle { height: auto; }"),
        "mobile idle lyrics panel must not collapse"
    );
    assert!(body.contains("peaks"));
    assert!(body.contains("drawWaveform"));
    assert!(
        body.contains("if (existing.ok)"),
        "TV screen reuses an existing session cookie before exchanging the token"
    );
    let reconnect_index = body.find("if (existing.ok)").expect("session reuse check");
    let session_index = body.find("/api/session").expect("session exchange");
    assert!(
        reconnect_index < session_index,
        "existing session check must run before token exchange"
    );
    assert!(
        !body.contains("/join#"),
        "TV screen must not display a raw invite URL"
    );
    assert!(
        !body.contains("/api/search"),
        "TV screen must not expose search or write actions"
    );
    assert!(!body.contains("img.hidden = true"));
    assert!(!body.contains("loading = 'lazy'"));
    assert!(!body.contains("loading=\"lazy\""));
    assert!(!body.contains("ping") && !body.contains("Ping"));
    assert!(!body.contains("http://"), "no external assets");
    assert!(!body.contains("https://"), "no external assets");
    assert!(!body.contains("cdn."), "no CDN references");
    assert!(!body.contains("innerHTML"));
}

struct PaginatedSearchProvider {
    page_calls: Mutex<Vec<(String, Option<String>, usize)>>,
    suggestion_calls: Mutex<Vec<(String, usize)>>,
}

impl GuestSearchProvider for PaginatedSearchProvider {
    fn search(&self, _query: &str, _limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        Err("search() should be bypassed by search_page()".to_owned())
    }

    fn search_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GuestSearchPage, String> {
        self.page_calls.lock().expect("page calls").push((
            query.to_owned(),
            cursor.map(str::to_owned),
            limit,
        ));
        let (results, next_cursor) = if cursor == Some("page-2") {
            (
                vec![GuestSearchItem {
                    provider: "soundcloud".to_owned(),
                    source_id: "123".to_owned(),
                    title: "Second page track".to_owned(),
                    author: Some("Artist".to_owned()),
                    duration_secs: Some(200),
                    thumbnail_url: Some("/api/thumbnail/soundcloud/123".to_owned()),
                }],
                None,
            )
        } else {
            (
                vec![GuestSearchItem {
                    provider: "youtube".to_owned(),
                    source_id: "A2VpR8HahKc".to_owned(),
                    title: "First page track".to_owned(),
                    author: Some("Daft Punk".to_owned()),
                    duration_secs: Some(321),
                    thumbnail_url: Some("/api/thumbnail/youtube/A2VpR8HahKc".to_owned()),
                }],
                Some("page-2".to_owned()),
            )
        };
        Ok(GuestSearchPage {
            results,
            next_cursor,
        })
    }

    fn suggestions(&self, query: &str, limit: usize) -> Result<Vec<String>, String> {
        self.suggestion_calls
            .lock()
            .expect("suggestion calls")
            .push((query.to_owned(), limit));
        Ok(vec![
            "daft punk one more time".to_owned(),
            "daft punk instant crush".to_owned(),
            "daft punk get lucky".to_owned(),
            "daft punk around the world".to_owned(),
            "daft punk harder better faster stronger".to_owned(),
            "daft punk aerodynamic".to_owned(),
            "daft punk veridis quo".to_owned(),
            "daft punk within".to_owned(),
            "daft punk too many".to_owned(),
        ])
    }
}

#[test]
fn search_pages_forward_cursor_and_include_thumbnails_plus_suggestions() {
    let provider = Arc::new(PaginatedSearchProvider {
        page_calls: Mutex::new(Vec::new()),
        suggestion_calls: Mutex::new(Vec::new()),
    });
    let server = TestServer::start_search(provider.clone());
    let cookie = server.create_session();

    let mut first = server.post_search(
        Some(&cookie),
        &json!({ "query": "  daft punk ", "cursor": "  " }),
    );
    assert_eq!(first.status(), 200);
    let body = json_body(&mut first);
    assert_eq!(body["results"][0]["provider"], "youtube");
    assert_eq!(
        body["results"][0]["thumbnail_url"],
        "/api/thumbnail/youtube/A2VpR8HahKc"
    );
    assert_eq!(body["next_cursor"], "page-2");

    let mut second = server.post_search(
        Some(&cookie),
        &json!({ "query": "daft punk", "cursor": "page-2" }),
    );
    assert_eq!(second.status(), 200);
    let body = json_body(&mut second);
    assert_eq!(body["results"][0]["provider"], "soundcloud");
    assert_eq!(body["results"][0]["source_id"], "123");
    assert!(body["next_cursor"].is_null());

    let mut third = server.post_search(Some(&cookie), &json!({ "query": "daft punk" }));
    assert_eq!(third.status(), 200);
    let _ = json_body(&mut third);

    assert_eq!(
        provider.page_calls.lock().expect("page calls").as_slice(),
        &[
            ("daft punk".to_owned(), None, 8),
            ("daft punk".to_owned(), Some("page-2".to_owned()), 8),
            ("daft punk".to_owned(), None, 8),
        ]
    );

    // Malformed or control-character cursors are rejected without calling the provider.
    let mut bad_cursor = server.post_search(
        Some(&cookie),
        &json!({ "query": "daft punk", "cursor": "bad\u{0007}cursor" }),
    );
    assert_eq!(bad_cursor.status(), 400);
    assert_eq!(json_body(&mut bad_cursor)["error"], "invalid search cursor");

    // Suggestions require a session, reject empty queries, and are capped to 8 items.
    let anonymous = server
        .agent
        .post(&server.url("/api/suggest"))
        .header("Content-Type", "application/json")
        .send(&json!({ "query": "daft" }).to_string())
        .expect("POST /api/suggest");
    assert_eq!(anonymous.status(), 401);

    let mut suggestions = server
        .agent
        .post(&server.url("/api/suggest"))
        .header("Content-Type", "application/json")
        .header("Cookie", &cookie)
        .send(&json!({ "query": "  daft  " }).to_string())
        .expect("POST /api/suggest");
    assert_eq!(suggestions.status(), 200);
    let body = json_body(&mut suggestions);
    let values = body["suggestions"].as_array().expect("suggestions array");
    assert_eq!(values.len(), 8);
    assert_eq!(values[0], "daft punk one more time");
    assert_eq!(
        provider
            .suggestion_calls
            .lock()
            .expect("suggestion calls")
            .as_slice(),
        &[("daft".to_owned(), 8)]
    );

    let empty = server
        .agent
        .post(&server.url("/api/suggest"))
        .header("Content-Type", "application/json")
        .header("Cookie", &cookie)
        .send(&json!({ "query": "   " }).to_string())
        .expect("POST /api/suggest empty");
    assert_eq!(empty.status(), 400);
}

struct FakeThumbnails;

impl GuestThumbnailProvider for FakeThumbnails {
    fn thumbnail(&self, provider: &str, source_id: &str) -> Result<Option<GuestThumbnail>, String> {
        if provider == "youtube" && source_id == "A2VpR8HahKc" {
            return Ok(Some(GuestThumbnail {
                content_type: "image/jpeg".to_owned(),
                bytes: vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3],
            }));
        }
        if provider == "soundcloud" && source_id == "123:456" {
            return Ok(Some(GuestThumbnail {
                content_type: "image/png".to_owned(),
                bytes: b"\x89PNG\r\n\x1a\n".to_vec(),
            }));
        }
        if source_id == "explode" {
            return Err("upstream failed for secret".to_owned());
        }
        Ok(None)
    }
}

#[test]
fn thumbnail_proxy_validates_provider_and_source_id_and_serves_images() {
    let server = TestServer::start_services(None, Some(Arc::new(FakeThumbnails)));

    let mut jpeg = server
        .agent
        .get(&server.url("/api/thumbnail/youtube/A2VpR8HahKc"))
        .call()
        .expect("GET thumbnail");
    assert_eq!(jpeg.status(), 200);
    assert_eq!(
        jpeg.headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("image/jpeg")
    );
    assert_eq!(
        jpeg.headers()
            .get("x-content-type-options")
            .and_then(|value| value.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        jpeg.headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("public, max-age=86400")
    );
    // Thumbnails must be embeddable from the Tauri WebView (tauri://localhost); all other routes
    // keep the same-origin policy.
    assert_eq!(
        jpeg.headers()
            .get("cross-origin-resource-policy")
            .and_then(|value| value.to_str().ok()),
        Some("cross-origin")
    );
    let page = server
        .agent
        .get(&server.url("/"))
        .call()
        .expect("GET guest page");
    assert_eq!(
        page.headers()
            .get("cross-origin-resource-policy")
            .and_then(|value| value.to_str().ok()),
        Some("same-origin")
    );
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut jpeg.body_mut().as_reader(), &mut bytes).expect("read bytes");
    assert_eq!(bytes, vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]);

    // Encoded colon in SoundCloud ids is accepted by the route validator.
    let png = server
        .agent
        .get(&server.url("/api/thumbnail/soundcloud/123%3A456"))
        .call()
        .expect("GET soundcloud thumbnail");
    assert_eq!(png.status(), 200);
    assert_eq!(
        png.headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("image/png")
    );
    assert_eq!(
        png.headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("public, max-age=86400")
    );
    assert_eq!(
        png.headers()
            .get("cross-origin-resource-policy")
            .and_then(|value| value.to_str().ok()),
        Some("cross-origin")
    );

    let mut unsupported = server
        .agent
        .get(&server.url("/api/thumbnail/spotify/abc"))
        .call()
        .expect("GET unsupported provider");
    assert_eq!(unsupported.status(), 400);
    assert_eq!(
        unsupported
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        unsupported
            .headers()
            .get("cross-origin-resource-policy")
            .and_then(|value| value.to_str().ok()),
        Some("cross-origin")
    );
    assert_eq!(
        json_body(&mut unsupported)["error"],
        "unsupported thumbnail provider"
    );

    let mut invalid_id = server
        .agent
        .get(&server.url("/api/thumbnail/youtube/bad%20id"))
        .call()
        .expect("GET invalid id");
    assert_eq!(invalid_id.status(), 400);
    assert_eq!(
        invalid_id
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(json_body(&mut invalid_id)["error"], "invalid source id");

    let mut missing = server
        .agent
        .get(&server.url("/api/thumbnail/youtube/missing"))
        .call()
        .expect("GET missing thumbnail");
    assert_eq!(missing.status(), 404);
    assert_eq!(
        missing
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(json_body(&mut missing)["error"], "thumbnail not found");

    let mut failing = server
        .agent
        .get(&server.url("/api/thumbnail/youtube/explode"))
        .call()
        .expect("GET failing thumbnail");
    assert_eq!(failing.status(), 502);
    assert_eq!(
        failing
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
    let error = json_body(&mut failing)["error"]
        .as_str()
        .expect("error string")
        .to_owned();
    assert!(error.contains("thumbnail unavailable"), "error: {error}");
    assert!(!error.contains("secret"), "provider details must be hidden");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_join_direct_ack_open_lobby_and_idempotent_rejoin() {
    let server = TestServer::start();
    server
        .party
        .lock()
        .expect("party")
        .set_join_policy(party_core::JoinPolicy::Open);
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;

    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let ack = expect_joined(&mut stream).await;
    assert_eq!(ack["pending"], false);
    assert_eq!(ack["role"], "member");
    assert_eq!(ack["display_name"], "Alice");
    let participant = ack["participant"]
        .as_str()
        .expect("participant id")
        .to_owned();
    let snapshot = expect_snapshot(&mut stream).await;
    assert_eq!(snapshot.members.len(), 1);
    assert_eq!(snapshot.members[0].participant.as_str(), participant);
    assert!(snapshot.pending_joins.is_empty());

    // The same session retrying join (for example after a reconnect) gets the same identity.
    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let retry_ack = expect_joined(&mut stream).await;
    assert_eq!(retry_ack["participant"], participant);
    assert_eq!(retry_ack["role"], "member");
    expect_snapshot(&mut stream).await;

    let mut me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me");
    assert_eq!(me.status(), 200);
    assert_eq!(json_body(&mut me)["participant"], participant);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_rejected_guest_can_rejoin_with_fresh_identity_and_ack() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;

    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let first_ack = expect_joined(&mut stream).await;
    let first_id = first_ack["participant"]
        .as_str()
        .expect("first participant")
        .to_owned();
    expect_snapshot(&mut stream).await;

    server
        .party
        .lock()
        .expect("party")
        .reject_join(&party_core::ParticipantId::new(first_id.clone()))
        .expect("reject");
    server.handle().notify_state_changed();
    let after_reject = expect_snapshot(&mut stream).await;
    assert!(after_reject.pending_joins.is_empty());
    assert!(after_reject.members.is_empty());

    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let second_ack = expect_joined(&mut stream).await;
    let second_id = second_ack["participant"]
        .as_str()
        .expect("second participant")
        .to_owned();
    assert_ne!(second_id, first_id, "re-join must receive a fresh identity");
    assert_eq!(second_ack["pending"], true);
    assert_eq!(second_ack["role"], "pending");
    let snapshot = expect_snapshot(&mut stream).await;
    assert_eq!(snapshot.pending_joins.len(), 1);
    assert_eq!(snapshot.pending_joins[0].participant.as_str(), second_id);

    let mut me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me");
    assert_eq!(me.status(), 200);
    assert_eq!(json_body(&mut me)["participant"], second_id);
}

#[test]
fn guest_pages_keep_autocomplete_and_join_queue_until_open() {
    let server = TestServer::start();
    let mut guest = server.agent.get(&server.url("/")).call().expect("guest");
    let body = guest.body_mut().read_to_string().expect("guest body");
    // Autocomplete regression guards (Master has its own svelte-check/build coverage).
    assert!(body.contains("/api/suggest"));
    assert!(body.contains("scheduleSuggestions"));
    // Join must queue actions until the WebSocket is OPEN and recover identity from /api/me
    // instead of matching display names in snapshots.
    assert!(body.contains("state.outbound"));
    assert!(body.contains("flushOutbound"));
    assert!(body.contains("truncateProposalTitle"));
    assert!(body.contains("MAX_PROPOSAL_TITLE_CHARS = 120"));
    assert!(body.contains("message.type === 'joined'"));
    assert!(!body.contains("members[i].display_name === wanted"));
    assert!(body.contains("safe-area-inset-bottom"));
    assert!(body.contains("prefers-reduced-motion") || body.contains("reduced-motion"));

    let mut screen = server
        .agent
        .get(&server.url("/screen"))
        .call()
        .expect("screen");
    let screen_body = screen.body_mut().read_to_string().expect("screen body");
    assert!(screen_body.contains("[hidden] { display: none !important; }"));
    assert!(screen_body.contains("fullscreen"));

    // Regression: unescaped apostrophes in single-quoted strings broke the entire guest and TV
    // scripts in browsers. If Node is available, let its parser validate both embedded scripts.
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok()
    {
        for (name, html) in [("guest", body.as_str()), ("screen", screen_body.as_str())] {
            let script = html
                .split_once("<script>")
                .and_then(|(_, rest)| rest.rsplit_once("</script>"))
                .map(|(script, _)| script)
                .expect("embedded script block");
            let path =
                std::env::temp_dir().join(format!("party-player-{}-{name}.js", std::process::id()));
            std::fs::write(&path, script).expect("write script");
            let output = std::process::Command::new("node")
                .arg("--check")
                .arg(&path)
                .output()
                .expect("run node --check");
            let _ = std::fs::remove_file(&path);
            assert!(
                output.status.success(),
                "{name} embedded script has a syntax error:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}

#[test]
fn thumbnail_endpoint_returns_404_when_no_provider_is_configured() {
    let server = TestServer::start();
    let mut response = server
        .agent
        .get(&server.url("/api/thumbnail/youtube/A2VpR8HahKc"))
        .call()
        .expect("GET thumbnail");
    assert_eq!(response.status(), 404);
    assert_eq!(
        response
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(json_body(&mut response)["error"], "thumbnail not found");
}

type FakeLyricsBehavior =
    dyn Fn(&str, &str, &str, Option<f64>) -> Result<Option<GuestLyrics>, String> + Send + Sync;
type LyricsCall = (String, String, String, Option<f64>);

struct FakeLyricsProvider {
    calls: Mutex<Vec<LyricsCall>>,
    behavior: Box<FakeLyricsBehavior>,
}

impl FakeLyricsProvider {
    fn new(
        behavior: impl Fn(&str, &str, &str, Option<f64>) -> Result<Option<GuestLyrics>, String>
        + Send
        + Sync
        + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            behavior: Box::new(behavior),
        })
    }

    fn calls(&self) -> Vec<(String, String, String, Option<f64>)> {
        self.calls.lock().expect("lyrics calls").clone()
    }
}

impl GuestLyricsProvider for FakeLyricsProvider {
    fn lyrics(
        &self,
        provider: &str,
        source_id: &str,
        title: &str,
        duration_secs: Option<f64>,
    ) -> Result<Option<GuestLyrics>, String> {
        self.calls.lock().expect("lyrics calls").push((
            provider.to_owned(),
            source_id.to_owned(),
            title.to_owned(),
            duration_secs,
        ));
        (self.behavior)(provider, source_id, title, duration_secs)
    }
}

fn sample_lyrics() -> GuestLyrics {
    GuestLyrics {
        status: "synced".to_owned(),
        source: "LRCLIB".to_owned(),
        track_name: Some("One More Time".to_owned()),
        artist_name: Some("Daft Punk".to_owned()),
        lines: vec![
            GuestLyricsLine {
                time_secs: Some(1.0),
                text: "One more time".to_owned(),
            },
            GuestLyricsLine {
                time_secs: Some(3.5),
                text: "We're gonna celebrate".to_owned(),
            },
        ],
    }
}

fn queue_playing_track(party: &SharedParty, provider: &str, source_id: &str, title: &str) {
    let mut party = party.lock().expect("party");
    let participant = party
        .snapshot()
        .members
        .first()
        .expect("approved member")
        .participant
        .clone();
    party
        .submit_external_proposal(&participant, title, provider, source_id)
        .expect("proposal");
    party.next_turn().expect("turn").expect("turn exists");
}

#[test]
fn lyrics_current_requires_valid_session_cookie() {
    let provider = FakeLyricsProvider::new(|_, _, _, _| Ok(Some(sample_lyrics())));
    let server = TestServer::start_lyrics(provider.clone());

    let mut anonymous = server.lyrics_current(None);
    assert_eq!(anonymous.status(), 401);
    assert_eq!(
        anonymous
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body = json_body(&mut anonymous);
    assert_eq!(body["ok"], false);
    assert!(body["error"].is_string());
    assert!(body.get("status").is_none());
    assert!(body.get("lines").is_none());

    let mut bogus = server.lyrics_current(Some("pp_session=ffffffffffffffffffffffffffffffff"));
    assert_eq!(bogus.status(), 401);
    assert_eq!(json_body(&mut bogus)["ok"], false);
    assert!(provider.calls().is_empty());
}

#[test]
fn lyrics_current_returns_lyrics_for_current_track_and_ignores_query_params() {
    let provider = FakeLyricsProvider::new(|provider, source_id, title, duration| {
        assert_eq!(provider, "youtube");
        assert_eq!(source_id, "A2VpR8HahKc");
        assert_eq!(title, "Daft Punk - One More Time");
        assert_eq!(duration, Some(200.0));
        Ok(Some(sample_lyrics()))
    });
    let server = TestServer::start_lyrics(provider.clone());
    let cookie = server.create_session();

    // Without a current track the endpoint is 404 and the provider is not called.
    let mut no_track = server.lyrics_current(Some(&cookie));
    assert_eq!(no_track.status(), 404);
    let body = json_body(&mut no_track);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "no track is currently playing");
    assert!(provider.calls().is_empty());

    start_playing_track(
        &server.party,
        "youtube",
        "A2VpR8HahKc",
        "Daft Punk - One More Time",
    );
    server.handle().set_playback(GuestPlaybackView {
        playing: true,
        duration_secs: Some(200.0),
        ..GuestPlaybackView::default()
    });

    // Client-supplied provider/title/source_id query parameters are ignored: the current track
    // from the server-side snapshot is authoritative.
    let mut response = server
        .agent
        .get(&server.url("/api/lyrics/current?provider=soundcloud&source_id=evil&title=evil"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET lyrics");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    assert_eq!(
        response
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        response
            .headers()
            .get("x-content-type-options")
            .and_then(|value| value.to_str().ok()),
        Some("nosniff")
    );
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );
    let body = json_body(&mut response);
    let lyrics: GuestLyrics = serde_json::from_value(body.clone()).expect("lyrics JSON");
    assert_eq!(lyrics, sample_lyrics());
    assert_eq!(body["status"], "synced");
    assert_eq!(body["source"], "LRCLIB");
    assert_eq!(body["lines"][0]["time_secs"], 1.0);
    assert_eq!(body["lines"][0]["text"], "One more time");
    assert_eq!(
        provider.calls(),
        vec![(
            "youtube".to_owned(),
            "A2VpR8HahKc".to_owned(),
            "Daft Punk - One More Time".to_owned(),
            Some(200.0)
        )]
    );
}

#[test]
fn lyrics_current_handles_no_provider_not_found_and_provider_errors() {
    // No provider configured: 503 JSON.
    let no_provider = TestServer::start();
    let cookie = no_provider.create_session();
    start_playing_track(&no_provider.party, "youtube", "A2VpR8HahKc", "Some Track");
    let mut unavailable = no_provider.lyrics_current(Some(&cookie));
    assert_eq!(unavailable.status(), 503);
    assert_eq!(
        unavailable
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body = json_body(&mut unavailable);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "lyrics are not configured");
    assert!(body.get("status").is_none());

    let provider = FakeLyricsProvider::new(|_, source_id, _, _| match source_id {
        "none" => Ok(None),
        "notfound" => Ok(Some(GuestLyrics {
            status: "not_found".to_owned(),
            source: "LRCLIB".to_owned(),
            track_name: None,
            artist_name: None,
            lines: Vec::new(),
        })),
        "instrumental" => Ok(Some(GuestLyrics {
            status: "instrumental".to_owned(),
            source: "LRCLIB".to_owned(),
            track_name: Some("Instrumental Track".to_owned()),
            artist_name: Some("Artist".to_owned()),
            lines: Vec::new(),
        })),
        "explode" => Err("upstream failed for secret token".to_owned()),
        "blank" => Err(" \n\t ".to_owned()),
        _ => Ok(Some(sample_lyrics())),
    });
    let server = TestServer::start_lyrics(provider.clone());
    let cookie = server.create_session();

    // Ok(None) maps to a 404 JSON error.
    start_playing_track(&server.party, "youtube", "none", "No Match Track");
    let mut missing = server.lyrics_current(Some(&cookie));
    assert_eq!(missing.status(), 404);
    let body = json_body(&mut missing);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "lyrics not found");

    // A provider "not_found" result is a normal 200 payload with status not_found.
    queue_playing_track(&server.party, "youtube", "notfound", "Missing Lyrics Track");
    let mut not_found = server.lyrics_current(Some(&cookie));
    assert_eq!(not_found.status(), 200);
    let body = json_body(&mut not_found);
    assert_eq!(body["status"], "not_found");
    assert_eq!(body["source"], "LRCLIB");
    assert_eq!(body["lines"], json!([]));

    // Instrumental results pass through with no lines.
    queue_playing_track(
        &server.party,
        "soundcloud",
        "instrumental",
        "Instrumental Track",
    );
    let mut instrumental = server.lyrics_current(Some(&cookie));
    assert_eq!(instrumental.status(), 200);
    let body = json_body(&mut instrumental);
    assert_eq!(body["status"], "instrumental");
    assert_eq!(body["track_name"], "Instrumental Track");
    assert_eq!(body["lines"], json!([]));

    // Provider errors are reported as a safe, generic 502.
    for (source_id, title) in [("explode", "Secret Track"), ("blank", "Blank Track")] {
        queue_playing_track(&server.party, "youtube", source_id, title);
        let mut failing = server.lyrics_current(Some(&cookie));
        assert_eq!(failing.status(), 502);
        assert_eq!(
            failing
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        assert_eq!(
            failing
                .headers()
                .get("cache-control")
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
        let body = json_body(&mut failing);
        assert_eq!(body["ok"], false);
        assert_eq!(body["error"], "lyrics unavailable");
        let serialized = body.to_string();
        assert!(!serialized.contains("secret"), "provider details leaked");
        assert!(!serialized.contains("upstream"));
    }
    assert_eq!(provider.calls().len(), 5);
}

#[test]
fn playback_endpoint_requires_session_and_returns_guest_safe_fields() {
    let server = TestServer::start();
    server.handle().set_playback(GuestPlaybackView {
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(42.5),
        duration_secs: Some(200.0),
        prepare_progress: None,
        peaks: vec![0.0, 0.25, 0.75, 1.0],
    });

    let anonymous = server
        .agent
        .get(&server.url("/api/playback"))
        .call()
        .expect("GET playback anon");
    assert_eq!(anonymous.status(), 401);

    let cookie = server.create_session();
    let mut response = server
        .agent
        .get(&server.url("/api/playback"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET playback");
    assert_eq!(response.status(), 200);
    let body = json_body(&mut response);
    assert_eq!(body["playing"], true);
    assert_eq!(body["paused"], false);
    assert_eq!(body["preparing"], false);
    assert_eq!(body["position_secs"], 42.5);
    assert_eq!(body["duration_secs"], 200.0);
    assert!(body["prepare_progress"].is_null());
    assert_eq!(body["peaks"], json!([0.0, 0.25, 0.75, 1.0]));
    assert!(body.get("path").is_none());
    assert!(body.get("volume").is_none());

    // Older payloads without `peaks` deserialize with an empty waveform.
    let legacy: GuestPlaybackView = serde_json::from_value(json!({
        "playing": false,
        "paused": false,
        "preparing": false,
        "position_secs": null,
        "duration_secs": null,
        "prepare_progress": null
    }))
    .expect("legacy playback view");
    assert!(legacy.peaks.is_empty());
    let defaulted = serde_json::to_value(GuestPlaybackView::default()).expect("serialize default");
    assert_eq!(defaulted["peaks"], json!([]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_exchange_reuses_valid_cookie_and_me_reports_participant() {
    let server = TestServer::start();

    // /api/me requires a valid session cookie.
    let mut anonymous = server
        .agent
        .get(&server.url("/api/me"))
        .call()
        .expect("GET /api/me anon");
    assert_eq!(anonymous.status(), 401);
    assert_eq!(json_body(&mut anonymous)["ok"], false);

    // A fresh session has no participant yet.
    let cookie = server.create_session();
    let mut me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me");
    assert_eq!(me.status(), 200);
    assert_eq!(json_body(&mut me), json!({ "participant": null }));

    // Join via WebSocket and approve; /api/me reports the session's participant.
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;
    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let joined = expect_snapshot(&mut stream).await;
    let alice = joined.pending_joins[0].participant.clone();
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&alice)
        .expect("approve");
    server.handle().notify_state_changed();
    expect_snapshot(&mut stream).await;

    let mut me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me after join");
    assert_eq!(me.status(), 200);
    assert_eq!(json_body(&mut me), json!({ "participant": alice.as_str() }));

    // Re-exchanging a valid token with the existing cookie reuses the session: 200, no
    // Set-Cookie and the participant mapping is preserved.
    let mut reused = server
        .agent
        .post(&server.url("/api/session"))
        .header("Content-Type", "application/json")
        .header("Cookie", &cookie)
        .send(&json!({ "token": server.token }).to_string())
        .expect("POST /api/session reuse");
    assert_eq!(reused.status(), 200);
    assert_eq!(json_body(&mut reused), json!({ "ok": true }));
    assert!(
        reused.headers().get("set-cookie").is_none(),
        "reusing a valid session must not overwrite the cookie"
    );
    let mut me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me after reuse");
    assert_eq!(json_body(&mut me), json!({ "participant": alice.as_str() }));

    // An invalid token is still rejected even with a valid session cookie, without touching it.
    let mut wrong = server.token.clone().into_bytes();
    wrong[0] = if wrong[0] == b'0' { b'1' } else { b'0' };
    let wrong = String::from_utf8(wrong).expect("utf8");
    let mut rejected = server
        .agent
        .post(&server.url("/api/session"))
        .header("Content-Type", "application/json")
        .header("Cookie", &cookie)
        .send(&json!({ "token": wrong }).to_string())
        .expect("POST /api/session bad token");
    assert_eq!(rejected.status(), 401);
    assert!(rejected.headers().get("set-cookie").is_none());
    assert_eq!(json_body(&mut rejected)["error"], "invalid invite token");
    let mut me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me after rejected reuse");
    assert_eq!(json_body(&mut me), json!({ "participant": alice.as_str() }));

    // An unknown cookie is not reused: a fresh session cookie is issued instead.
    let fresh = server
        .agent
        .post(&server.url("/api/session"))
        .header("Content-Type", "application/json")
        .header("Cookie", "pp_session=ffffffffffffffffffffffffffffffff")
        .send(&json!({ "token": server.token }).to_string())
        .expect("POST /api/session bogus cookie");
    assert_eq!(fresh.status(), 200);
    let new_cookie = fresh
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .expect("new session Set-Cookie")
        .to_owned();
    assert!(new_cookie.starts_with("pp_session="));
    assert!(!new_cookie.contains("ffffffffffffffffffffffffffffffff"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn guest_refresh_with_cookie_and_token_keeps_membership_for_proposal_and_skip() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;
    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let joined = expect_snapshot(&mut stream).await;
    let alice = joined.pending_joins[0].participant.clone();
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&alice)
        .expect("approve");
    server.handle().notify_state_changed();
    expect_snapshot(&mut stream).await;
    // Simulate closing the tab: the browser keeps the session cookie (sessionStorage may be
    // cleared, so identity must be recoverable from /api/me).
    drop(stream);

    // Reload with the invite token still in the URL: startup checks /api/state and /api/me and
    // may re-POST /api/session; none of these may reset the session or participant.
    let mut state_response = server.state(Some(&cookie));
    assert_eq!(state_response.status(), 200);
    let _ = json_body(&mut state_response);
    let mut me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me");
    assert_eq!(json_body(&mut me), json!({ "participant": alice.as_str() }));
    let reused = server
        .agent
        .post(&server.url("/api/session"))
        .header("Content-Type", "application/json")
        .header("Cookie", &cookie)
        .send(&json!({ "token": server.token }).to_string())
        .expect("POST /api/session with token still in URL");
    assert_eq!(reused.status(), 200);
    assert!(reused.headers().get("set-cookie").is_none());

    // New WebSocket with the same cookie is still the approved member.
    let mut refreshed = connect_ws(server.port(), &cookie).await;
    let snapshot = expect_snapshot(&mut refreshed).await;
    assert_eq!(snapshot.members.len(), 1);
    assert_eq!(snapshot.members[0].participant, alice);

    send_json(
        &mut refreshed,
        json!({
            "type": "submit_proposal",
            "title": "Daft Punk - One More Time",
            "source_id": "A2VpR8HahKc"
        }),
    )
    .await;
    let proposed = expect_snapshot(&mut refreshed).await;
    assert_eq!(proposed.pending_proposals.len(), 1);
    assert_eq!(proposed.pending_proposals[0].participant, alice);

    {
        let mut party = server.party.lock().expect("party");
        party.start_next_round().expect("round");
        party.next_turn().expect("turn").expect("turn exists");
    }
    server.handle().notify_state_changed();
    expect_snapshot(&mut refreshed).await;
    server.handle().set_playback(GuestPlaybackView {
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(45.0),
        duration_secs: Some(180.0),
        prepare_progress: None,
        peaks: vec![0.2, 0.9, 0.4, 0.1],
    });

    send_json(&mut refreshed, json!({ "type": "request_skip" })).await;
    let skipped = expect_snapshot(&mut refreshed).await;
    let skip = skipped.skip.as_ref().expect("skip view");
    assert_eq!(skip.outcome, VoteOutcome::Passed);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(skip.eligible_voters, 1);

    // Opening /screen with the same cookie only reads state and keeps the guest session intact.
    let mut screen_state = server.state(Some(&cookie));
    assert_eq!(screen_state.status(), 200);
    let _ = json_body(&mut screen_state);
    let mut me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me after screen");
    assert_eq!(json_body(&mut me), json!({ "participant": alice.as_str() }));
}

#[test]
fn qr_endpoint_requires_session_and_serves_svg() {
    let server = TestServer::start();

    let anonymous = server
        .agent
        .get(&server.url("/api/qr"))
        .call()
        .expect("GET /api/qr anon");
    assert_eq!(anonymous.status(), 401);

    let cookie = server.create_session();
    let mut response = server
        .agent
        .get(&server.url("/api/qr"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/qr");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("image/svg+xml")
    );
    let body = response.body_mut().read_to_string().expect("qr svg");
    assert!(body.contains("<svg"));
    assert_eq!(body, server.info().qr_svg);
}

#[test]
fn invite_endpoint_requires_session_and_reflects_public_tunnel_url_and_qr() {
    let server = TestServer::start();

    let mut anonymous = server
        .agent
        .get(&server.url("/api/invite"))
        .call()
        .expect("GET /api/invite anon");
    assert_eq!(anonymous.status(), 401);
    assert_eq!(
        anonymous
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    assert_eq!(json_body(&mut anonymous)["ok"], false);

    let cookie = server.create_session();
    let fetch_invite = || {
        let mut response = server
            .agent
            .get(&server.url("/api/invite"))
            .header("Cookie", &cookie)
            .call()
            .expect("GET /api/invite");
        assert_eq!(response.status(), 200);
        let invite: GuestInviteView =
            serde_json::from_value(json_body(&mut response)).expect("invite JSON");
        invite
    };

    let initial = fetch_invite();
    assert_eq!(initial.lan_invite_url, server.info().invite_url);
    assert_eq!(initial.lan_qr_svg, server.info().qr_svg);
    assert!(initial.lan_qr_svg.contains("<svg"));
    assert_eq!(initial.public_invite_url, None);
    assert_eq!(initial.public_qr_svg, None);
    assert_eq!(initial, server.handle().invite());

    let public_url = "https://party.example.test/join#public-token";
    server
        .handle()
        .set_public_invite_url(Some(public_url.to_owned()));
    let with_tunnel = fetch_invite();
    assert_eq!(with_tunnel.lan_invite_url, server.info().invite_url);
    assert_eq!(with_tunnel.lan_qr_svg, server.info().qr_svg);
    assert_eq!(with_tunnel.public_invite_url.as_deref(), Some(public_url));
    let public_qr = with_tunnel
        .public_qr_svg
        .as_deref()
        .expect("public tunnel QR svg");
    assert!(public_qr.contains("<svg"));
    assert_eq!(public_qr, qr_svg(public_url).expect("public QR"));
    assert_eq!(with_tunnel, server.handle().invite());

    server.handle().set_public_invite_url(None);
    let cleared = fetch_invite();
    assert_eq!(cleared.lan_invite_url, server.info().invite_url);
    assert_eq!(cleared.lan_qr_svg, server.info().qr_svg);
    assert_eq!(cleared.public_invite_url, None);
    assert_eq!(cleared.public_qr_svg, None);
    assert_eq!(cleared, server.handle().invite());
}

struct GuestConn {
    cookie: String,
    stream: WsStream,
    participant: party_core::ParticipantId,
}

async fn connect_guests(server: &TestServer, names: &[&str]) -> Vec<GuestConn> {
    let mut guests: Vec<GuestConn> = Vec::new();
    for name in names {
        let cookie = server.create_session();
        let mut stream = connect_ws(server.port(), &cookie).await;
        expect_snapshot(&mut stream).await;
        send_json(&mut stream, json!({ "type": "join", "display_name": name })).await;
        let own = expect_snapshot(&mut stream).await;
        let participant = own
            .pending_joins
            .iter()
            .find(|pending| pending.display_name == *name)
            .expect("pending join snapshot")
            .participant
            .clone();
        for guest in &mut guests {
            expect_snapshot(&mut guest.stream).await;
        }
        guests.push(GuestConn {
            cookie,
            stream,
            participant,
        });
    }
    {
        let mut party = server.party.lock().expect("party");
        for guest in &guests {
            party
                .approve_join(&guest.participant)
                .expect("approve guest");
        }
    }
    server.handle().notify_state_changed();
    for guest in &mut guests {
        expect_snapshot(&mut guest.stream).await;
    }
    guests
}

async fn send_and_expect_all(
    guests: &mut [GuestConn],
    actor: usize,
    message: Value,
) -> PartySnapshot {
    send_json(&mut guests[actor].stream, message).await;
    let mut last = None;
    for guest in guests.iter_mut() {
        last = Some(expect_snapshot(&mut guest.stream).await);
    }
    last.expect("at least one guest snapshot")
}

async fn start_playback(server: &TestServer, guests: &mut [GuestConn], title: &str) {
    send_and_expect_all(
        guests,
        0,
        json!({
            "type": "submit_proposal",
            "title": title,
            "source_id": "A2VpR8HahKc"
        }),
    )
    .await;
    {
        let mut party = server.party.lock().expect("party");
        party.start_next_round().expect("round");
        party.next_turn().expect("turn").expect("turn exists");
    }
    server.handle().notify_state_changed();
    for guest in guests.iter_mut() {
        expect_snapshot(&mut guest.stream).await;
    }
}

fn set_playback(server: &TestServer, position_secs: f64, peaks: Vec<f32>) {
    server.handle().set_playback(GuestPlaybackView {
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(position_secs),
        duration_secs: Some(240.0),
        prepare_progress: None,
        peaks,
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_skip_opens_auto_votes_and_requires_strict_majority() {
    let server = TestServer::start();
    let mut guests = connect_guests(&server, &["Alice", "Bob", "Carol"]).await;
    start_playback(&server, &mut guests, "Track One").await;

    // Opening a skip vote succeeds immediately at elapsed 0: there is no grace period.
    set_playback(&server, 0.0, vec![0.1, 0.8, 0.4, 0.2]);

    // Approved guest request_skip opens the motion and auto-votes Yes (1 of 3: open).
    let first = send_and_expect_all(&mut guests, 0, json!({ "type": "request_skip" })).await;
    let skip = first.skip.as_ref().expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(skip.no_votes, 0);
    assert_eq!(skip.votes_cast, 1);
    assert_eq!(skip.eligible_voters, 3);
    assert_eq!(skip.outcome, VoteOutcome::Open);

    // Requesting skip again after already voting returns a friendly error and changes nothing.
    send_json(&mut guests[0].stream, json!({ "type": "request_skip" })).await;
    let already = expect_error(&mut guests[0].stream).await;
    assert!(already.contains("already voted"), "error: {already}");
    assert_eq!(
        server
            .party
            .lock()
            .expect("party")
            .snapshot()
            .skip
            .as_ref()
            .expect("skip view")
            .yes_votes,
        1
    );

    // A second guest's request_skip casts Yes: 2 of 3 passes (strict majority > 50%).
    let second = send_and_expect_all(&mut guests, 1, json!({ "type": "request_skip" })).await;
    let skip = second.skip.as_ref().expect("skip view");
    assert!(!skip.open);
    assert_eq!(skip.outcome, VoteOutcome::Passed);
    assert_eq!(skip.yes_votes, 2);
    assert_eq!(skip.no_votes, 0);
    assert_eq!(skip.votes_cast, 2);
    assert_eq!(skip.eligible_voters, 3);

    // A closed motion for the same playback is never reopened by a guest request_skip.
    send_json(&mut guests[2].stream, json!({ "type": "request_skip" })).await;
    let closed = expect_error(&mut guests[2].stream).await;
    assert!(closed.contains("closed"), "error: {closed}");
    let snapshot = server.party.lock().expect("party").snapshot();
    let skip = snapshot.skip.as_ref().expect("skip view");
    assert_eq!(skip.outcome, VoteOutcome::Passed);
    assert_eq!(skip.yes_votes, 2);
    assert_eq!(skip.votes_cast, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_skip_absence_keeps_track_and_existing_no_vote_rejects() {
    let server = TestServer::start();
    let mut guests = connect_guests(&server, &["Alice", "Bob"]).await;
    start_playback(&server, &mut guests, "Track Two").await;
    set_playback(&server, 45.0, vec![]);

    // 1 yes out of 2 eligible does not pass; the missing vote keeps the motion open.
    let first = send_and_expect_all(&mut guests, 0, json!({ "type": "request_skip" })).await;
    let skip = first.skip.as_ref().expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.outcome, VoteOutcome::Open);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(skip.no_votes, 0);
    assert_eq!(skip.eligible_voters, 2);

    tokio::time::sleep(Duration::from_millis(50)).await;
    let still_open = server.party.lock().expect("party").snapshot();
    let skip = still_open.skip.as_ref().expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.outcome, VoteOutcome::Open);

    // Ballots are final: the existing vote action cannot overwrite Alice's Yes.
    send_json(
        &mut guests[0].stream,
        json!({ "type": "vote", "choice": "no" }),
    )
    .await;
    let already = expect_error(&mut guests[0].stream).await;
    assert!(already.contains("already voted"), "error: {already}");
    assert_eq!(
        server
            .party
            .lock()
            .expect("party")
            .snapshot()
            .skip
            .as_ref()
            .expect("skip view")
            .no_votes,
        0
    );

    // The existing vote action with `no` rejects the motion (absence would have kept it too).
    let rejected =
        send_and_expect_all(&mut guests, 1, json!({ "type": "vote", "choice": "no" })).await;
    let skip = rejected.skip.as_ref().expect("skip view");
    assert!(!skip.open);
    assert_eq!(skip.outcome, VoteOutcome::Rejected);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(skip.no_votes, 1);
    assert_eq!(skip.votes_cast, 2);

    // No reopen after the final outcome, even from a different guest or the voter.
    for index in [0, 1] {
        send_json(&mut guests[index].stream, json!({ "type": "request_skip" })).await;
        let closed = expect_error(&mut guests[index].stream).await;
        assert!(closed.contains("closed"), "error: {closed}");
    }
    let snapshot = server.party.lock().expect("party").snapshot();
    let skip = snapshot.skip.as_ref().expect("skip view");
    assert_eq!(skip.outcome, VoteOutcome::Rejected);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(skip.no_votes, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_skip_requires_approved_member_and_current_playback() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;

    // Not joined.
    send_json(&mut stream, json!({ "type": "request_skip" })).await;
    assert_eq!(expect_error(&mut stream).await, "not joined");

    // Pending join is rejected with a clear not-yet-approved error.
    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Pending" }),
    )
    .await;
    let joined = expect_snapshot(&mut stream).await;
    let participant = joined.pending_joins[0].participant.clone();
    send_json(&mut stream, json!({ "type": "request_skip" })).await;
    let pending = expect_error(&mut stream).await;
    assert!(pending.contains("pending approval"), "error: {pending}");
    assert!(
        pending.contains("not an approved member"),
        "error: {pending}"
    );
    assert!(
        server
            .party
            .lock()
            .expect("party")
            .snapshot()
            .skip
            .is_none()
    );

    // Approved guest with no current playback.
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&participant)
        .expect("approve");
    server.handle().notify_state_changed();
    expect_snapshot(&mut stream).await;

    send_json(&mut stream, json!({ "type": "request_skip" })).await;
    assert_eq!(
        expect_error(&mut stream).await,
        "no track is currently playing"
    );
    assert!(
        server
            .party
            .lock()
            .expect("party")
            .snapshot()
            .skip
            .is_none()
    );

    // The existing vote action also rejects when there is no playback.
    send_json(&mut stream, json!({ "type": "vote", "choice": "no" })).await;
    let error = expect_error(&mut stream).await;
    assert!(
        error.contains("no track is currently playing"),
        "error: {error}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_toggle_like_updates_current_playback_and_broadcasts_snapshot() {
    let server = TestServer::start();
    let mut guests = connect_guests(&server, &["Alice", "Bob"]).await;

    // No current playback: like toggle is rejected and nothing changes.
    send_json(&mut guests[0].stream, json!({ "type": "toggle_like" })).await;
    assert_eq!(
        expect_error(&mut guests[0].stream).await,
        "no track is playing"
    );

    // A session that has not joined cannot like a playing track.
    start_playback(&server, &mut guests, "Liked Track").await;
    let stranger_cookie = server.create_session();
    let mut stranger = connect_ws(server.port(), &stranger_cookie).await;
    expect_snapshot(&mut stranger).await;
    send_json(&mut stranger, json!({ "type": "toggle_like" })).await;
    assert_eq!(expect_error(&mut stranger).await, "not joined");
    {
        let snapshot = server.party.lock().expect("party").snapshot();
        let playback = snapshot.current_playback.as_ref().expect("playback");
        assert_eq!(playback.like_count, 0);
        assert!(playback.liked_by.is_empty());
    }

    // A joined and approved guest likes the current track; every guest receives the broadcast.
    let liked = send_and_expect_all(&mut guests, 0, json!({ "type": "toggle_like" })).await;
    let playback = liked.current_playback.as_ref().expect("playback");
    assert_eq!(playback.like_count, 1);
    assert_eq!(
        playback.liked_by,
        vec![guests[0].participant.as_str().to_owned()]
    );

    // Toggling again removes the like and broadcasts the updated count.
    let unliked = send_and_expect_all(&mut guests, 0, json!({ "type": "toggle_like" })).await;
    let playback = unliked.current_playback.as_ref().expect("playback");
    assert_eq!(playback.like_count, 0);
    assert!(playback.liked_by.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_toggle_like_rejects_pending_guest_without_changing_track() {
    let server = TestServer::start();
    start_playing_track(&server.party, "youtube", "A2VpR8HahKc", "Playing Track");
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    let initial = expect_snapshot(&mut stream).await;
    assert!(initial.current_playback.is_some());

    send_json(&mut stream, json!({ "type": "toggle_like" })).await;
    assert_eq!(expect_error(&mut stream).await, "not joined");

    send_json(
        &mut stream,
        json!({ "type": "join", "display_name": "Pending" }),
    )
    .await;
    let joined = expect_snapshot(&mut stream).await;
    assert_eq!(joined.pending_joins.len(), 1);

    send_json(&mut stream, json!({ "type": "toggle_like" })).await;
    let error = expect_error(&mut stream).await;
    assert!(error.contains("pending approval"), "error: {error}");
    assert!(error.contains("not an approved member"), "error: {error}");

    let snapshot = server.party.lock().expect("party").snapshot();
    let playback = snapshot.current_playback.as_ref().expect("playback");
    assert_eq!(playback.like_count, 0);
    assert!(playback.liked_by.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn presence_endpoint_requires_session_and_tracks_http_and_websocket_activity() {
    let server = TestServer::start();

    let mut anonymous = server
        .agent
        .get(&server.url("/api/presence"))
        .call()
        .expect("GET /api/presence anon");
    assert_eq!(anonymous.status(), 401);
    assert_eq!(json_body(&mut anonymous)["ok"], false);

    let mut guests = connect_guests(&server, &["Alice", "Bob"]).await;
    let ghost = {
        let mut party = server.party.lock().expect("party");
        party.ensure_host_member("DJ Host").expect("host member");
        // Approved guest that has never touched HTTP or opened a WebSocket: omitted from presence.
        let join = party.request_join("Ghost").expect("ghost join");
        party
            .approve_join(&join.participant)
            .expect("approve ghost");
        join.participant
    };
    server.handle().notify_state_changed();
    for guest in guests.iter_mut() {
        expect_snapshot(&mut guest.stream).await;
    }

    let presence = server.handle().presence();
    assert_eq!(presence.len(), 3);
    assert!(
        !presence
            .iter()
            .any(|entry| entry.participant == ghost.as_str()),
        "never-seen approved guest must be omitted"
    );
    let host = presence
        .iter()
        .find(|entry| entry.participant == "host")
        .expect("host presence");
    assert_eq!(host.display_name, "DJ Host");
    assert!(host.online);
    assert_eq!(host.last_seen_secs, None);
    for guest in &guests {
        let entry = presence
            .iter()
            .find(|entry| entry.participant == guest.participant.as_str())
            .expect("guest presence");
        assert!(entry.online, "connected guest must be online");
        assert!(entry.last_seen_secs.is_some());
    }

    let mut response = server
        .agent
        .get(&server.url("/api/presence"))
        .header("Cookie", &guests[0].cookie)
        .call()
        .expect("GET /api/presence");
    assert_eq!(response.status(), 200);
    let payload: Vec<GuestPresence> =
        serde_json::from_value(json_body(&mut response)).expect("presence JSON");
    assert_eq!(payload.len(), 3);
    assert!(
        payload
            .iter()
            .any(|entry| entry.participant == "host" && entry.online)
    );
    assert!(
        !payload
            .iter()
            .any(|entry| entry.participant == ghost.as_str())
    );

    // Disconnecting Bob's WebSocket marks him offline immediately, but he stays visible during
    // the presence grace period with his disconnect time recorded.
    let bob_id = guests[1].participant.as_str().to_owned();
    let bob_cookie = guests[1].cookie.clone();
    let dropped = guests.remove(1);
    drop(dropped.stream);
    let mut bob_entry = None;
    for _ in 0..100 {
        let entries = server.handle().presence();
        if let Some(entry) = entries.iter().find(|entry| entry.participant == bob_id)
            && !entry.online
        {
            bob_entry = Some(entry.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let bob_entry = bob_entry.expect("Bob must go offline after WS disconnect but stay visible");
    assert!(!bob_entry.online);
    assert_eq!(bob_entry.last_seen_secs, Some(0));
    assert_eq!(server.handle().presence().len(), 3);

    // The HTTP presence endpoint exposes the recently disconnected guest as offline and still
    // omits guests that have never been seen.
    let mut offline_response = server
        .agent
        .get(&server.url("/api/presence"))
        .header("Cookie", &guests[0].cookie)
        .call()
        .expect("GET /api/presence after disconnect");
    assert_eq!(offline_response.status(), 200);
    let offline_payload: Vec<GuestPresence> =
        serde_json::from_value(json_body(&mut offline_response)).expect("presence JSON");
    assert_eq!(offline_payload.len(), 3);
    let offline_bob = offline_payload
        .iter()
        .find(|entry| entry.participant == bob_id)
        .expect("disconnected guest remains listed");
    assert!(!offline_bob.online);
    assert_eq!(offline_bob.last_seen_secs, Some(0));
    assert!(
        !offline_payload
            .iter()
            .any(|entry| entry.participant == ghost.as_str())
    );

    // Authenticated HTTP activity (state fetch) brings him back online.
    let mut state_response = server.state(Some(&bob_cookie));
    assert_eq!(state_response.status(), 200);
    let _ = json_body(&mut state_response);
    let entries = server.handle().presence();
    let bob_entry = entries
        .iter()
        .find(|entry| entry.participant == bob_id)
        .expect("bob presence");
    assert!(bob_entry.online);
    assert_eq!(bob_entry.last_seen_secs, Some(0));
    assert!(
        !entries
            .iter()
            .any(|entry| entry.participant == ghost.as_str())
    );

    // Alice is still online through her open WebSocket.
    let alice_id = guests[0].participant.as_str();
    assert!(
        server
            .handle()
            .presence()
            .iter()
            .any(|entry| entry.participant == alice_id && entry.online)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_sends_initial_state_and_broadcasts_playback_and_invite() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;

    let (snapshot, playback, presence, invite) = expect_initial_messages(&mut stream).await;
    assert_eq!(snapshot.party_name, "Test Party");
    assert_eq!(playback, GuestPlaybackView::default());
    assert!(presence.is_empty());
    assert_eq!(invite.lan_invite_url, server.info().invite_url);
    assert_eq!(invite.lan_qr_svg, server.info().qr_svg);
    assert!(invite.lan_qr_svg.contains("<svg"));
    assert_eq!(invite.public_invite_url, None);
    assert_eq!(invite.public_qr_svg, None);
    assert_eq!(invite, server.handle().invite());

    // Playback updates are broadcast over the socket; unchanged views are not re-sent.
    let first_view = GuestPlaybackView {
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(12.5),
        duration_secs: Some(180.0),
        prepare_progress: None,
        peaks: vec![0.1, 0.4, 0.9],
    };
    server.handle().set_playback(first_view.clone());
    let message = expect_realtime_message(&mut stream, "playback").await;
    let received: GuestPlaybackView =
        serde_json::from_value(message["data"].clone()).expect("playback payload");
    assert_eq!(received, first_view);
    let unchanged = timeout(Duration::from_millis(250), stream.next()).await;
    assert!(
        unchanged.is_err(),
        "unchanged playback must not broadcast a duplicate update"
    );

    let second_view = GuestPlaybackView {
        playing: true,
        paused: true,
        preparing: false,
        position_secs: Some(30.0),
        duration_secs: Some(180.0),
        prepare_progress: None,
        peaks: vec![0.9, 0.2],
    };
    server.handle().set_playback(second_view.clone());
    let message = expect_realtime_message(&mut stream, "playback").await;
    let received: GuestPlaybackView =
        serde_json::from_value(message["data"].clone()).expect("playback payload");
    assert_eq!(received, second_view);

    // Invite updates broadcast the tunnel URL and its self-contained QR SVG.
    let public_url = "https://party.example.test/join#tunnel-token";
    server
        .handle()
        .set_public_invite_url(Some(public_url.to_owned()));
    let message = expect_realtime_message(&mut stream, "invite").await;
    let updated: GuestInviteView =
        serde_json::from_value(message["data"].clone()).expect("invite payload");
    assert_eq!(updated.lan_invite_url, server.info().invite_url);
    assert_eq!(updated.lan_qr_svg, server.info().qr_svg);
    assert_eq!(updated.public_invite_url.as_deref(), Some(public_url));
    let public_qr = updated.public_qr_svg.as_deref().expect("public qr svg");
    assert!(public_qr.contains("<svg"));
    assert_eq!(public_qr, qr_svg(public_url).expect("public qr"));
    assert_eq!(server.handle().invite(), updated);
    assert_eq!(
        server.handle().invite().public_qr_svg.as_deref(),
        Some(public_qr)
    );

    // Clearing the tunnel removes both its URL and its QR code.
    server.handle().set_public_invite_url(None);
    let message = expect_realtime_message(&mut stream, "invite").await;
    let cleared: GuestInviteView =
        serde_json::from_value(message["data"].clone()).expect("invite payload");
    assert_eq!(cleared.public_invite_url, None);
    assert_eq!(cleared.public_qr_svg, None);
    assert_eq!(cleared.lan_invite_url, server.info().invite_url);
    assert_eq!(cleared.lan_qr_svg, server.info().qr_svg);

    // The retired ping message type is no longer part of the guest protocol.
    send_json(&mut stream, json!({ "type": "ping" })).await;
    assert_eq!(expect_error(&mut stream).await, "unknown message type");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_broadcasts_presence_on_connect_disconnect_and_join() {
    let server = TestServer::start();
    server
        .party
        .lock()
        .expect("party")
        .ensure_host_member("DJ Host")
        .expect("host member");

    let alice_cookie = server.create_session();
    let mut alice = connect_ws(server.port(), &alice_cookie).await;
    let (snapshot, playback, presence, invite) = expect_initial_messages(&mut alice).await;
    assert_eq!(snapshot.party_name, "Test Party");
    assert_eq!(playback, GuestPlaybackView::default());
    assert_eq!(presence.len(), 1);
    let host = presence
        .iter()
        .find(|entry| entry.participant == "host")
        .expect("host presence");
    assert_eq!(host.display_name, "DJ Host");
    assert!(host.online);
    assert_eq!(host.last_seen_secs, None);
    assert_eq!(invite.lan_invite_url, server.info().invite_url);

    send_json(
        &mut alice,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let ack = expect_joined(&mut alice).await;
    let alice_id = ack["participant"]
        .as_str()
        .expect("alice participant id")
        .to_owned();
    let pending = expect_snapshot(&mut alice).await;
    assert_eq!(pending.pending_joins.len(), 1);
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&party_core::ParticipantId::new(alice_id.clone()))
        .expect("approve alice");
    server.handle().notify_state_changed();
    let approved = expect_snapshot(&mut alice).await;
    assert_eq!(approved.members.len(), 2);
    let presence = expect_presence_matching(&mut alice, |entries| {
        entries.len() == 2
            && entries
                .iter()
                .any(|entry| entry.participant == alice_id && entry.online)
    })
    .await;
    assert!(
        presence
            .iter()
            .any(|entry| entry.participant == "host" && entry.online)
    );
    let alice_entry = presence
        .iter()
        .find(|entry| entry.participant == alice_id)
        .expect("alice presence");
    assert!(alice_entry.online);
    assert!(alice_entry.last_seen_secs.is_some());

    // Bob connects with a fresh session and receives the current presence in his initial burst.
    let bob_cookie = server.create_session();
    let mut bob = connect_ws(server.port(), &bob_cookie).await;
    let (bob_snapshot, _bob_playback, bob_presence, _bob_invite) =
        expect_initial_messages(&mut bob).await;
    assert_eq!(bob_snapshot.members.len(), 2);
    assert_eq!(bob_presence.len(), 2);
    assert!(
        bob_presence
            .iter()
            .any(|entry| entry.participant == "host" && entry.online)
    );
    assert!(
        bob_presence
            .iter()
            .any(|entry| entry.participant == alice_id && entry.online)
    );

    // Bob joins, is approved, and both sockets receive the updated presence list.
    send_json(&mut bob, json!({ "type": "join", "display_name": "Bob" })).await;
    let bob_ack = expect_joined(&mut bob).await;
    let bob_id = bob_ack["participant"]
        .as_str()
        .expect("bob participant id")
        .to_owned();
    expect_snapshot(&mut bob).await;
    expect_snapshot(&mut alice).await;
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&party_core::ParticipantId::new(bob_id.clone()))
        .expect("approve bob");
    server.handle().notify_state_changed();
    expect_snapshot(&mut bob).await;
    expect_snapshot(&mut alice).await;
    let presence_matches_bob = |entries: &[GuestPresence]| {
        entries.len() == 3
            && entries
                .iter()
                .any(|entry| entry.participant == bob_id && entry.online)
    };
    let alice_view = expect_presence_matching(&mut alice, presence_matches_bob).await;
    let bob_view = expect_presence_matching(&mut bob, presence_matches_bob).await;
    for view in [&alice_view, &bob_view] {
        assert!(view.iter().any(|entry| entry.participant == "host"
            && entry.online
            && entry.last_seen_secs.is_none()));
        assert!(
            view.iter()
                .any(|entry| entry.participant == alice_id && entry.online)
        );
        assert!(view.iter().any(|entry| entry.participant == bob_id
            && entry.online
            && entry.last_seen_secs.is_some()));
    }

    // Disconnecting Bob broadcasts him as offline but still visible during the grace period.
    drop(bob);
    let after_disconnect = expect_presence_matching(&mut alice, |entries| {
        entries.len() == 3
            && entries
                .iter()
                .any(|entry| entry.participant == bob_id && !entry.online)
    })
    .await;
    let bob_entry = after_disconnect
        .iter()
        .find(|entry| entry.participant == bob_id)
        .expect("bob presence");
    assert!(!bob_entry.online);
    assert!(bob_entry.last_seen_secs.is_some());

    // Reconnecting Bob's session broadcasts him online again and his initial presence includes
    // himself.
    let mut bob = connect_ws(server.port(), &bob_cookie).await;
    let (_snap, _play, bob_initial_presence, _invite) = expect_initial_messages(&mut bob).await;
    let bob_initial_entry = bob_initial_presence
        .iter()
        .find(|entry| entry.participant == bob_id)
        .expect("bob online in initial presence");
    assert!(bob_initial_entry.online);
    let reconnected = expect_presence_matching(&mut alice, |entries| {
        entries.len() == 3
            && entries
                .iter()
                .any(|entry| entry.participant == bob_id && entry.online)
    })
    .await;
    assert!(
        reconnected
            .iter()
            .any(|entry| entry.participant == bob_id && entry.online)
    );
}
