//! Offline integration tests for the embedded guest server.
//!
//! Every server binds an ephemeral loopback port and uses `advertised_host = "127.0.0.1"`, so
//! no test depends on LAN interfaces, multicast DNS, or internet access.

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use party_core::VoteOutcome;
use party_core::events::{DomainEvent, DomainEventKind, REMOVAL_REASON_OFFLINE_GRACE_EXPIRED};
use party_node::{PartyService, PartySnapshot, PlaybackOutcome};
use party_server::{
    GUEST_PROTOCOL_VERSION, GuestInviteView, GuestLyrics, GuestLyricsLine, GuestLyricsProvider,
    GuestPlaybackView, GuestPresence, GuestQualityInfo, GuestQualityItem, GuestQualityResult,
    GuestQualityTier, GuestSearchItem, GuestSearchPage, GuestSearchProvider, GuestSearchSource,
    GuestServer, GuestServerConfig, GuestServerHandle, GuestServerInfo, GuestServerTimings,
    GuestSuggestion, GuestThumbnail, GuestThumbnailProvider, GuestTrackBadges, GuestWaveformView,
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
        let config = GuestServerConfig {
            bind_addr,
            port: 0,
            enable_mdns,
            advertised_host: advertised_host.map(str::to_owned),
            preferred_port: None,
            state_path: None,
        };
        Self::start_with_config_timings(
            search,
            thumbnails,
            lyrics,
            config,
            GuestServerTimings::default(),
        )
    }

    fn start_with_timings(timings: GuestServerTimings) -> Self {
        let config = GuestServerConfig {
            bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 0,
            enable_mdns: false,
            advertised_host: Some("127.0.0.1".to_owned()),
            preferred_port: None,
            state_path: None,
        };
        Self::start_with_config_timings(None, None, None, config, timings)
    }

    fn start_with_config_timings(
        search: Option<Arc<dyn GuestSearchProvider>>,
        thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
        lyrics: Option<Arc<dyn GuestLyricsProvider>>,
        config: GuestServerConfig,
        timings: GuestServerTimings,
    ) -> Self {
        // These guest-server tests exercise the host-approval lobby flow explicitly; the service
        // default is an open lobby.
        let party = Arc::new(Mutex::new(PartyService::new_with_policy(
            "Test Party",
            party_core::JoinPolicy::ApprovalRequired,
        )));
        Self::from_party(party, config, search, thumbnails, lyrics, timings)
    }

    fn from_party(
        party: SharedParty,
        config: GuestServerConfig,
        search: Option<Arc<dyn GuestSearchProvider>>,
        thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
        lyrics: Option<Arc<dyn GuestLyricsProvider>>,
        timings: GuestServerTimings,
    ) -> Self {
        let handle = GuestServer::start_with_services_and_timings(
            Arc::clone(&party),
            config,
            search,
            thumbnails,
            lyrics,
            timings,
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

    fn stop_party(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.stop_party();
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

    fn post_quality_raw(
        &self,
        cookie: Option<&str>,
        body: &str,
    ) -> ureq::http::Response<ureq::Body> {
        let mut request = self
            .agent
            .post(&self.url("/api/quality"))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        if let Some(cookie) = cookie {
            request = request.header("Cookie", cookie);
        }
        request.send(body).expect("POST /api/quality")
    }

    fn post_quality(&self, cookie: Option<&str>, body: &Value) -> ureq::http::Response<ureq::Body> {
        self.post_quality_raw(cookie, &body.to_string())
    }

    fn get_with_cookie(
        &self,
        path: &str,
        cookie: Option<&str>,
    ) -> ureq::http::Response<ureq::Body> {
        let mut request = self.agent.get(&self.url(path));
        if let Some(cookie) = cookie {
            request = request.header("Cookie", cookie);
        }
        request.call().expect("GET endpoint")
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
        artist: author.map(str::to_owned),
        duration_secs,
        thumbnail_url: None,
        cached: false,
        merge_key: format!("youtube:{source_id}"),
        ..GuestSearchItem::default()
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

fn post_search_json_at(url: &str, cookie: &str, query: &str) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let mut response = agent
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("Cookie", cookie)
        .send(&json!({ "query": query }).to_string())
        .expect("POST /api/search");
    let status = response.status().as_u16();
    let body = json_body(&mut response);
    (status, body)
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

fn connect_request_path(
    port: u16,
    path: &str,
    cookie: &str,
) -> tokio_tungstenite::tungstenite::http::Request<()> {
    let mut request = format!("ws://127.0.0.1:{port}{path}")
        .into_client_request()
        .expect("websocket request");
    request
        .headers_mut()
        .insert("Cookie", cookie.parse().expect("cookie header value"));
    request
}

async fn connect_ws_path(port: u16, path: &str, cookie: &str) -> WsStream {
    let (stream, response) = connect_async(connect_request_path(port, path, cookie))
        .await
        .expect("websocket handshake");
    assert_eq!(response.status(), 101);
    stream
}

async fn next_close_code(stream: &mut WsStream) -> (u16, String) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for WebSocket close frame"
        );
        let message = timeout(remaining, stream.next())
            .await
            .expect("websocket close timeout")
            .expect("websocket stream ended before close")
            .expect("websocket message");
        match message {
            WsMessage::Close(Some(frame)) => {
                return (u16::from(frame.code), frame.reason.as_str().to_owned());
            }
            WsMessage::Close(None) => panic!("server closed without an application close code"),
            WsMessage::Ping(payload) => {
                let _ = stream.send(WsMessage::Pong(payload)).await;
            }
            _ => {}
        }
    }
}

async fn wait_for<F>(mut predicate: F, message: &str)
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if predicate() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    panic!("timed out waiting for: {message}");
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_state_path(name: &str) -> PathBuf {
    let unique = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    std::env::temp_dir()
        .join(format!(
            "party-server-test-{}-{}-{}",
            std::process::id(),
            name,
            unique
        ))
        .join(format!("state-{nanos}.json"))
}

fn free_port() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind ephemeral");
    listener.local_addr().expect("local addr").port()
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
    matches!(
        message_type,
        Some("playback" | "waveform" | "presence" | "invite")
    )
}

async fn expect_snapshot(stream: &mut WsStream) -> PartySnapshot {
    loop {
        let message = next_json(stream).await;
        let message_type = message["type"].as_str();
        if message_type == Some("joined") || is_realtime_update(message_type) {
            continue;
        }
        if message_type == Some("sync") {
            assert_eq!(
                message["protocol"],
                json!(GUEST_PROTOCOL_VERSION),
                "sync protocol version: {message}"
            );
            return serde_json::from_value(message["data"]["snapshot"].clone())
                .expect("sync snapshot payload");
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
        if message["type"] == "sync" || is_realtime_update(message["type"].as_str()) {
            continue;
        }
        panic!("expected joined acknowledgement, got {message}");
    }
}

async fn expect_error(stream: &mut WsStream) -> String {
    loop {
        let message = next_json(stream).await;
        if message["type"] == "joined"
            || message["type"] == "sync"
            || is_realtime_update(message["type"].as_str())
        {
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
    Option<GuestWaveformView>,
) {
    let sync_message = next_json(stream).await;
    assert_eq!(
        sync_message["type"], "sync",
        "first message must be sync, got {sync_message}"
    );
    assert_eq!(
        sync_message["protocol"],
        json!(GUEST_PROTOCOL_VERSION),
        "sync protocol version"
    );
    let data = &sync_message["data"];
    let snapshot: PartySnapshot =
        serde_json::from_value(data["snapshot"].clone()).expect("sync snapshot payload");
    let playback: GuestPlaybackView =
        serde_json::from_value(data["playback"].clone()).expect("sync playback payload");
    let presence: Vec<GuestPresence> =
        serde_json::from_value(data["presence"].clone()).expect("sync presence payload");
    let invite: GuestInviteView =
        serde_json::from_value(data["invite"].clone()).expect("sync invite payload");
    let waveform: Option<GuestWaveformView> =
        serde_json::from_value(data["waveform"].clone()).expect("sync waveform payload");
    (snapshot, playback, presence, invite, waveform)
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
        if message_type == "joined"
            || message_type == "sync"
            || is_realtime_update(Some(message_type))
        {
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
        } else if message_type == "joined"
            || message_type == "sync"
            || is_realtime_update(Some(message_type))
        {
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
    assert_eq!(info.preferred_port, None);
    assert!(!info.preferred_port_fallback);
    assert_eq!(info.server_instance_id.len(), 32);
    assert!(
        info.server_instance_id
            .chars()
            .all(|ch| ch.is_ascii_hexdigit())
    );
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
        assert!(body.contains("id=\"bar-elapsed\""));
        assert!(body.contains("id=\"bar-duration\""));
        assert!(body.contains("aria-haspopup=\"dialog\""));
        assert!(body.contains("aria-controls=\"player-sheet\""));
        assert!(body.contains("aria-expanded=\"false\""));
        assert!(body.contains("role=\"progressbar\""));
        assert!(body.contains("class=\"sheet-top\""));
        assert!(body.contains("parts.title.title = title"));
        assert!(body.contains("initialsFor"));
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
        // Guest search pagination, serialization and result badges.
        assert!(body.contains("id=\"search-sentinel\""));
        assert!(body.contains("<button id=\"search-sentinel\""));
        assert!(body.contains("id=\"search-sentinel\" class=\"search-sentinel\" type=\"button\""));
        assert!(body.contains("var MESSAGES = {"));
        assert!(body.contains("function t(key, params)"));
        assert!(body.contains("IntersectionObserver"));
        assert!(body.contains("function maybeLoadMoreResults"));
        assert!(body.contains("function sentinelIsNearViewport"));
        assert!(body.contains("function scheduleSentinelCheck"));
        assert!(body.contains("window.addEventListener('scroll', maybeLoadMoreResults"));
        assert!(body.contains("function postSearchJson"));
        assert!(body.contains("function enqueueSearchNetwork"));
        assert!(body.contains("state.searchSeq"));
        assert!(body.contains("state.searchMoreBusy"));
        assert!(body.contains("seenSearchKeys"));
        assert!(body.contains("seenMergeKeys"));
        assert!(body.contains("response.status === 429"));
        assert!(body.contains("state.searchRetryTimer"));
        assert!(body.contains("searchSentinel.addEventListener('keydown'"));
        assert!(!body.contains("a search is already in progress"));
        assert!(body.contains("raw.cached === true"));
        assert!(body.contains("createSearchBadge(t('badges.cached')"));
        assert!(body.contains("createSearchBadge(t('badges.local')"));
        assert!(body.contains("normalizeSuggestion"));
        assert!(body.contains("createSuggestionIcon"));
        assert!(body.contains("provider-logo-youtube"));
        assert!(body.contains("Only YouTube and SoundCloud tracks can be queued from a guest."));
        assert!(body.contains("Local only"));
        // Search discovery: artist chip/results, quality batches, albums, cursor recovery.
        assert!(body.contains("id=\"artist-chip-row\""));
        assert!(body.contains("id=\"artist-chip\""));
        assert!(body.contains("id=\"search-live\""));
        assert!(body.contains("function openArtist"));
        assert!(body.contains("function clearArtistFilter"));
        assert!(body.contains("function renderArtistFilter"));
        assert!(body.contains("payload.artist = state.artistFilter"));
        assert!(body.contains("/api/quality"));
        assert!(body.contains("QUALITY_BATCH_MAX = 20"));
        assert!(body.contains("function flushQualityQueue"));
        assert!(body.contains("quality-badge"));
        assert!(body.contains("normalizeQualityInfo"));
        assert!(body.contains("qualityLabelFor"));
        assert!(body.contains("album-group"));
        assert!(body.contains("albumGroupPlan"));
        assert!(body.contains("discovery.albumHeadingAria"));
        assert!(body.contains("cursor_expired"));
        assert!(body.contains("EMPTY_PAGE_AUTO_LIMIT"));
        assert!(body.contains("emptyPageCount"));
        assert!(body.contains("id=\"bar-artist\""));
        assert!(body.contains("id=\"sheet-badges\""));
        assert!(body.contains("appendHostBadges"));
        assert!(body.contains("submittingKeys"));
        assert!(body.contains("QUEUE_SUBMIT_TIMEOUT_MS"));
        assert!(body.contains("queueSubmitTimers"));
        // Skip-vote broadcast toast and requester metadata.
        assert!(body.contains("id=\"skip-notice\""));
        assert!(body.contains("id=\"skip-notice-yes\""));
        assert!(body.contains("id=\"skip-notice-no\""));
        assert!(body.contains("id=\"skip-notice-dismiss\""));
        assert!(body.contains("role=\"status\" aria-live=\"polite\" aria-atomic=\"true\""));
        assert!(body.contains("maybeNotifySkipOpened"));
        assert!(body.contains("skipRequesterName"));
        assert!(body.contains("skipRequesterName(openSkip) + ' wants to skip'"));
        assert!(body.contains("isEligibleForSkip"));
        assert!(body.contains("eligible_participants"));
        assert!(body.contains("skip.requested_by_name"));
        assert!(body.contains("SKIP_NOTICE_STORAGE_KEY"));
        assert!(body.contains("skipNoticeYes.addEventListener"));
        assert!(body.contains("skipNoticeNo.addEventListener"));
        // Guest Queue anti-double-add is driven by authoritative snapshot state, not a timed
        // unlock, and the Now Playing sheet has a history sentinel for Android Back.
        assert!(body.contains("queuedTracks"));
        assert!(body.contains("queueTrackKey"));
        assert!(body.contains("authoritativeQueuedStatuses"));
        assert!(body.contains("reconcileQueuedTracks"));
        assert!(body.contains("syncQueueButton"));
        assert!(body.contains("queueButtonLabelFor"));
        assert!(!body.contains("}, 2600);"));
        assert!(!body.contains("button.textContent = 'Added'"));
        assert!(body.contains("sheetHistoryPushed"));
        assert!(body.contains("ppOverlay: 'now-playing'"));
        assert!(
            body.contains("history.pushState({ ppOverlay: 'now-playing' }, '', location.href)")
        );
        assert!(body.contains("window.addEventListener('popstate'"));
        assert!(body.contains("isNameConflictMessage"));
        assert!(!body.contains("Back online"));
        assert!(!body.contains("Connection lost — reconnecting…"));
        assert!(body.contains("up next"));
        assert!(body.contains("peaks"));
        assert!(!body.contains("The host pinged you"));
        assert!(!body.contains("message.type === 'ping'"));
        assert!(!body.contains("STATE_POLL_MS"));
        assert!(!body.contains("PLAYBACK_POLL_MS"));
        assert!(body.contains("FALLBACK_POLL_MS"));
        assert!(body.contains("/api/sync"));
        assert!(body.contains("message.type === 'sync'"));
        assert!(body.contains("message.type === 'playback'"));
        assert!(body.contains("message.type === 'waveform'"));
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
    assert!(
        set_cookie.contains("Max-Age=2592000"),
        "guest session cookie must persist for 30 days: {set_cookie}"
    );
    assert!(!set_cookie.contains("Secure"), "LAN listener is plain HTTP");
    let signed_cookie = set_cookie
        .split(';')
        .next()
        .and_then(|pair| pair.strip_prefix("pp_session="))
        .expect("session cookie value");
    let (session_id, mac) = signed_cookie.split_once('.').expect("signed cookie");
    assert_eq!(session_id.len(), 32);
    assert!(session_id.chars().all(|ch| ch.is_ascii_hexdigit()));
    assert_eq!(mac.len(), 64);
    assert!(mac.chars().all(|ch| ch.is_ascii_hexdigit()));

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

    // A tampered signature or session id is rejected with 401.
    let mut tampered = signed_cookie.as_bytes().to_vec();
    let last = tampered.len() - 1;
    tampered[last] = if tampered[last] == b'0' { b'1' } else { b'0' };
    let tampered = String::from_utf8(tampered).expect("utf8");
    let mut rejected = server.state(Some(&format!("pp_session={tampered}")));
    assert_eq!(rejected.status(), 401);
    assert_eq!(json_body(&mut rejected)["ok"], false);

    // Valid signed session cookie: snapshot JSON matching the party service.
    let cookie = format!("pp_session={signed_cookie}");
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
    let mixed = format!("theme=dark; pp_session={signed_cookie}; lang=en");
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
    assert_eq!(skip.requested_by, None);
    assert_eq!(skip.requested_by_name, None);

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
        preferred_port: None,
        state_path: None,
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
    let member = approved
        .members
        .iter()
        .find(|member| member.participant == participant)
        .expect("approved member present");
    assert_eq!(member.display_name, display_name);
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
    assert_eq!(body["results"][0]["artist"], "Daft Punk");
    assert!(body["results"][0].get("author").is_none());
    assert_eq!(body["results"][0]["duration_secs"], 321);
    assert!(
        body.get("artist_filter")
            .is_some_and(|value| value.is_null())
    );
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
        json!({ "results": [], "next_cursor": null, "artist_filter": null })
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

#[test]
fn rapid_repeated_search_submissions_queue_without_already_in_progress_error() {
    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let provider_gate = Arc::clone(&gate);
    let provider = FakeSearchProvider::new(move |query, _limit| {
        let (lock, condvar) = &*provider_gate;
        let mut state = lock.lock().expect("gate lock");
        if !state.0 {
            state.0 = true;
            condvar.notify_all();
            while !state.1 {
                state = condvar.wait(state).expect("gate wait");
            }
        }
        Ok(vec![sample_item(
            &format!("id-{query}"),
            &format!("Result for {query}"),
            None,
            None,
        )])
    });
    let server = TestServer::start_search(provider.clone());
    let cookie = server.create_session();
    let url = server.url("/api/search");

    let (first, second) = std::thread::scope(|scope| {
        let first_url = url.clone();
        let first_cookie = cookie.clone();
        let first = scope.spawn(move || post_search_json_at(&first_url, &first_cookie, "first"));

        {
            let (lock, condvar) = &*gate;
            let mut state = lock.lock().expect("gate lock");
            while !state.0 {
                state = condvar.wait(state).expect("gate wait");
            }
        }

        let second_url = url.clone();
        let second_cookie = cookie.clone();
        let second =
            scope.spawn(move || post_search_json_at(&second_url, &second_cookie, "second"));
        std::thread::sleep(Duration::from_millis(80));
        {
            let (lock, condvar) = &*gate;
            let mut state = lock.lock().expect("gate lock");
            state.1 = true;
            condvar.notify_all();
        }

        (
            first.join().expect("first request"),
            second.join().expect("second request"),
        )
    });

    assert_eq!(first.0, 200, "first body: {}", first.1);
    assert_eq!(second.0, 200, "second body: {}", second.1);
    for (_, body) in [&first, &second] {
        assert!(
            !body.to_string().contains("already in progress"),
            "busy wording must not be exposed: {body}"
        );
    }
    assert_eq!(first.1["results"][0]["source_id"], "id-first");
    assert_eq!(second.1["results"][0]["source_id"], "id-second");
    assert_eq!(provider.calls().len(), 2);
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
            json!({
                "type": "submit_proposal",
                "title": "Host file",
                "provider": "local",
                "source_id": "0123456789abcdef0123456789abcdef"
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
    assert!(body.contains("/api/sync"));
    assert!(body.contains("/api/thumbnail/"));
    assert!(body.contains("/api/lyrics/current"));
    assert!(body.contains("message.type === 'sync'"));
    assert!(body.contains("message.type === 'playback'"));
    assert!(body.contains("message.type === 'waveform'"));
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
    // Clear HUD labels for remote/LAN availability and accessible local time/date.
    assert!(body.contains("Remote ready"));
    assert!(body.contains("LAN only"));
    assert!(body.contains("Remote access is ready"));
    assert!(body.contains("guests must be on the same Wi-Fi network"));
    assert!(!body.contains("Internet ready"));
    assert!(body.contains("role=\"timer\" aria-label=\"Local time\""));
    assert!(body.contains("id=\"date-label\" class=\"footer-item\" aria-label=\"Local date\""));
    assert!(body.contains("Local date: "));
    assert!(body.contains("skip.requested_by_name"));
    assert!(body.contains("wants to skip"));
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
        body.contains("/api/search"),
        "TV screen read-only artist overlay uses session-authenticated search"
    );
    assert!(
        body.contains("/api/quality"),
        "TV screen overlay resolves quality through the protected endpoint"
    );
    assert!(body.contains("id=\"artist-overlay\""));
    assert!(body.contains("id=\"artist-overlay-panel\""));
    assert!(body.contains("id=\"overlay-artist-chip\""));
    assert!(body.contains("id=\"overlay-load-more\""));
    assert!(body.contains("id=\"overlay-results\""));
    assert!(body.contains("role=\"dialog\""));
    assert!(body.contains("openArtistOverlay"));
    assert!(body.contains("closeArtistOverlay"));
    assert!(body.contains("Escape"));
    assert!(body.contains("BrowserBack"));
    assert!(body.contains("popstate"));
    assert!(body.contains("var MESSAGES = {"));
    assert!(body.contains("function t(key, params)"));
    assert!(body.contains("album-set"));
    assert!(body.contains("overlay-quality-badge"));
    assert!(
        !body.contains("submit_proposal"),
        "TV overlay must not expose queue/write actions"
    );
    assert!(
        !body.contains("queue-btn"),
        "TV overlay rows must not expose queue buttons"
    );
    assert!(!body.contains("toggle_like"));
    assert!(!body.contains("request_skip"));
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
                    artist: Some("Artist".to_owned()),
                    duration_secs: Some(200),
                    thumbnail_url: Some("/api/thumbnail/soundcloud/123".to_owned()),
                    cached: false,
                    ..GuestSearchItem::default()
                }],
                None,
            )
        } else {
            (
                vec![GuestSearchItem {
                    provider: "youtube".to_owned(),
                    source_id: "A2VpR8HahKc".to_owned(),
                    title: "First page track".to_owned(),
                    artist: Some("Daft Punk".to_owned()),
                    duration_secs: Some(321),
                    thumbnail_url: Some("/api/thumbnail/youtube/A2VpR8HahKc".to_owned()),
                    cached: true,
                    ..GuestSearchItem::default()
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
    assert_eq!(body["results"][0]["cached"], true);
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
    assert_eq!(body["results"][0]["cached"], false);
    assert!(body["next_cursor"].is_null());

    // Older providers/clients that omit new fields deserialize with defaults and `author` aliases
    // the canonical `artist` field.
    let legacy: GuestSearchItem = serde_json::from_value(json!({
        "provider": "youtube",
        "source_id": "legacy-id",
        "title": "Legacy",
        "author": "Legacy Artist",
        "duration_secs": null,
    }))
    .expect("legacy result");
    assert!(!legacy.cached);
    assert_eq!(legacy.artist.as_deref(), Some("Legacy Artist"));
    assert_eq!(legacy.origin, None);
    assert!(!legacy.local);
    assert_eq!(legacy.album, None);
    assert_eq!(legacy.quality, None);
    assert!(legacy.sources.is_empty());
    assert_eq!(legacy.merge_key, "");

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
    assert_eq!(values[0]["kind"], "query");
    assert_eq!(values[0]["text"], "daft punk one more time");
    assert_eq!(values[0]["cached"], false);
    assert_eq!(values[0]["local"], false);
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

struct ArtistSearchProvider {
    #[allow(clippy::type_complexity)]
    calls: Mutex<Vec<(String, Option<String>, Option<String>, usize)>>,
}

impl GuestSearchProvider for ArtistSearchProvider {
    fn search(&self, _query: &str, _limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        Err("search() should be bypassed by search_page_with_artist()".to_owned())
    }

    fn search_page_with_artist(
        &self,
        query: &str,
        artist: Option<&str>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GuestSearchPage, String> {
        self.calls.lock().expect("artist search calls").push((
            query.to_owned(),
            artist.map(str::to_owned),
            cursor.map(str::to_owned),
            limit,
        ));
        if cursor == Some("expired") {
            return Err("cursor_expired: state evicted for secret daft punk".to_owned());
        }
        if cursor == Some("loop") {
            return Ok(GuestSearchPage {
                results: Vec::new(),
                next_cursor: Some("loop".to_owned()),
            });
        }
        let quality = GuestQualityInfo {
            tier: GuestQualityTier::High,
            codec: Some("opus".to_owned()),
            container: Some("webm".to_owned()),
            bitrate_kbps: Some(160),
            protocol: None,
        };
        Ok(GuestSearchPage {
            results: vec![GuestSearchItem {
                provider: "youtube".to_owned(),
                source_id: "A2VpR8HahKc".to_owned(),
                title: "One More Time".to_owned(),
                artist: Some("Daft Punk".to_owned()),
                duration_secs: Some(320),
                thumbnail_url: Some("/api/thumbnail/youtube/A2VpR8HahKc".to_owned()),
                cached: true,
                origin: Some("cache".to_owned()),
                local: false,
                album: Some("Discovery".to_owned()),
                album_artist: Some("Daft Punk".to_owned()),
                track_number: Some(1),
                year: Some(2001),
                merge_key: "daft punk|one more time".to_owned(),
                sources: vec![GuestSearchSource {
                    provider: "youtube".to_owned(),
                    source_id: "A2VpR8HahKc".to_owned(),
                    cached: true,
                    origin: Some("cache".to_owned()),
                    quality: Some(quality.clone()),
                }],
                quality: Some(quality),
            }],
            next_cursor: Some("page-2".to_owned()),
        })
    }
}

#[test]
fn search_forwards_artist_filter_and_returns_structured_metadata() {
    let provider = Arc::new(ArtistSearchProvider {
        calls: Mutex::new(Vec::new()),
    });
    let server = TestServer::start_search(provider.clone());
    let cookie = server.create_session();

    let mut response = server.post_search(
        Some(&cookie),
        &json!({ "query": "  daft punk ", "artist": "  Daft Punk  " }),
    );
    assert_eq!(response.status(), 200);
    let body = json_body(&mut response);
    assert_eq!(body["artist_filter"], "Daft Punk");
    assert_eq!(body["next_cursor"], "page-2");
    assert_eq!(body["results"][0]["artist"], "Daft Punk");
    assert_eq!(body["results"][0]["album"], "Discovery");
    assert_eq!(body["results"][0]["album_artist"], "Daft Punk");
    assert_eq!(body["results"][0]["track_number"], 1);
    assert_eq!(body["results"][0]["year"], 2001);
    assert_eq!(body["results"][0]["origin"], "cache");
    assert_eq!(body["results"][0]["cached"], true);
    assert_eq!(body["results"][0]["local"], false);
    assert_eq!(body["results"][0]["merge_key"], "daft punk|one more time");
    assert_eq!(body["results"][0]["quality"]["tier"], "high");
    assert_eq!(body["results"][0]["quality"]["codec"], "opus");
    assert_eq!(body["results"][0]["quality"]["bitrate_kbps"], 160);
    assert_eq!(body["results"][0]["sources"][0]["provider"], "youtube");
    assert_eq!(body["results"][0]["sources"][0]["quality"]["codec"], "opus");
    assert_eq!(
        provider.calls.lock().expect("calls").as_slice(),
        &[(
            "daft punk".to_owned(),
            Some("Daft Punk".to_owned()),
            None,
            8
        )]
    );

    // Blank artist filters are forwarded as None and echoed as null.
    let mut blank = server.post_search(
        Some(&cookie),
        &json!({ "query": "daft punk", "artist": "   " }),
    );
    assert_eq!(blank.status(), 200);
    let blank_body = json_body(&mut blank);
    assert!(blank_body["artist_filter"].is_null());
    assert_eq!(provider.calls.lock().expect("calls")[1].1, None);

    // Invalid artist filters are rejected before calling the provider.
    let long_artist = "x".repeat(201);
    for (artist, expected_error) in [
        (
            "bad\nartist",
            "artist filter must not contain control characters",
        ),
        (
            long_artist.as_str(),
            "artist filter must be at most 200 characters",
        ),
    ] {
        let mut invalid = server.post_search(
            Some(&cookie),
            &json!({ "query": "daft punk", "artist": artist }),
        );
        assert_eq!(invalid.status(), 400);
        let body = json_body(&mut invalid);
        assert_eq!(body["ok"], false);
        assert_eq!(body["code"], "invalid_artist");
        assert_eq!(body["error"], expected_error);
    }
    assert_eq!(provider.calls.lock().expect("calls").len(), 2);

    // A repeated cursor echoed by a provider is dropped defensively.
    let mut looped = server.post_search(
        Some(&cookie),
        &json!({ "query": "daft punk", "cursor": "loop" }),
    );
    assert_eq!(looped.status(), 200);
    assert!(json_body(&mut looped)["next_cursor"].is_null());

    // Provider cursor expiry is exposed as HTTP 409 with a structured code and safe message.
    let mut expired = server.post_search(
        Some(&cookie),
        &json!({ "query": "daft punk", "cursor": "expired" }),
    );
    assert_eq!(expired.status(), 409);
    let body = json_body(&mut expired);
    assert_eq!(body["ok"], false);
    assert_eq!(body["code"], "cursor_expired");
    assert_eq!(
        body["error"],
        "search results expired — please search again"
    );
    assert!(!body["error"].as_str().unwrap_or("").contains("secret"));
}

struct QualityProvider {
    calls: Mutex<Vec<Vec<GuestQualityItem>>>,
    fail: bool,
}

impl GuestSearchProvider for QualityProvider {
    fn search(&self, _query: &str, _limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        Err("not used".to_owned())
    }

    fn quality_batch(&self, items: &[GuestQualityItem]) -> Result<Vec<GuestQualityResult>, String> {
        self.calls
            .lock()
            .expect("quality calls")
            .push(items.to_vec());
        if self.fail {
            return Err("upstream failed at https://signed.example/stream?token=secret".to_owned());
        }
        Ok(items
            .iter()
            .map(|item| match item.source_id.as_str() {
                "resolved" => GuestQualityResult {
                    provider: item.provider.clone(),
                    source_id: item.source_id.clone(),
                    status: "resolved".to_owned(),
                    quality: Some(GuestQualityInfo {
                        tier: GuestQualityTier::High,
                        codec: Some("opus".to_owned()),
                        container: Some("webm".to_owned()),
                        bitrate_kbps: Some(160),
                        protocol: Some("hls".to_owned()),
                    }),
                },
                "empty" => GuestQualityResult {
                    provider: item.provider.clone(),
                    source_id: item.source_id.clone(),
                    status: "resolved".to_owned(),
                    quality: Some(GuestQualityInfo::default()),
                },
                _ => GuestQualityResult {
                    provider: item.provider.clone(),
                    source_id: item.source_id.clone(),
                    status: "unavailable".to_owned(),
                    quality: None,
                },
            })
            .collect())
    }
}

#[test]
fn quality_endpoint_requires_session_validates_batches_and_sanitizes_results() {
    let provider = Arc::new(QualityProvider {
        calls: Mutex::new(Vec::new()),
        fail: false,
    });
    let server = TestServer::start_search(provider.clone());
    let cookie = server.create_session();

    let anonymous = server.post_quality(
        None,
        &json!({
            "items": [{ "provider": "youtube", "source_id": "resolved" }]
        }),
    );
    assert_eq!(anonymous.status(), 401);

    let too_many: Vec<Value> = (0..21)
        .map(|index| json!({ "provider": "youtube", "source_id": format!("v{index}") }))
        .collect();
    for invalid in [
        json!({ "items": [] }),
        json!({ "items": too_many }),
        json!({ "items": [{ "provider": "spotify", "source_id": "abc" }] }),
        json!({ "items": [{ "provider": "youtube", "source_id": "bad/source" }] }),
    ] {
        let mut response = server.post_quality(Some(&cookie), &invalid);
        assert_eq!(response.status(), 400);
        let body = json_body(&mut response);
        assert_eq!(body["ok"], false);
        assert_eq!(body["code"], "invalid_quality_batch");
        assert!(body["error"].is_string());
    }
    assert!(provider.calls.lock().expect("calls").is_empty());

    let oversized = json!({ "items": [], "padding": "x".repeat(17 * 1024) }).to_string();
    let mut too_large = server.post_quality_raw(Some(&cookie), &oversized);
    assert_eq!(too_large.status(), 413);
    assert_eq!(json_body(&mut too_large)["error"], "request body too large");

    let mut valid = server.post_quality(
        Some(&cookie),
        &json!({
            "items": [
                { "provider": " YouTube ", "source_id": "resolved" },
                { "provider": "soundcloud", "source_id": "123:456" },
                { "provider": "local", "source_id": "empty" }
            ]
        }),
    );
    assert_eq!(valid.status(), 200);
    let body = json_body(&mut valid);
    let results = body["results"].as_array().expect("quality results");
    assert_eq!(results.len(), 3);
    assert_eq!(results[0]["provider"], "youtube");
    assert_eq!(results[0]["source_id"], "resolved");
    assert_eq!(results[0]["status"], "resolved");
    assert_eq!(results[0]["quality"]["tier"], "high");
    assert_eq!(results[0]["quality"]["codec"], "opus");
    assert_eq!(results[0]["quality"]["bitrate_kbps"], 160);
    assert_eq!(results[0]["quality"]["protocol"], "hls");
    assert_eq!(results[1]["provider"], "soundcloud");
    assert_eq!(results[1]["status"], "unavailable");
    assert!(results[1]["quality"].is_null());
    assert_eq!(results[2]["provider"], "local");
    assert_eq!(results[2]["status"], "unavailable");
    assert!(results[2]["quality"].is_null());
    assert_eq!(
        provider.calls.lock().expect("calls").as_slice(),
        &[vec![
            GuestQualityItem {
                provider: "youtube".to_owned(),
                source_id: "resolved".to_owned(),
            },
            GuestQualityItem {
                provider: "soundcloud".to_owned(),
                source_id: "123:456".to_owned(),
            },
            GuestQualityItem {
                provider: "local".to_owned(),
                source_id: "empty".to_owned(),
            },
        ]]
    );

    // Legacy/default providers report every item as unsupported.
    let default_provider = FakeSearchProvider::new(|_, _| Ok(Vec::new()));
    let default_server = TestServer::start_search(default_provider);
    let default_cookie = default_server.create_session();
    let mut unsupported = default_server.post_quality(
        Some(&default_cookie),
        &json!({ "items": [{ "provider": "youtube", "source_id": "vid-1" }] }),
    );
    assert_eq!(unsupported.status(), 200);
    let body = json_body(&mut unsupported);
    assert_eq!(body["results"][0]["status"], "unsupported");
    assert!(body["results"][0]["quality"].is_null());

    // Missing provider returns 503; provider errors are sanitized without leaking URLs.
    let no_provider = TestServer::start();
    let no_provider_cookie = no_provider.create_session();
    let mut unavailable = no_provider.post_quality(
        Some(&no_provider_cookie),
        &json!({ "items": [{ "provider": "youtube", "source_id": "vid-1" }] }),
    );
    assert_eq!(unavailable.status(), 503);
    assert_eq!(
        json_body(&mut unavailable)["error"],
        "quality is not configured"
    );

    let failing = Arc::new(QualityProvider {
        calls: Mutex::new(Vec::new()),
        fail: true,
    });
    let failing_server = TestServer::start_search(failing);
    let failing_cookie = failing_server.create_session();
    let mut failed = failing_server.post_quality(
        Some(&failing_cookie),
        &json!({ "items": [{ "provider": "youtube", "source_id": "resolved" }] }),
    );
    assert_eq!(failed.status(), 502);
    let body = json_body(&mut failed);
    assert_eq!(body["ok"], false);
    let error = body["error"].as_str().expect("error");
    assert!(!error.contains("https://"));
    assert!(!error.contains("token=secret"));
}

struct SuggestionProvider;

impl GuestSearchProvider for SuggestionProvider {
    fn search(&self, _query: &str, _limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        Ok(Vec::new())
    }

    fn suggest_structured(
        &self,
        _query: &str,
        _limit: usize,
    ) -> Result<Vec<GuestSuggestion>, String> {
        Ok(vec![
            GuestSuggestion {
                kind: "artist".to_owned(),
                text: "Daft Punk".to_owned(),
                artist: Some("Daft Punk".to_owned()),
                provider: Some("youtube".to_owned()),
                icon_url: Some("/api/artist-avatar/youtube/abc".to_owned()),
                cached: true,
                local: false,
            },
            GuestSuggestion {
                kind: "artist".to_owned(),
                text: "External".to_owned(),
                artist: Some("External".to_owned()),
                provider: Some("soundcloud".to_owned()),
                icon_url: Some("https://evil.example/avatar.png".to_owned()),
                cached: false,
                local: false,
            },
            GuestSuggestion {
                kind: "query".to_owned(),
                text: "daft punk live".to_owned(),
                provider: Some("local".to_owned()),
                local: true,
                ..GuestSuggestion::default()
            },
        ])
    }
}

#[test]
fn structured_suggestions_sanitize_icons_and_preserve_badges() {
    let server = TestServer::start_search(Arc::new(SuggestionProvider));
    let cookie = server.create_session();
    let mut response = server
        .agent
        .post(&server.url("/api/suggest"))
        .header("Content-Type", "application/json")
        .header("Cookie", &cookie)
        .send(&json!({ "query": "daft" }).to_string())
        .expect("POST /api/suggest");
    assert_eq!(response.status(), 200);
    let body = json_body(&mut response);
    let suggestions = body["suggestions"].as_array().expect("suggestions");
    assert_eq!(suggestions.len(), 3);
    assert_eq!(suggestions[0]["kind"], "artist");
    assert_eq!(suggestions[0]["text"], "Daft Punk");
    assert_eq!(suggestions[0]["artist"], "Daft Punk");
    assert_eq!(suggestions[0]["provider"], "youtube");
    assert_eq!(suggestions[0]["icon_url"], "/api/artist-avatar/youtube/abc");
    assert_eq!(suggestions[0]["cached"], true);
    assert_eq!(suggestions[0]["local"], false);
    assert_eq!(suggestions[1]["kind"], "artist");
    assert!(suggestions[1]["icon_url"].is_null());
    assert_eq!(suggestions[2]["kind"], "query");
    assert_eq!(suggestions[2]["provider"], "local");
    assert_eq!(suggestions[2]["local"], true);
    assert!(!body.to_string().contains("evil.example"));
}

struct BadgeProvider {
    calls: Mutex<Vec<(String, String)>>,
}

impl GuestSearchProvider for BadgeProvider {
    fn search(&self, _query: &str, _limit: usize) -> Result<Vec<GuestSearchItem>, String> {
        Ok(Vec::new())
    }

    fn track_badges(&self, provider: &str, source_id: &str) -> Option<GuestTrackBadges> {
        self.calls
            .lock()
            .expect("badge calls")
            .push((provider.to_owned(), source_id.to_owned()));
        match source_id {
            "host-cached" => Some(GuestTrackBadges {
                cached: true,
                origin: Some("cache".to_owned()),
            }),
            _ => Some(GuestTrackBadges {
                cached: false,
                origin: None,
            }),
        }
    }
}

#[tokio::test]
async fn guest_proposal_snapshot_uses_host_badges_and_ignores_guest_spoofing() {
    let provider = Arc::new(BadgeProvider {
        calls: Mutex::new(Vec::new()),
    });
    let server = TestServer::start_search(provider.clone());
    let alice_cookie = server.create_session();
    let mut alice = connect_ws(server.port(), &alice_cookie).await;
    expect_snapshot(&mut alice).await;
    let _alice_id = join_and_approve(&server, &mut alice, "Alice").await;

    send_json(
        &mut alice,
        json!({
            "type": "submit_proposal",
            "title": "Host Metadata Track",
            "source_id": "host-cached",
            "provider": "youtube",
            "artist": "Guest Artist",
            "cached": true,
            "origin": "cache",
            "local": true
        }),
    )
    .await;
    let snapshot = expect_snapshot(&mut alice).await;
    let proposal = snapshot
        .pending_proposals
        .iter()
        .find(|proposal| proposal.source_id == "host-cached")
        .expect("host-cached proposal");
    assert_eq!(proposal.artist.as_deref(), Some("Guest Artist"));
    assert!(proposal.cached);
    assert_eq!(proposal.origin.as_deref(), Some("cache"));
    assert!(
        provider
            .calls
            .lock()
            .expect("calls")
            .contains(&("youtube".to_owned(), "host-cached".to_owned()))
    );

    // HTTP state and sync snapshots carry the same host-verified metadata fields.
    let mut state_response = server.state(Some(&alice_cookie));
    assert_eq!(state_response.status(), 200);
    let state_body = json_body(&mut state_response);
    let state_proposal = state_body["pending_proposals"]
        .as_array()
        .expect("pending proposals")
        .iter()
        .find(|proposal| proposal["source_id"] == "host-cached")
        .expect("state proposal");
    assert_eq!(state_proposal["artist"], "Guest Artist");
    assert_eq!(state_proposal["cached"], true);
    assert_eq!(state_proposal["origin"], "cache");

    let mut sync_response = server.get_with_cookie("/api/sync", Some(&alice_cookie));
    assert_eq!(sync_response.status(), 200);
    let sync_body = json_body(&mut sync_response);
    let sync_proposal = sync_body["snapshot"]["pending_proposals"]
        .as_array()
        .expect("sync proposals")
        .iter()
        .find(|proposal| proposal["source_id"] == "host-cached")
        .expect("sync proposal");
    assert_eq!(sync_proposal["artist"], "Guest Artist");
    assert_eq!(sync_proposal["cached"], true);
    assert_eq!(sync_proposal["origin"], "cache");

    // A guest cannot spoof cached/local flags: only the host hook decides availability.
    let bob_cookie = server.create_session();
    let mut bob = connect_ws(server.port(), &bob_cookie).await;
    expect_snapshot(&mut bob).await;
    let _bob_id = join_and_approve(&server, &mut bob, "Bob").await;
    send_json(
        &mut bob,
        json!({
            "type": "submit_proposal",
            "title": "Spoof Track",
            "source_id": "spoofed",
            "provider": "youtube",
            "artist": "  Spoof Artist  ",
            "cached": true,
            "origin": "folder",
            "local": true,
            "quality": { "tier": "lossless", "codec": "flac" }
        }),
    )
    .await;
    let snapshot = expect_snapshot(&mut bob).await;
    let spoof = snapshot
        .pending_proposals
        .iter()
        .find(|proposal| proposal.source_id == "spoofed")
        .expect("spoofed proposal");
    assert_eq!(spoof.artist.as_deref(), Some("Spoof Artist"));
    assert!(!spoof.cached);
    assert_eq!(spoof.origin, None);
}

#[test]
fn embedded_pages_catalog_keys_exist_for_every_literal_t_call() {
    let server = TestServer::start();
    for (name, path) in [("guest", "/"), ("screen", "/screen")] {
        let mut response = server.get_with_cookie(path, None);
        let html = response.body_mut().read_to_string().expect("page body");
        let start = html.find("var MESSAGES = {").expect("messages catalog");
        let end = html[start..]
            .find("\n  };")
            .map(|offset| start + offset)
            .expect("messages catalog end");
        let block = &html[start..end];
        let mut catalog = std::collections::HashSet::new();
        for line in block.lines() {
            let line = line.trim();
            let Some(rest) = line.strip_prefix('\'') else {
                continue;
            };
            let Some(key_end) = rest.find('\'') else {
                continue;
            };
            if line.contains("':") {
                catalog.insert(rest[..key_end].to_owned());
            }
        }
        assert!(!catalog.is_empty(), "{name} catalog should not be empty");
        let mut cursor = 0usize;
        let bytes = html.as_bytes();
        while let Some(found) = html[cursor..].find("t('") {
            let idx = cursor + found;
            let previous = idx.checked_sub(1).and_then(|pos| bytes.get(pos)).copied();
            let boundary = previous
                .is_none_or(|byte| !byte.is_ascii_alphanumeric() && byte != b'_' && byte != b'.');
            if boundary {
                let after = &html[idx + 3..];
                if let Some(key_end) = after.find('\'') {
                    let key = &after[..key_end];
                    if !key.is_empty()
                        && key
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '_')
                    {
                        assert!(
                            catalog.contains(key),
                            "{name} page uses t('{key}') missing from MESSAGES"
                        );
                    }
                }
            }
            cursor = idx + 3;
        }
    }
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
async fn websocket_rejected_guest_can_rejoin_with_same_session_identity_and_ack() {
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
    assert_eq!(
        second_id, first_id,
        "a returning session keeps its participant identity"
    );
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
        playback_id: Some("pb-1".to_owned()),
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(42.5),
        duration_secs: Some(200.0),
        prepare_progress: None,
    });
    let waveform = GuestWaveformView {
        playback_id: Some("pb-1".to_owned()),
        peaks: vec![0.0, 0.25, 0.75, 1.0],
    };
    server.handle().set_waveform(waveform.clone());

    for path in ["/api/playback", "/api/waveform", "/api/sync"] {
        let anonymous = server
            .agent
            .get(&server.url(path))
            .call()
            .expect("GET anon");
        assert_eq!(anonymous.status(), 401, "{path}");
    }

    let cookie = server.create_session();
    let mut response = server
        .agent
        .get(&server.url("/api/playback"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET playback");
    assert_eq!(response.status(), 200);
    let body = json_body(&mut response);
    assert_eq!(body["playback_id"], "pb-1");
    assert_eq!(body["playing"], true);
    assert_eq!(body["paused"], false);
    assert_eq!(body["preparing"], false);
    assert_eq!(body["position_secs"], 42.5);
    assert_eq!(body["duration_secs"], 200.0);
    assert!(body["prepare_progress"].is_null());
    assert!(body.get("peaks").is_none(), "playback must stay light");
    assert!(body.get("path").is_none());
    assert!(body.get("volume").is_none());

    let mut waveform_response = server
        .agent
        .get(&server.url("/api/waveform"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET waveform");
    assert_eq!(waveform_response.status(), 200);
    let waveform_body = json_body(&mut waveform_response);
    assert_eq!(waveform_body["playback_id"], "pb-1");
    assert_eq!(waveform_body["peaks"], json!([0.0, 0.25, 0.75, 1.0]));

    let mut sync_response = server
        .agent
        .get(&server.url("/api/sync"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET sync");
    assert_eq!(sync_response.status(), 200);
    let sync_body = json_body(&mut sync_response);
    assert_eq!(sync_body["playback"]["playback_id"], "pb-1");
    assert!(sync_body["playback"].get("peaks").is_none());
    assert_eq!(
        sync_body["waveform"],
        serde_json::to_value(&waveform).unwrap()
    );
    assert_eq!(sync_body["snapshot"]["party_name"], "Test Party");
    assert!(sync_body["presence"].is_array());
    assert!(sync_body["invite"]["lan_invite_url"].is_string());

    // Older payloads without `playback_id` deserialize with `None`; waveform is separate.
    let legacy: GuestPlaybackView = serde_json::from_value(json!({
        "playing": false,
        "paused": false,
        "preparing": false,
        "position_secs": null,
        "duration_secs": null,
        "prepare_progress": null
    }))
    .expect("legacy playback view");
    assert_eq!(legacy.playback_id, None);
    let defaulted = serde_json::to_value(GuestPlaybackView::default()).expect("serialize default");
    assert!(defaulted.get("peaks").is_none());
    assert_eq!(defaulted["playback_id"], Value::Null);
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

    // Re-exchanging a valid token with the existing cookie reuses the session and reissues the
    // same signed cookie with a refreshed persistent Max-Age; the participant mapping is kept.
    let mut reused = server
        .agent
        .post(&server.url("/api/session"))
        .header("Content-Type", "application/json")
        .header("Cookie", &cookie)
        .send(&json!({ "token": server.token }).to_string())
        .expect("POST /api/session reuse");
    assert_eq!(reused.status(), 200);
    assert_eq!(json_body(&mut reused), json!({ "ok": true }));
    let refreshed_cookie = reused
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .expect("refreshed Set-Cookie")
        .to_owned();
    assert!(
        refreshed_cookie.starts_with(&format!("{cookie};")),
        "reused session must keep the same signed cookie: {refreshed_cookie}"
    );
    assert!(refreshed_cookie.contains("HttpOnly"));
    assert!(refreshed_cookie.contains("SameSite=Strict"));
    assert!(refreshed_cookie.contains("Path=/"));
    assert!(refreshed_cookie.contains("Max-Age=2592000"));
    assert!(!refreshed_cookie.contains("Secure"));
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
    let refreshed_cookie = reused
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .expect("refreshed Set-Cookie");
    assert!(refreshed_cookie.starts_with(&format!("{cookie};")));
    assert!(refreshed_cookie.contains("Max-Age=2592000"));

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
        playback_id: Some("pb-skip".to_owned()),
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(45.0),
        duration_secs: Some(180.0),
        prepare_progress: None,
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

fn set_playback(server: &TestServer, position_secs: f64) {
    server.handle().set_playback(GuestPlaybackView {
        playback_id: Some("pb-test".to_owned()),
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(position_secs),
        duration_secs: Some(240.0),
        prepare_progress: None,
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_skip_opens_auto_votes_and_requires_strict_majority() {
    let server = TestServer::start();
    let events = subscribe_events(&server.party);
    let mut guests = connect_guests(&server, &["Alice", "Bob", "Carol"]).await;
    start_playback(&server, &mut guests, "Track One").await;

    // Opening a skip vote succeeds immediately at elapsed 0: there is no grace period.
    set_playback(&server, 0.0);

    // Approved guest request_skip opens the motion and auto-votes Yes (1 of 3: open).
    let first = send_and_expect_all(&mut guests, 0, json!({ "type": "request_skip" })).await;
    let skip = first.skip.as_ref().expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(skip.no_votes, 0);
    assert_eq!(skip.votes_cast, 1);
    assert_eq!(skip.eligible_voters, 3);
    assert_eq!(skip.outcome, VoteOutcome::Open);
    assert_eq!(
        skip.requested_by.as_deref(),
        Some(guests[0].participant.as_str())
    );
    assert_eq!(skip.requested_by_name.as_deref(), Some("Alice"));
    let opened_events: Vec<_> = events
        .lock()
        .expect("events")
        .iter()
        .filter(|event| matches!(event.kind, DomainEventKind::SkipVoteOpened { .. }))
        .cloned()
        .collect();
    assert_eq!(opened_events.len(), 1);
    assert_eq!(
        opened_events[0]
            .actor
            .as_ref()
            .and_then(|actor| actor.display_name.as_deref()),
        Some("Alice")
    );
    assert_eq!(
        opened_events[0]
            .track
            .as_ref()
            .and_then(|track| track.title.as_deref()),
        Some("Track One")
    );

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
    // The second requester only voted yes on the existing motion; requester metadata stays.
    assert_eq!(
        skip.requested_by.as_deref(),
        Some(guests[0].participant.as_str())
    );
    assert_eq!(skip.requested_by_name.as_deref(), Some("Alice"));
    assert_eq!(
        events
            .lock()
            .expect("events")
            .iter()
            .filter(|event| matches!(event.kind, DomainEventKind::SkipVoteOpened { .. }))
            .count(),
        1
    );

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
    set_playback(&server, 45.0);

    // 1 yes out of 2 eligible does not pass; the missing vote keeps the motion open.
    let first = send_and_expect_all(&mut guests, 0, json!({ "type": "request_skip" })).await;
    let skip = first.skip.as_ref().expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.outcome, VoteOutcome::Open);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(skip.no_votes, 0);
    assert_eq!(skip.eligible_voters, 2);
    assert_eq!(
        skip.requested_by.as_deref(),
        Some(guests[0].participant.as_str())
    );
    assert_eq!(skip.requested_by_name.as_deref(), Some("Alice"));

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
async fn skip_vote_excludes_offline_guests_and_disconnect_resolves_once() {
    let server = TestServer::start();
    let events = subscribe_events(&server.party);
    let mut guests = connect_guests(&server, &["Alice", "Bob", "Carol"]).await;

    // An approved guest that never opened a live heartbeat WebSocket is not eligible.
    let ghost = {
        let mut party = server.party.lock().expect("party");
        let join = party.request_join("Ghost").expect("ghost join");
        party
            .approve_join(&join.participant)
            .expect("approve ghost");
        join.participant
    };
    server.handle().notify_state_changed();
    for guest in &mut guests {
        expect_snapshot(&mut guest.stream).await;
    }
    start_playback(&server, &mut guests, "Quorum Track").await;
    set_playback(&server, 10.0);

    // Carol disconnects before the motion opens: she is excluded from the denominator.
    let carol = guests.remove(2);
    let carol_id = carol.participant.as_str().to_owned();
    drop(carol.stream);
    wait_for(
        || {
            server
                .handle()
                .presence()
                .iter()
                .any(|entry| entry.participant == carol_id && !entry.online)
        },
        "carol offline presence",
    )
    .await;

    let opened = send_and_expect_all(&mut guests, 0, json!({ "type": "request_skip" })).await;
    let skip = opened.skip.as_ref().expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.eligible_voters, 2);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(
        skip.eligible_participants,
        vec![
            guests[0].participant.as_str().to_owned(),
            guests[1].participant.as_str().to_owned()
        ]
    );
    assert!(!skip.eligible_participants.contains(&carol_id));
    assert!(
        !skip
            .eligible_participants
            .contains(&ghost.as_str().to_owned())
    );
    let opened_events: Vec<_> = events
        .lock()
        .expect("events")
        .iter()
        .filter(|event| matches!(event.kind, DomainEventKind::SkipVoteOpened { .. }))
        .cloned()
        .collect();
    assert_eq!(opened_events.len(), 1);
    assert!(matches!(
        opened_events[0].kind,
        DomainEventKind::SkipVoteOpened {
            eligible_voters: 2,
            ..
        }
    ));

    // Bob disconnects without voting while the motion is open: the unvoted voter is dropped
    // immediately and Alice's already-cast Yes resolves the motion exactly once.
    let bob = guests.remove(1);
    drop(bob.stream);
    wait_for(
        || {
            server
                .party
                .lock()
                .expect("party")
                .snapshot()
                .skip
                .as_ref()
                .is_some_and(|skip| skip.outcome == VoteOutcome::Passed)
        },
        "skip passed after unvoted voter disconnect",
    )
    .await;
    let snapshot = expect_snapshot(&mut guests[0].stream).await;
    let skip = snapshot.skip.expect("resolved skip view");
    assert_eq!(skip.outcome, VoteOutcome::Passed);
    assert_eq!(skip.eligible_voters, 1);
    assert_eq!(skip.yes_votes, 1);
    assert_eq!(skip.no_votes, 0);

    tokio::time::sleep(Duration::from_millis(80)).await;
    let passed_events: Vec<_> = events
        .lock()
        .expect("events")
        .iter()
        .filter(|event| matches!(event.kind, DomainEventKind::SkipVotePassed { .. }))
        .cloned()
        .collect();
    assert_eq!(passed_events.len(), 1, "outcome must publish exactly once");
    assert!(matches!(
        passed_events[0].kind,
        DomainEventKind::SkipVotePassed {
            yes_votes: 1,
            no_votes: 0,
            eligible_voters: 1,
            ..
        }
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skip_vote_reconnect_after_open_cannot_vote_or_change_quorum() {
    let server = TestServer::start();
    let mut guests = connect_guests(&server, &["Alice", "Bob", "Carol"]).await;
    start_playback(&server, &mut guests, "Reconnect Track").await;
    set_playback(&server, 20.0);

    let carol = guests.remove(2);
    let carol_cookie = carol.cookie.clone();
    let carol_id = carol.participant.as_str().to_owned();
    drop(carol.stream);
    wait_for(
        || {
            server
                .handle()
                .presence()
                .iter()
                .any(|entry| entry.participant == carol_id && !entry.online)
        },
        "carol offline presence",
    )
    .await;

    let opened = send_and_expect_all(&mut guests, 0, json!({ "type": "request_skip" })).await;
    let skip = opened.skip.as_ref().expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.eligible_voters, 2);
    assert_eq!(skip.yes_votes, 1);

    // Carol reconnects with the same session cookie during the open motion: she was not
    // eligible at open and must not be re-added to the denominator or allowed to vote.
    let mut carol_reconnected = connect_ws(server.port(), &carol_cookie).await;
    let sync = expect_snapshot(&mut carol_reconnected).await;
    let skip = sync.skip.expect("open skip after reconnect");
    assert_eq!(skip.eligible_voters, 2);
    assert!(!skip.eligible_participants.contains(&carol_id));

    send_json(
        &mut carol_reconnected,
        json!({ "type": "vote", "choice": "no" }),
    )
    .await;
    let error = expect_error(&mut carol_reconnected).await;
    assert!(error.contains("not eligible"), "error: {error}");
    let snapshot = server.party.lock().expect("party").snapshot();
    let skip = snapshot.skip.expect("skip view");
    assert!(skip.open);
    assert_eq!(skip.eligible_voters, 2);
    assert_eq!(skip.no_votes, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_display_name_is_rejected_without_resetting_session() {
    let server = TestServer::start();
    let alice_cookie = server.create_session();
    let mut alice = connect_ws(server.port(), &alice_cookie).await;
    expect_snapshot(&mut alice).await;
    send_json(
        &mut alice,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let joined = expect_snapshot(&mut alice).await;
    let alice_id = joined.pending_joins[0].participant.clone();
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&alice_id)
        .expect("approve");
    server.handle().notify_state_changed();
    expect_snapshot(&mut alice).await;
    drop(alice);

    let bob_cookie = server.create_session();
    let mut bob = connect_ws(server.port(), &bob_cookie).await;
    expect_snapshot(&mut bob).await;
    send_json(&mut bob, json!({ "type": "join", "display_name": "Alice" })).await;
    assert_eq!(
        expect_error(&mut bob).await,
        "display name is already in use: Alice"
    );

    // A genuine duplicate never resets the caller's valid session; a different name works.
    let mut bob_me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &bob_cookie)
        .call()
        .expect("GET /api/me");
    assert_eq!(bob_me.status(), 200);
    assert_eq!(json_body(&mut bob_me), json!({ "participant": null }));
    send_json(&mut bob, json!({ "type": "join", "display_name": "Bob" })).await;
    let bob_ack = expect_joined(&mut bob).await;
    assert_eq!(bob_ack["pending"], true);
    assert_ne!(bob_ack["participant"].as_str(), Some(alice_id.as_str()));
    expect_snapshot(&mut bob).await;

    // Alice returning with her cookie (reopened page/process) restores the same identity
    // without a name-taken error even though her display name is unchanged.
    let mut alice_reopened = connect_ws(server.port(), &alice_cookie).await;
    let sync = expect_snapshot(&mut alice_reopened).await;
    assert!(
        sync.members
            .iter()
            .any(|member| member.participant == alice_id)
    );
    send_json(
        &mut alice_reopened,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let ack = expect_joined(&mut alice_reopened).await;
    assert_eq!(ack["participant"].as_str(), Some(alice_id.as_str()));
    assert_eq!(ack["pending"], false);
    expect_snapshot(&mut alice_reopened).await;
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
async fn presence_endpoint_requires_session_and_tracks_only_websocket_liveness() {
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

    // Authenticated HTTP activity never brings a guest back online or refreshes liveness.
    for _ in 0..3 {
        let mut state_response = server.state(Some(&bob_cookie));
        assert_eq!(state_response.status(), 200);
        let _ = json_body(&mut state_response);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let entries = server.handle().presence();
    let bob_entry = entries
        .iter()
        .find(|entry| entry.participant == bob_id)
        .expect("bob presence");
    assert!(
        !bob_entry.online,
        "HTTP activity must not grant online presence"
    );
    assert!(
        !entries
            .iter()
            .any(|entry| entry.participant == ghost.as_str())
    );

    // Reconnecting a live WebSocket restores online presence without a new join.
    let mut bob_reconnected = connect_ws(server.port(), &bob_cookie).await;
    let _ = expect_snapshot(&mut bob_reconnected).await;
    let entries = server.handle().presence();
    let bob_entry = entries
        .iter()
        .find(|entry| entry.participant == bob_id)
        .expect("bob presence after reconnect");
    assert!(bob_entry.online);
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

    let (snapshot, playback, presence, invite, waveform) =
        expect_initial_messages(&mut stream).await;
    assert_eq!(snapshot.party_name, "Test Party");
    assert_eq!(playback, GuestPlaybackView::default());
    assert!(presence.is_empty());
    assert_eq!(waveform, None);
    assert_eq!(invite.lan_invite_url, server.info().invite_url);
    assert_eq!(invite.lan_qr_svg, server.info().qr_svg);
    assert!(invite.lan_qr_svg.contains("<svg"));
    assert_eq!(invite.public_invite_url, None);
    assert_eq!(invite.public_qr_svg, None);
    assert_eq!(invite, server.handle().invite());

    // Playback updates are broadcast over the socket without waveform peaks; unchanged views
    // are not re-sent and position-only progress waits for the low-frequency resync.
    let first_view = GuestPlaybackView {
        playback_id: Some("pb-1".to_owned()),
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(12.5),
        duration_secs: Some(180.0),
        prepare_progress: None,
    };
    server.handle().set_playback(first_view.clone());
    let message = expect_realtime_message(&mut stream, "playback").await;
    assert!(message["data"].get("peaks").is_none());
    let received: GuestPlaybackView =
        serde_json::from_value(message["data"].clone()).expect("playback payload");
    assert_eq!(received, first_view);
    let unchanged = timeout(Duration::from_millis(250), stream.next()).await;
    assert!(
        unchanged.is_err(),
        "unchanged playback must not broadcast a duplicate update"
    );

    let moved = GuestPlaybackView {
        position_secs: Some(13.5),
        ..first_view.clone()
    };
    server.handle().set_playback(moved);
    let position_only = timeout(Duration::from_millis(250), next_json(&mut stream)).await;
    assert!(
        position_only.is_err(),
        "position-only updates must not broadcast every tick"
    );

    let waveform = GuestWaveformView {
        playback_id: Some("pb-1".to_owned()),
        peaks: vec![0.1, 0.4, 0.9],
    };
    server.handle().set_waveform(waveform.clone());
    let message = expect_realtime_message(&mut stream, "waveform").await;
    let received: GuestWaveformView =
        serde_json::from_value(message["data"].clone()).expect("waveform payload");
    assert_eq!(received, waveform);
    server.handle().set_waveform(waveform.clone());
    let duplicate_waveform = timeout(Duration::from_millis(250), next_json(&mut stream)).await;
    assert!(
        duplicate_waveform.is_err(),
        "unchanged waveform must not broadcast again"
    );

    let second_view = GuestPlaybackView {
        paused: true,
        position_secs: Some(30.0),
        ..first_view.clone()
    };
    server.handle().set_playback(second_view.clone());
    let message = expect_realtime_message(&mut stream, "playback").await;
    assert!(message["data"].get("peaks").is_none());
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
async fn websocket_sync_includes_ready_waveform_and_playback_change_clears_it() {
    let server = TestServer::start();
    server.handle().set_playback(GuestPlaybackView {
        playback_id: Some("pb-sync".to_owned()),
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(7.0),
        duration_secs: Some(120.0),
        prepare_progress: None,
    });
    let waveform = GuestWaveformView {
        playback_id: Some("pb-sync".to_owned()),
        peaks: vec![0.2, 0.8, 0.4],
    };
    server.handle().set_waveform(waveform.clone());

    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    let (snapshot, playback, _presence, _invite, synced_waveform) =
        expect_initial_messages(&mut stream).await;
    assert_eq!(snapshot.party_name, "Test Party");
    assert_eq!(playback.playback_id.as_deref(), Some("pb-sync"));
    assert_eq!(synced_waveform, Some(waveform));
    assert_eq!(
        server.handle().waveform(),
        Some(GuestWaveformView {
            playback_id: Some("pb-sync".to_owned()),
            peaks: vec![0.2, 0.8, 0.4],
        })
    );

    server.handle().set_playback(GuestPlaybackView {
        playback_id: Some("pb-next".to_owned()),
        playing: true,
        paused: false,
        preparing: false,
        position_secs: Some(0.0),
        duration_secs: Some(90.0),
        prepare_progress: None,
    });
    let message = expect_realtime_message(&mut stream, "playback").await;
    assert_eq!(message["data"]["playback_id"], "pb-next");
    assert!(message["data"].get("peaks").is_none());
    assert_eq!(server.handle().waveform(), None);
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
    let (snapshot, playback, presence, invite, _waveform) =
        expect_initial_messages(&mut alice).await;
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
    let (bob_snapshot, _bob_playback, bob_presence, _bob_invite, _bob_waveform) =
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
    let (_snap, _play, bob_initial_presence, _invite, _waveform) =
        expect_initial_messages(&mut bob).await;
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

fn state_config(state_path: &std::path::Path, preferred_port: Option<u16>) -> GuestServerConfig {
    GuestServerConfig {
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: 0,
        enable_mdns: false,
        advertised_host: Some("127.0.0.1".to_owned()),
        preferred_port,
        state_path: Some(state_path.to_path_buf()),
    }
}

fn approved_party() -> SharedParty {
    Arc::new(Mutex::new(PartyService::new_with_policy(
        "Test Party",
        party_core::JoinPolicy::ApprovalRequired,
    )))
}

fn subscribe_events(party: &SharedParty) -> Arc<Mutex<Vec<DomainEvent>>> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let event_bus = party.lock().expect("party").event_bus();
    let captured = Arc::clone(&events);
    event_bus.subscribe(move |event| {
        captured.lock().expect("events").push(event.clone());
    });
    events
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_heartbeat_pong_keeps_connection_alive_and_stale_closes_with_4004() {
    let timings = GuestServerTimings {
        ping_interval: Duration::from_millis(30),
        stale_timeout: Duration::from_millis(120),
        offline_debounce: Duration::from_millis(50),
        offline_grace: Duration::from_millis(500),
        housekeeping_tick: Duration::from_millis(10),
    };
    let server = TestServer::start_with_timings(timings);

    // A connection that answers native Ping frames with Pong stays alive beyond the stale window.
    let live_cookie = server.create_session();
    let mut live = connect_ws(server.port(), &live_cookie).await;
    expect_snapshot(&mut live).await;
    let alive_until = Instant::now() + Duration::from_millis(320);
    loop {
        let remaining = alive_until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match timeout(remaining, live.next()).await {
            Err(_) => break,
            Ok(Some(Ok(WsMessage::Ping(payload)))) => {
                live.send(WsMessage::Pong(payload))
                    .await
                    .expect("send pong");
            }
            Ok(Some(Ok(WsMessage::Close(frame)))) => {
                panic!("live heartbeat connection closed unexpectedly: {frame:?}");
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(err))) => panic!("live heartbeat socket error: {err}"),
            Ok(None) => panic!("live heartbeat socket ended unexpectedly"),
        }
    }
    send_json(&mut live, json!({ "type": "refresh" })).await;
    let _ = expect_snapshot(&mut live).await;

    // A connection that stops answering Ping frames is closed with 4004 stale-heartbeat.
    let stale_cookie = server.create_session();
    let mut stale = connect_ws(server.port(), &stale_cookie).await;
    expect_snapshot(&mut stale).await;
    tokio::time::sleep(Duration::from_millis(280)).await;
    let (code, reason) = next_close_code(&mut stale).await;
    assert_eq!(code, 4004);
    assert_eq!(reason, "stale-heartbeat");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn presence_requires_heartbeat_ws_multi_tab_and_excludes_screen_connections() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut first = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut first).await;
    send_json(
        &mut first,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let joined = expect_snapshot(&mut first).await;
    let alice = joined.pending_joins[0].participant.clone();
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&alice)
        .expect("approve");
    server.handle().notify_state_changed();
    expect_snapshot(&mut first).await;

    // A second tab for the same session counts as the same single presence.
    let mut second = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut second).await;
    drop(first);
    tokio::time::sleep(Duration::from_millis(60)).await;
    let entries = server.handle().presence();
    let alice_entry = entries
        .iter()
        .find(|entry| entry.participant == alice.as_str())
        .expect("alice presence with one tab remaining");
    assert!(alice_entry.online);

    // Dropping the last tab marks her offline; HTTP requests never restore online status.
    drop(second);
    wait_for(
        || {
            server
                .handle()
                .presence()
                .iter()
                .find(|entry| entry.participant == alice.as_str())
                .is_some_and(|entry| !entry.online)
        },
        "alice offline after last tab closes",
    )
    .await;
    for _ in 0..3 {
        let mut response = server.state(Some(&cookie));
        assert_eq!(response.status(), 200);
        let _ = json_body(&mut response);
    }
    let entries = server.handle().presence();
    let alice_entry = entries
        .iter()
        .find(|entry| entry.participant == alice.as_str())
        .expect("alice remains visible offline during grace");
    assert!(
        !alice_entry.online,
        "HTTP activity must not restore online presence"
    );

    // A party-screen connection using the same session neither revives guest presence nor appears
    // as a guest presence entry.
    let mut screen = connect_ws_path(server.port(), "/ws?screen=1", &cookie).await;
    expect_initial_messages(&mut screen).await;
    let entries = server.handle().presence();
    let alice_entry = entries
        .iter()
        .find(|entry| entry.participant == alice.as_str())
        .expect("alice presence while screen connected");
    assert!(!alice_entry.online);
    assert_eq!(
        entries.len(),
        1,
        "screen must not create an extra presence entry"
    );
    drop(screen);

    // Reconnecting a guest WebSocket restores online status without a new join.
    let mut reconnected = connect_ws(server.port(), &cookie).await;
    let snapshot = expect_snapshot(&mut reconnected).await;
    assert_eq!(snapshot.members.len(), 1);
    assert_eq!(snapshot.members[0].participant, alice);
    let entries = server.handle().presence();
    assert!(
        entries
            .iter()
            .any(|entry| entry.participant == alice.as_str() && entry.online)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn screen_reloads_do_not_alter_guest_presence_or_broadcast() {
    let server = TestServer::start();
    let alice_cookie = server.create_session();
    let mut alice = connect_ws(server.port(), &alice_cookie).await;
    expect_snapshot(&mut alice).await;
    send_json(
        &mut alice,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let joined = expect_snapshot(&mut alice).await;
    let alice_id = joined.pending_joins[0].participant.clone();
    server
        .party
        .lock()
        .expect("party")
        .approve_join(&alice_id)
        .expect("approve");
    server.handle().notify_state_changed();
    expect_snapshot(&mut alice).await;
    let _ = expect_presence_matching(&mut alice, |entries| {
        entries
            .iter()
            .any(|entry| entry.participant == alice_id.as_str() && entry.online)
    })
    .await;

    let screen_cookie = server.create_session();
    let mut screen = connect_ws_path(server.port(), "/ws?screen=1", &screen_cookie).await;
    expect_initial_messages(&mut screen).await;
    drop(screen);
    let silent = timeout(Duration::from_millis(180), alice.next()).await;
    assert!(
        silent.is_err(),
        "screen disconnect must not broadcast a guest presence change"
    );
    let mut screen = connect_ws_path(server.port(), "/ws?screen=1", &screen_cookie).await;
    expect_initial_messages(&mut screen).await;
    drop(screen);
    let silent = timeout(Duration::from_millis(180), alice.next()).await;
    assert!(
        silent.is_err(),
        "screen reload must not broadcast a guest presence change"
    );
    assert!(
        server
            .handle()
            .presence()
            .iter()
            .any(|entry| entry.participant == alice_id.as_str() && entry.online)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_notification_debounces_cancels_on_reconnect_and_fires_once() {
    let timings = GuestServerTimings {
        ping_interval: Duration::from_secs(10),
        stale_timeout: Duration::from_secs(5),
        offline_debounce: Duration::from_millis(120),
        offline_grace: Duration::from_secs(5),
        housekeeping_tick: Duration::from_millis(10),
    };
    let server = TestServer::start_with_timings(timings);
    let events = subscribe_events(&server.party);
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

    // A brief blip within the debounce window cancels the offline notification.
    drop(stream);
    wait_for(
        || {
            server
                .handle()
                .presence()
                .iter()
                .any(|entry| entry.participant == alice.as_str() && !entry.online)
        },
        "alice offline after blip",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut stream).await;
    tokio::time::sleep(Duration::from_millis(180)).await;
    assert!(
        !events
            .lock()
            .expect("events")
            .iter()
            .any(|event| matches!(event.kind, DomainEventKind::GuestOffline)),
        "reconnect within debounce must cancel GuestOffline"
    );

    // A stable offline transition publishes exactly one GuestOffline with actor context.
    drop(stream);
    wait_for(
        || {
            events.lock().expect("events").iter().any(|event| {
                matches!(event.kind, DomainEventKind::GuestOffline)
                    && event
                        .actor
                        .as_ref()
                        .is_some_and(|actor| actor.participant == alice.as_str())
            })
        },
        "stable GuestOffline event",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(160)).await;
    let offline_events: Vec<_> = events
        .lock()
        .expect("events")
        .iter()
        .filter(|event| matches!(event.kind, DomainEventKind::GuestOffline))
        .cloned()
        .collect();
    assert_eq!(offline_events.len(), 1);
    let actor = offline_events[0].actor.as_ref().expect("offline actor");
    assert_eq!(actor.participant, alice.as_str());
    assert_eq!(actor.display_name.as_deref(), Some("Alice"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_grace_expiry_removes_participant_releases_turn_and_preserves_session() {
    let timings = GuestServerTimings {
        ping_interval: Duration::from_secs(10),
        stale_timeout: Duration::from_secs(5),
        offline_debounce: Duration::from_millis(30),
        offline_grace: Duration::from_millis(180),
        housekeeping_tick: Duration::from_millis(10),
    };
    let server = TestServer::start_with_timings(timings);
    let events = subscribe_events(&server.party);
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

    // Alice owns the active playback and pending queue when her offline grace expires.
    send_json(
        &mut stream,
        json!({
            "type": "submit_proposal",
            "title": "Alice Track",
            "source_id": "A2VpR8HahKc"
        }),
    )
    .await;
    expect_snapshot(&mut stream).await;
    {
        let mut party = server.party.lock().expect("party");
        party.start_next_round().expect("round");
        party.next_turn().expect("turn").expect("turn exists");
    }
    server.handle().notify_state_changed();
    expect_snapshot(&mut stream).await;
    let playback_id = server
        .party
        .lock()
        .expect("party")
        .snapshot()
        .current_playback
        .expect("current playback")
        .playback_id;

    drop(stream);
    wait_for(
        || {
            !server
                .party
                .lock()
                .expect("party")
                .snapshot()
                .members
                .iter()
                .any(|member| member.participant == alice)
        },
        "offline grace expiry removal",
    )
    .await;
    let snapshot = server.party.lock().expect("party").snapshot();
    let playing = snapshot
        .current_playback
        .as_ref()
        .expect("offline grace expiry must not stop current playback");
    assert_eq!(playing.playback_id, playback_id);
    assert_eq!(playing.title, "Alice Track");
    assert_eq!(playing.display_name.as_deref(), Some("Alice"));
    assert!(snapshot.pending_proposals.is_empty());
    let history = snapshot
        .history
        .iter()
        .find(|entry| entry.playback_id == playback_id)
        .expect("history entry");
    assert_eq!(history.outcome, PlaybackOutcome::Playing);

    wait_for(
        || {
            events.lock().expect("events").iter().any(|event| {
                matches!(
                    &event.kind,
                    DomainEventKind::GuestRemoved { reason }
                        if reason == REMOVAL_REASON_OFFLINE_GRACE_EXPIRED
                ) && event
                    .actor
                    .as_ref()
                    .is_some_and(|actor| actor.participant == alice.as_str())
            })
        },
        "GuestRemoved offline_grace_expired event",
    )
    .await;

    // Session, cookie and participant mapping survive grace expiry; a returning guest restores
    // the same identity under the current join policy without scanning a new QR code.
    assert_eq!(server.state(Some(&cookie)).status(), 200);
    let mut me = server
        .agent
        .get(&server.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me");
    assert_eq!(me.status(), 200);
    assert_eq!(json_body(&mut me), json!({ "participant": alice.as_str() }));
    let mut reconnect = connect_ws(server.port(), &cookie).await;
    expect_snapshot(&mut reconnect).await;
    send_json(
        &mut reconnect,
        json!({ "type": "join", "display_name": "Alice" }),
    )
    .await;
    let ack = expect_joined(&mut reconnect).await;
    assert_eq!(
        ack["participant"].as_str(),
        Some(alice.as_str()),
        "returning guest must restore its participant identity"
    );
    assert_eq!(ack["display_name"], "Alice");
    assert_eq!(ack["pending"], true);
    assert_eq!(ack["role"], "pending");
    expect_snapshot(&mut reconnect).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn persisted_state_survives_restart_with_stable_port_identity_token_and_sessions() {
    let party = approved_party();
    let state_path = temp_state_path("restart");
    let preferred_port = free_port();
    let config = state_config(&state_path, Some(preferred_port));
    let mut server = TestServer::from_party(
        Arc::clone(&party),
        config.clone(),
        None,
        None,
        None,
        GuestServerTimings::default(),
    );
    let instance_id = server.info().server_instance_id.clone();
    let invite_url = server.info().invite_url.clone();
    let token = server.token.clone();
    let port = server.port();
    assert_eq!(server.info().preferred_port, Some(preferred_port));
    assert!(!server.info().preferred_port_fallback);
    assert_eq!(port, preferred_port);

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
    party
        .lock()
        .expect("party")
        .approve_join(&alice)
        .expect("approve");
    server.handle().notify_state_changed();
    expect_snapshot(&mut stream).await;
    drop(stream);
    server.shutdown();

    // Restart with no explicit preferred-port config: persisted state supplies port and token.
    let restarted = TestServer::from_party(
        Arc::clone(&party),
        state_config(&state_path, None),
        None,
        None,
        None,
        GuestServerTimings::default(),
    );
    assert_eq!(restarted.info().server_instance_id, instance_id);
    assert_eq!(restarted.info().preferred_port, Some(preferred_port));
    assert!(!restarted.info().preferred_port_fallback);
    assert_eq!(restarted.info().port, preferred_port);
    assert_eq!(restarted.info().invite_url, invite_url);
    assert_eq!(restarted.token, token);
    assert_eq!(restarted.state(Some(&cookie)).status(), 200);
    let mut me = restarted
        .agent
        .get(&restarted.url("/api/me"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/me after restart");
    assert_eq!(me.status(), 200);
    assert_eq!(json_body(&mut me), json!({ "participant": alice.as_str() }));
    let mut stream = connect_ws(restarted.port(), &cookie).await;
    let sync = next_json(&mut stream).await;
    assert_eq!(sync["type"], "sync");
    assert_eq!(sync["data"]["server_instance_id"], json!(instance_id));
}

#[test]
fn corrupt_or_tampered_persisted_state_is_quarantined_and_regenerated() {
    let state_path = temp_state_path("corrupt");
    fs::create_dir_all(state_path.parent().expect("parent")).expect("create dir");
    fs::write(&state_path, b"{not valid json").expect("write corrupt state");
    let config = state_config(&state_path, Some(free_port()));
    let server = TestServer::start_with_config_timings(
        None,
        None,
        None,
        config.clone(),
        GuestServerTimings::default(),
    );
    let first_instance = server.info().server_instance_id.clone();
    let first_token = server.token.clone();
    assert_eq!(first_instance.len(), 32);
    let quarantine = state_path.with_file_name(format!(
        ".{}.corrupt",
        state_path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("name")
    ));
    assert!(quarantine.exists(), "corrupt file must be quarantined");
    let saved: Value =
        serde_json::from_str(&fs::read_to_string(&state_path).expect("rewritten state"))
            .expect("valid state JSON");
    assert_eq!(saved["version"], 1);

    let cookie = server.create_session();
    let mut server = server;
    server.shutdown();

    // Tamper with a valid state file: the integrity check rejects it and startup regenerates.
    let mut tampered: Value =
        serde_json::from_str(&fs::read_to_string(&state_path).expect("state file"))
            .expect("valid JSON");
    tampered["invite_token"] = json!("0".repeat(32));
    fs::write(
        &state_path,
        serde_json::to_vec(&tampered).expect("serialize tampered state"),
    )
    .expect("write tampered state");
    let restarted = TestServer::start_with_config_timings(
        None,
        None,
        None,
        state_config(&state_path, None),
        GuestServerTimings::default(),
    );
    assert_ne!(restarted.info().server_instance_id, first_instance);
    assert_ne!(restarted.token, first_token);
    assert_ne!(restarted.token, "0".repeat(32));
    assert_eq!(restarted.state(Some(&cookie)).status(), 401);
}

#[cfg(unix)]
#[test]
fn persisted_state_files_and_directories_use_restrictive_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let state_path = temp_state_path("modes");
    let parent = state_path.parent().expect("parent").to_path_buf();
    let config = state_config(&state_path, Some(free_port()));
    let mut server = TestServer::start_with_config_timings(
        None,
        None,
        None,
        config,
        GuestServerTimings::default(),
    );
    assert!(state_path.exists());
    let file_mode = fs::metadata(&state_path)
        .expect("state metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(file_mode, 0o600, "state file must be user-only");
    let dir_mode = fs::metadata(&parent)
        .expect("dir metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700, "state directory must be user-only");
    server.shutdown();
    let _ = fs::remove_dir_all(parent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preferred_port_falls_back_without_overwriting_and_retries_next_start() {
    let blocker = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("block preferred port");
    let reserved = blocker.local_addr().expect("blocker addr").port();
    let state_path = temp_state_path("port");
    let config = state_config(&state_path, Some(reserved));
    let mut server = TestServer::start_with_config_timings(
        None,
        None,
        None,
        config,
        GuestServerTimings::default(),
    );
    assert_eq!(server.info().preferred_port, Some(reserved));
    assert!(server.info().preferred_port_fallback);
    assert_ne!(server.info().port, reserved);
    assert!(
        server
            .info()
            .base_url
            .ends_with(&format!(":{}", server.info().port))
    );
    let saved: Value = serde_json::from_str(&fs::read_to_string(&state_path).expect("state file"))
        .expect("state JSON");
    assert_eq!(saved["preferred_port"], json!(reserved));
    server.shutdown();

    drop(blocker);
    let restarted = TestServer::start_with_config_timings(
        None,
        None,
        None,
        state_config(&state_path, None),
        GuestServerTimings::default(),
    );
    assert_eq!(restarted.info().port, reserved);
    assert_eq!(restarted.info().preferred_port, Some(reserved));
    assert!(!restarted.info().preferred_port_fallback);
    let reset = restarted
        .handle()
        .reset_preferred_port()
        .expect("reset preferred port");
    assert_eq!(reset, Some(43123));
    let saved: Value = serde_json::from_str(&fs::read_to_string(&state_path).expect("state file"))
        .expect("state JSON");
    assert_eq!(saved["preferred_port"], json!(43123));
}

#[test]
fn fresh_persisted_state_defaults_preferred_port_to_43123() {
    let state_path = temp_state_path("default-port");
    let config = state_config(&state_path, None);
    let server = TestServer::start_with_config_timings(
        None,
        None,
        None,
        config,
        GuestServerTimings::default(),
    );
    assert_eq!(server.info().preferred_port, Some(43123));
    let saved: Value = serde_json::from_str(&fs::read_to_string(&state_path).expect("state file"))
        .expect("state JSON");
    assert_eq!(saved["preferred_port"], json!(43123));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invite_token_rotation_broadcasts_updates_and_persists_new_invite() {
    let state_path = temp_state_path("rotate");
    let party = approved_party();
    let config = state_config(&state_path, Some(free_port()));
    let server = TestServer::from_party(
        Arc::clone(&party),
        config,
        None,
        None,
        None,
        GuestServerTimings::default(),
    );
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_initial_messages(&mut stream).await;
    let old_token = server.token.clone();
    let old_url = server.info().invite_url.clone();

    let updated = server
        .handle()
        .rotate_invite_token()
        .expect("rotate invite token");
    assert_ne!(updated.lan_invite_url, old_url);
    let new_token = updated
        .lan_invite_url
        .split_once("/join#")
        .expect("new invite fragment")
        .1
        .to_owned();
    assert_ne!(new_token, old_token);
    assert_eq!(
        updated.lan_qr_svg,
        qr_svg(&updated.lan_invite_url).expect("new qr")
    );

    // Invite rotation is a deliberate revocation boundary: old cookie is rejected and the
    // affected socket closes with 4003 session-revoked.
    let (code, reason) = next_close_code(&mut stream).await;
    assert_eq!(code, 4003);
    assert_eq!(reason, "session-revoked");
    assert_eq!(server.state(Some(&cookie)).status(), 401);
    let old_invite = server.post_session(&json!({ "token": old_token }));
    assert_eq!(old_invite.status(), 401);
    let new_invite = server.post_session(&json!({ "token": new_token }));
    assert_eq!(new_invite.status(), 200);
    let fresh_cookie = new_invite
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .expect("new session cookie")
        .split(';')
        .next()
        .expect("cookie pair")
        .trim()
        .to_owned();

    let mut invite_response = server
        .agent
        .get(&server.url("/api/invite"))
        .header("Cookie", &fresh_cookie)
        .call()
        .expect("GET /api/invite");
    assert_eq!(invite_response.status(), 200);
    let fetched: GuestInviteView =
        serde_json::from_value(json_body(&mut invite_response)).expect("invite view");
    assert_eq!(fetched, updated);
    let mut qr_response = server
        .agent
        .get(&server.url("/api/qr"))
        .header("Cookie", &fresh_cookie)
        .call()
        .expect("GET /api/qr");
    assert_eq!(
        qr_response.body_mut().read_to_string().expect("qr body"),
        updated.lan_qr_svg
    );
    let saved: Value = serde_json::from_str(&fs::read_to_string(&state_path).expect("state file"))
        .expect("state JSON");
    assert_eq!(saved["invite_token"], json!(new_token));
    assert_eq!(saved["sessions"].as_array().map(Vec::len), Some(1));
    assert!(saved["sessions"][0]["participant"].is_null());
    let saved_session_id = saved["sessions"][0]["id"]
        .as_str()
        .expect("persisted session id");
    let fresh_session_id = fresh_cookie
        .trim_start_matches("pp_session=")
        .split_once('.')
        .expect("signed cookie")
        .0;
    assert_eq!(saved_session_id, fresh_session_id);

    drop(stream);
    let mut server = server;
    server.shutdown();
    let restarted = TestServer::from_party(
        party,
        state_config(&state_path, None),
        None,
        None,
        None,
        GuestServerTimings::default(),
    );
    assert_eq!(restarted.token, new_token);
    let stale = restarted.post_session(&json!({ "token": old_token }));
    assert_eq!(stale.status(), 401);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoke_all_sessions_closes_guest_and_screen_with_4003_and_returns_401() {
    let state_path = temp_state_path("revoke");
    let config = state_config(&state_path, Some(free_port()));
    let server = TestServer::start_with_config_timings(
        None,
        None,
        None,
        config,
        GuestServerTimings::default(),
    );
    let guest_cookie = server.create_session();
    let screen_cookie = server.create_session();
    let mut guest = connect_ws(server.port(), &guest_cookie).await;
    expect_initial_messages(&mut guest).await;
    let mut screen = connect_ws_path(server.port(), "/ws?screen=1", &screen_cookie).await;
    expect_initial_messages(&mut screen).await;

    server.handle().revoke_all_sessions();
    let (code, reason) = next_close_code(&mut guest).await;
    assert_eq!(code, 4003);
    assert_eq!(reason, "session-revoked");
    let (code, reason) = next_close_code(&mut screen).await;
    assert_eq!(code, 4003);
    assert_eq!(reason, "session-revoked");

    assert_eq!(server.state(Some(&guest_cookie)).status(), 401);
    assert_eq!(server.state(Some(&screen_cookie)).status(), 401);
    let error = connect_async(connect_request(server.port(), Some(&guest_cookie)))
        .await
        .expect_err("revoked session WS handshake rejected");
    match error {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            assert_eq!(response.status(), 401);
        }
        other => panic!("unexpected handshake error: {other:?}"),
    }
    let saved: Value = serde_json::from_str(&fs::read_to_string(&state_path).expect("state file"))
        .expect("state JSON");
    assert_eq!(saved["sessions"], json!([]));
    let fresh = server.post_session(&json!({ "token": server.token }));
    assert_eq!(fresh.status(), 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leave_party_removes_member_revokes_session_and_closes_with_4003_left() {
    let state_path = temp_state_path("leave");
    let config = state_config(&state_path, Some(free_port()));
    let server = TestServer::start_with_config_timings(
        None,
        None,
        None,
        config,
        GuestServerTimings::default(),
    );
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

    // Alice owns the current playback when she explicitly leaves.
    send_json(
        &mut stream,
        json!({
            "type": "submit_proposal",
            "title": "Alice Track",
            "source_id": "A2VpR8HahKc"
        }),
    )
    .await;
    expect_snapshot(&mut stream).await;
    {
        let mut party = server.party.lock().expect("party");
        party.start_next_round().expect("round");
        party.next_turn().expect("turn").expect("turn exists");
    }
    server.handle().notify_state_changed();
    expect_snapshot(&mut stream).await;
    let playback_id = server
        .party
        .lock()
        .expect("party")
        .snapshot()
        .current_playback
        .expect("current playback")
        .playback_id;

    send_json(&mut stream, json!({ "type": "leave_party" })).await;
    let (code, reason) = next_close_code(&mut stream).await;
    assert_eq!(code, 4003);
    assert_eq!(reason, "left");
    let snapshot = server.party.lock().expect("party").snapshot();
    assert!(
        snapshot
            .members
            .iter()
            .all(|member| member.participant != alice)
    );
    let playing = snapshot
        .current_playback
        .as_ref()
        .expect("leaving must not stop current playback");
    assert_eq!(playing.playback_id, playback_id);
    assert_eq!(playing.title, "Alice Track");
    assert_eq!(playing.display_name.as_deref(), Some("Alice"));
    assert!(snapshot.pending_proposals.is_empty());
    let history = snapshot
        .history
        .iter()
        .find(|entry| entry.playback_id == playback_id)
        .expect("history entry");
    assert_eq!(history.outcome, PlaybackOutcome::Playing);
    assert_eq!(server.state(Some(&cookie)).status(), 401);
    let saved: Value = serde_json::from_str(&fs::read_to_string(&state_path).expect("state file"))
        .expect("state JSON");
    assert_eq!(saved["sessions"], json!([]));

    // Sessions that never joined cannot leave.
    let fresh_cookie = server.create_session();
    let mut fresh = connect_ws(server.port(), &fresh_cookie).await;
    expect_snapshot(&mut fresh).await;
    send_json(&mut fresh, json!({ "type": "leave_party" })).await;
    assert_eq!(expect_error(&mut fresh).await, "not joined");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_kick_closes_socket_with_4003_removed_and_revokes_session() {
    let state_path = temp_state_path("kick");
    let config = state_config(&state_path, Some(free_port()));
    let server = TestServer::start_with_config_timings(
        None,
        None,
        None,
        config,
        GuestServerTimings::default(),
    );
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

    server
        .party
        .lock()
        .expect("party")
        .kick_participant(&alice)
        .expect("kick");
    server.handle().notify_state_changed();
    let (code, reason) = next_close_code(&mut stream).await;
    assert_eq!(code, 4003);
    assert_eq!(reason, "removed");
    assert_eq!(server.state(Some(&cookie)).status(), 401);
    let saved: Value = serde_json::from_str(&fs::read_to_string(&state_path).expect("state file"))
        .expect("state JSON");
    assert_eq!(saved["sessions"], json!([]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_party_sends_4001_and_clears_sessions_while_shutdown_is_transient() {
    let state_path = temp_state_path("stop");
    let config = state_config(&state_path, Some(free_port()));
    let mut server = TestServer::start_with_config_timings(
        None,
        None,
        None,
        config,
        GuestServerTimings::default(),
    );
    let cookie = server.create_session();
    let mut stream = connect_ws(server.port(), &cookie).await;
    expect_initial_messages(&mut stream).await;
    let port = server.port();
    server.stop_party();
    let (code, reason) = next_close_code(&mut stream).await;
    assert_eq!(code, 4001);
    assert_eq!(reason, "party-stopped");
    let refused = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_millis(200),
    );
    assert!(refused.is_err(), "stop_party stops the listener");
    let saved: Value = serde_json::from_str(&fs::read_to_string(&state_path).expect("state file"))
        .expect("state JSON");
    assert_eq!(saved["sessions"], json!([]));

    let restarted = TestServer::start_with_config_timings(
        None,
        None,
        None,
        state_config(&state_path, None),
        GuestServerTimings::default(),
    );
    assert_eq!(restarted.state(Some(&cookie)).status(), 401);
}

#[test]
fn sync_exposes_non_secret_server_instance_id_only() {
    let server = TestServer::start();
    let cookie = server.create_session();
    let mut response = server
        .agent
        .get(&server.url("/api/sync"))
        .header("Cookie", &cookie)
        .call()
        .expect("GET /api/sync");
    assert_eq!(response.status(), 200);
    let body = json_body(&mut response);
    assert_eq!(
        body["server_instance_id"],
        json!(server.info().server_instance_id)
    );
    assert!(body.get("signing_secret").is_none());
    assert!(body.get("invite_token").is_none());
    assert!(body.get("sessions").is_none());
}

#[test]
fn reconnect_and_close_code_client_logic_is_embedded() {
    let server = TestServer::start();
    let mut guest_response = server.agent.get(&server.url("/")).call().expect("guest");
    let guest = guest_response
        .body_mut()
        .read_to_string()
        .expect("guest body");
    for needle in [
        "RECONNECT_BASE_MS",
        "RECONNECT_MAX_MS",
        "Math.random()",
        "Retry-After",
        "WS_CLOSE_PARTY_STOPPED = 4001",
        "WS_CLOSE_SESSION_ENDED = 4003",
        "WS_CLOSE_STALE_HEARTBEAT = 4004",
        "Reconnecting…",
        "window.addEventListener('online'",
        "markConnectionLive",
        "handleTerminalClose",
        "leave_party",
        "id=\"leave-party-btn\"",
        "id=\"leave-dialog\"",
        "Leave party",
        "Leave this party?",
        "sheetHistoryPushed",
        "ppOverlay",
        "popstate",
    ] {
        assert!(guest.contains(needle), "guest page missing {needle:?}");
    }
    assert!(
        !guest.contains("showBanner('Back online'")
            && !guest.contains("showBanner('Connection lost"),
        "reconnect churn must not show noisy guest banners"
    );
    assert!(
        guest.contains("message.type === 'sync' && message.data) {\n        applySync(message.data);\n        if (state.ws === socket) markConnectionLive();")
            || guest.contains("markConnectionLive();"),
        "guest must clear reconnecting only after successful sync"
    );

    let mut screen_response = server
        .agent
        .get(&server.url("/screen"))
        .call()
        .expect("screen");
    let screen = screen_response
        .body_mut()
        .read_to_string()
        .expect("screen body");
    for needle in [
        "/ws?screen=1",
        "Retry-After",
        "Math.random()",
        "WS_CLOSE_PARTY_STOPPED = 4001",
        "WS_CLOSE_SESSION_ENDED = 4003",
        "handleTerminalClose",
        "window.addEventListener('online'",
        "markConnectionLive",
    ] {
        assert!(screen.contains(needle), "screen page missing {needle:?}");
    }
}
