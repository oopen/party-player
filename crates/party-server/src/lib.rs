//! `party-server` — embedded guest web server for party-player.
//!
//! The server is started by the Master (Tauri) for the duration of a party and exposes a small,
//! guest-safe surface on the LAN (or any bind address chosen by the host):
//!
//! - `GET /` and `GET /join` serve a self-contained mobile-first guest page (no external assets).
//! - `POST /api/session` exchanges the invite token for an `HttpOnly` session cookie. The token
//!   travels in the URL fragment (`/join#<token>`) so it never reaches server access logs or a
//!   `Referer` header, is compared in constant time and is never logged by this crate.
//! - `GET /api/state` returns the current [`party_node::PartySnapshot`] for a valid session.
//! - `GET /api/playback` returns the guest-safe playback view, including optional waveform
//!   `peaks` for the current track.
//! - `GET /api/presence` returns the lightweight online/last-seen list for approved members.
//! - `POST /api/search` runs a guest query through an optional host-provided
//!   [`GuestSearchProvider`] (or returns 503 when none is configured).
//! - `GET /api/lyrics/current` returns lyrics for the currently playing track through an
//!   optional host-provided [`GuestLyricsProvider`] (or returns 503 when none is configured).
//! - `GET /ws` upgrades to a WebSocket that pushes snapshots and accepts guest actions: `join`,
//!   `submit_proposal` (manual or external with `source_id`), `vote`, `request_skip` and
//!   `refresh`. Host/admin operations are not exposed.
//! - When enabled, `_partyplayer._tcp.local.` is advertised via mDNS with only safe metadata.
//!
//! # Runtime model
//!
//! [`GuestServer::start`] is synchronous and can be called from any thread, whether or not a
//! Tokio runtime context is active (Tauri sync commands, Tauri async commands and plain threads
//! all work).
//!
//! The server always runs on its own dedicated OS thread with a single-threaded Tokio runtime
//! owned by the [`GuestServerHandle`]. This is deliberately chosen over spawning onto the
//! caller's runtime:
//!
//! - guest traffic is isolated from the Master's runtime and can never be starved by (or starve)
//!   host work;
//! - [`GuestServerHandle::shutdown`] is deterministic: it signals shutdown, closes guest
//!   WebSockets, joins the server thread (bounded by a 500 ms grace period for in-flight
//!   connections) and unregisters mDNS, so the TCP port is free before `shutdown` returns even
//!   when it is called from inside a current-thread Tokio runtime.
//!
//! The TCP listener is bound synchronously, so an ephemeral port (`port: 0`), `base_url`,
//! `invite_url` and QR code are known when `start` returns.
//!
//! # Shared party state
//!
//! The guest server shares [`PartyService`] through an `Arc<std::sync::Mutex<PartyService>>`.
//! Locks are only held for short synchronous service calls and never across `.await` points. The
//! Master should call [`GuestServerHandle::notify_state_changed`] after host-side mutations so
//! connected guests receive a fresh snapshot immediately (guests also poll `/api/state` every
//! 1.5 s as a fallback).
//!
//! # Security notes
//!
//! - The session cookie is `HttpOnly; SameSite=Strict; Path=/` and intentionally has no `Secure`
//!   attribute because the LAN listener is plain HTTP; a TLS-terminating tunnel sits in front of
//!   it for remote access.
//! - HTTP request bodies are limited to 16 KiB and WebSocket messages to 8 KiB.
//! - Every response carries a self-only Content Security Policy and no CORS headers are sent.
//! - No request path logs tokens, session ids or invite URLs. [`GuestServerInfo::invite_url`] and
//!   [`GuestServerInfo::qr_svg`] contain the token by design and should be shown, not logged.

mod actions;
mod error;
mod http;
mod lyrics;
mod mdns;
mod net;
mod qr;
mod search;
mod session;
mod state;

use std::future::IntoFuture;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use party_node::{PartyService, PartySnapshot};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, watch};

pub use error::ServerError;
pub use lyrics::{GuestLyrics, GuestLyricsLine, GuestLyricsProvider};
pub use qr::qr_svg;
pub use search::{
    GuestSearchDurationFilter, GuestSearchItem, GuestSearchPage, GuestSearchProvider,
    GuestThumbnail, GuestThumbnailProvider,
};
pub use state::SharedParty;

use http::build_router;
use session::{InviteToken, SessionStore, generate_invite_token, generate_short_id};
use state::AppState;

/// Grace period granted to in-flight connections after shutdown is signalled before the server
/// future is dropped.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

/// Configuration for starting the guest web server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestServerConfig {
    /// Address the TCP listener binds to. Defaults to `0.0.0.0` (all IPv4 interfaces).
    pub bind_addr: IpAddr,
    /// TCP port. `0` (the default) selects an ephemeral port, reported in [`GuestServerInfo`].
    pub port: u16,
    /// Whether to advertise `_partyplayer._tcp.local.` via mDNS. Defaults to `true`.
    ///
    /// Registration failures (or a loopback-only bind, which must not be advertised on the LAN)
    /// never prevent the HTTP server from running; they are reported in
    /// [`GuestServerInfo::mdns_error`].
    pub enable_mdns: bool,
    /// Host name or IP literal used in `base_url` and `invite_url`, for example a tunnel host or
    /// a deterministic override in tests. When `None`, the detected LAN IPv4 address is used
    /// (falling back to loopback only when no LAN address is available or the listener is bound
    /// to loopback).
    pub advertised_host: Option<String>,
}

impl Default for GuestServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 0,
            enable_mdns: true,
            advertised_host: None,
        }
    }
}

/// Guest-safe playback view shared by the Master with `/screen` and the guest page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GuestPlaybackView {
    /// Whether audio is currently playing.
    pub playing: bool,
    /// Whether audio is paused.
    pub paused: bool,
    /// Whether the current track is still being prepared/downloaded.
    pub preparing: bool,
    /// Playback position in seconds when known.
    pub position_secs: Option<f64>,
    /// Track duration in seconds when known.
    pub duration_secs: Option<f64>,
    /// Download progress fraction `0.0..=1.0` while preparing.
    pub prepare_progress: Option<f64>,
    /// Normalized waveform peaks (`0.0..=1.0`) for the current track, when available.
    ///
    /// Defaults to an empty vector for backward compatibility; an empty list means the guest
    /// page and TV screen fall back to a plain progress bar.
    #[serde(default)]
    pub peaks: Vec<f32>,
}

/// Presence entry for one approved party member.
///
/// Returned by [`GuestServerHandle::presence`] and `GET /api/presence`. The host participant
/// (`"host"`) is always reported online with `last_seen_secs = None`; guests report whether they
/// had recent authenticated activity or an open WebSocket (`online`) and, when known, how many
/// whole seconds elapsed since their last activity (`last_seen_secs`). Guests who stay offline
/// beyond the presence grace period are omitted from the list until they reconnect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestPresence {
    /// Party-scoped participant identifier.
    pub participant: String,
    /// Display name shown to guests.
    pub display_name: String,
    /// Whether the participant is currently online.
    pub online: bool,
    /// Whole seconds elapsed since the participant was last seen, or `None` when never seen (or
    /// for the host entry).
    pub last_seen_secs: Option<u64>,
}

/// Invite links and QR codes shown on the read-only party screen.
///
/// The LAN route is always available; the tunnel route appears when the Master's OpenTunnel lease
/// is active. Neither URL is meant to be printed verbatim by the TV screen: it only renders the QR
/// code and exposes Copy / Share actions for the selected route.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestInviteView {
    /// LAN invitation URL (`<base_url>/join#<token>`).
    pub lan_invite_url: String,
    /// Public tunnel invitation URL when the tunnel is active.
    pub public_invite_url: Option<String>,
    /// Self-contained SVG QR code for the LAN invitation URL.
    pub lan_qr_svg: String,
    /// Self-contained SVG QR code for the public tunnel invitation URL, when available.
    pub public_qr_svg: Option<String>,
}

/// Information about a running guest server, intended for the Master UI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestServerInfo {
    /// Advertised origin built from the LAN address (or `advertised_host`), e.g.
    /// `http://192.168.1.20:43123`.
    pub base_url: String,
    /// Origin for the Master on the same machine (loopback unless bound to a specific address).
    pub local_url: String,
    /// Invitation URL with the secret token in the fragment: `<base_url>/join#<token>`.
    pub invite_url: String,
    /// Read-only TV party screen URL with the invite token in the fragment:
    /// `<base_url>/screen#<token>`.
    pub screen_url: String,
    /// Self-contained SVG markup encoding `invite_url` as a QR code.
    pub qr_svg: String,
    /// Bound TCP port.
    pub port: u16,
    /// Full DNS-SD service instance name (`<instance>._partyplayer._tcp.local.`) when mDNS is
    /// active.
    pub mdns_service_name: Option<String>,
    /// Advertised mDNS host name (`party-<shortid>.local.`) when mDNS is active.
    pub mdns_host: Option<String>,
    /// Non-fatal mDNS problem. `None` when mDNS is disabled or registered successfully; `Some`
    /// when registration failed or was skipped (for example on a loopback-only bind).
    pub mdns_error: Option<String>,
}

/// Handle to a running guest server.
///
/// The handle is `Send + Sync` and can be stored in Tauri managed state. Dropping it without
/// calling [`GuestServerHandle::shutdown`] shuts the server down anyway.
pub struct GuestServerHandle {
    info: GuestServerInfo,
    party: SharedParty,
    updates: broadcast::Sender<PartySnapshot>,
    playback: Arc<Mutex<GuestPlaybackView>>,
    playback_updates: broadcast::Sender<GuestPlaybackView>,
    invite: Arc<Mutex<GuestInviteView>>,
    invite_updates: broadcast::Sender<GuestInviteView>,
    presence: state::PresenceTracker,
    shutdown: watch::Sender<bool>,
    server_thread: Option<std::thread::JoinHandle<()>>,
    mdns: Option<mdns::MdnsRegistration>,
}

impl GuestServerHandle {
    /// Returns the immutable server information (URLs, QR SVG, port, mDNS names).
    #[must_use]
    pub fn info(&self) -> &GuestServerInfo {
        &self.info
    }

    /// Pushes a fresh snapshot to every connected WebSocket guest.
    ///
    /// Call this after host-side mutations of the party (approve/reject, starting a round,
    /// granting a turn, opening a skip motion, host skip, policy changes) so guests update
    /// immediately over the real-time socket.
    pub fn notify_state_changed(&self) {
        let snapshot = match self.party.lock() {
            Ok(party) => party.snapshot(),
            Err(_) => return,
        };
        let _ = self.updates.send(snapshot);
    }

    /// Updates the guest-safe playback view and broadcasts it when it changed.
    pub fn set_playback(&self, view: GuestPlaybackView) {
        let changed = match self.playback.lock() {
            Ok(mut guard) => {
                if *guard == view {
                    false
                } else {
                    *guard = view.clone();
                    true
                }
            }
            Err(_) => false,
        };
        if changed {
            let _ = self.playback_updates.send(view);
        }
    }

    /// Updates the public tunnel invitation URL exposed to the read-only party screen.
    ///
    /// The LAN invite URL and QR code are immutable for the lifetime of the server; only the
    /// OpenTunnel route changes as the Master starts or refreshes it. Passing `None` (or an empty
    /// string) hides the tunnel route.
    pub fn set_public_invite_url(&self, public_invite_url: Option<String>) {
        let normalized = public_invite_url
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty());
        let public_qr_svg = normalized.as_deref().and_then(|url| qr_svg(url).ok());
        let updated = match self.invite.lock() {
            Ok(mut guard) => {
                if guard.public_invite_url == normalized && guard.public_qr_svg == public_qr_svg {
                    return;
                }
                guard.public_invite_url = normalized;
                guard.public_qr_svg = public_qr_svg;
                guard.clone()
            }
            Err(_) => return,
        };
        let _ = self.invite_updates.send(updated);
    }

    /// Returns the invite links and QR codes for the read-only party screen.
    #[must_use]
    pub fn invite(&self) -> GuestInviteView {
        self.invite
            .lock()
            .map(|invite| invite.clone())
            .unwrap_or_else(|_| GuestInviteView {
                lan_invite_url: self.info.invite_url.clone(),
                public_invite_url: None,
                lan_qr_svg: self.info.qr_svg.clone(),
                public_qr_svg: None,
            })
    }

    /// Returns the presence of every visible member in the current party snapshot.
    ///
    /// Online participants are sorted first, then by display name. Recently disconnected guests
    /// remain visible for a grace period; stale guests are omitted until they reconnect. The
    /// reserved host participant is always reported online with `last_seen_secs = None`.
    #[must_use]
    pub fn presence(&self) -> Vec<GuestPresence> {
        state::collect_presence(&self.party, &self.presence)
    }

    /// Stops the HTTP/WebSocket server, closes guest WebSockets and unregisters mDNS.
    ///
    /// Blocks until the server thread has exited (at most about 500 ms of connection grace plus
    /// mDNS unregister time) so the TCP port is released before this returns.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        let _ = self.shutdown.send(true);
        if let Some(thread) = self.server_thread.take() {
            let _ = thread.join();
        }
        if let Some(mdns) = self.mdns.take() {
            mdns.shutdown();
        }
    }
}

impl Drop for GuestServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Entry point for the embedded guest server.
pub struct GuestServer;

impl GuestServer {
    /// Binds the listener, generates the invite token and starts serving.
    ///
    /// This function is synchronous and may be called inside or outside a Tokio runtime; the
    /// server runs on its own dedicated runtime thread (see the crate documentation). When it
    /// returns successfully the listener is accepting connections.
    ///
    /// # Errors
    ///
    /// Returns [`ServerError`] when the listener cannot be bound, secure random data or the QR
    /// code cannot be generated, the advertised host is malformed, or the runtime/thread cannot
    /// be started. mDNS failures are not fatal and are reported in
    /// [`GuestServerInfo::mdns_error`] instead.
    pub fn start(
        party: Arc<Mutex<PartyService>>,
        config: GuestServerConfig,
    ) -> Result<GuestServerHandle, ServerError> {
        Self::start_with_search(party, config, None)
    }

    /// Starts the server with an optional host-provided search backend for `POST /api/search`.
    ///
    /// When `search` is `None`, search requests are answered with HTTP 503 and the guest page
    /// shows the backend error; manual proposals continue to work.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`GuestServer::start`].
    pub fn start_with_search(
        party: Arc<Mutex<PartyService>>,
        config: GuestServerConfig,
        search: Option<Arc<dyn GuestSearchProvider>>,
    ) -> Result<GuestServerHandle, ServerError> {
        Self::start_with_services(party, config, search, None, None)
    }

    /// Starts the server with optional host-provided search, thumbnail and lyrics backends.
    ///
    /// When `lyrics` is `None`, `GET /api/lyrics/current` is answered with HTTP 503 and the party
    /// screen shows the unavailable state for the current track.
    pub fn start_with_services(
        party: Arc<Mutex<PartyService>>,
        config: GuestServerConfig,
        search: Option<Arc<dyn GuestSearchProvider>>,
        thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
        lyrics: Option<Arc<dyn GuestLyricsProvider>>,
    ) -> Result<GuestServerHandle, ServerError> {
        let advertised_host = config
            .advertised_host
            .as_deref()
            .map(str::trim)
            .filter(|host| !host.is_empty());
        if let Some(host) = advertised_host {
            validate_advertised_host(host)?;
        }

        let listener = std::net::TcpListener::bind(SocketAddr::new(config.bind_addr, config.port))
            .map_err(ServerError::Bind)?;
        listener.set_nonblocking(true).map_err(ServerError::Bind)?;
        let port = listener.local_addr().map_err(ServerError::Bind)?.port();

        // LAN detection connects a UDP socket (no packets are sent), so only do it when the URL
        // actually depends on the detected address.
        let needs_lan = config.bind_addr.is_unspecified() && advertised_host.is_none();
        let detected_lan = if needs_lan {
            net::detect_lan_ipv4()
        } else {
            None
        };

        let base_host = net::resolve_base_host(config.bind_addr, advertised_host, detected_lan);
        let local_host = net::resolve_local_host(config.bind_addr);
        let base_url = net::origin(&base_host, port);
        let local_url = net::origin(&local_host, port);

        let token = generate_invite_token()?;
        let short_id = generate_short_id()?;
        let invite_url = format!("{base_url}/join#{token}");
        let screen_url = format!("{base_url}/screen#{token}");
        let qr_svg = qr_svg(&invite_url)?;
        let invite_token = InviteToken::new(token);

        let (updates, _) = broadcast::channel::<PartySnapshot>(state::SNAPSHOT_CHANNEL_CAPACITY);
        let (playback_updates, _) =
            broadcast::channel::<GuestPlaybackView>(state::PLAYBACK_CHANNEL_CAPACITY);
        let (invite_updates, _) =
            broadcast::channel::<GuestInviteView>(state::INVITE_CHANNEL_CAPACITY);
        let (presence_updates, _) =
            broadcast::channel::<Vec<GuestPresence>>(state::PRESENCE_CHANNEL_CAPACITY);
        let (shutdown, _) = watch::channel(false);
        let playback = Arc::new(Mutex::new(GuestPlaybackView::default()));
        let invite = Arc::new(Mutex::new(GuestInviteView {
            lan_invite_url: invite_url.clone(),
            public_invite_url: None,
            lan_qr_svg: qr_svg.clone(),
            public_qr_svg: None,
        }));
        let presence = state::PresenceTracker::new();

        let state = AppState {
            party: Arc::clone(&party),
            sessions: SessionStore::new(),
            invite_token,
            qr_svg: qr_svg.as_str().into(),
            updates: updates.clone(),
            playback_updates: playback_updates.clone(),
            invite_updates: invite_updates.clone(),
            presence_updates: presence_updates.clone(),
            last_presence: Arc::new(Mutex::new(Vec::new())),
            invite: Arc::clone(&invite),
            presence: presence.clone(),
            playback: Arc::clone(&playback),
            shutdown: shutdown.clone(),
            search,
            thumbnails,
            lyrics,
            search_gate: search::SearchGate::new(),
        };
        let app = build_router(state.clone());
        let server_thread = spawn_server(listener, app, state.shutdown.subscribe())?;

        let party_name = state.party_name();
        let mut mdns_service_name = None;
        let mut mdns_host = None;
        let mut mdns_error = None;
        let mut mdns = None;

        if config.enable_mdns {
            match mdns_address(config.bind_addr, advertised_host, detected_lan) {
                Some(ip) => {
                    match mdns::MdnsRegistration::register(&party_name, &short_id, ip, port) {
                        Ok(registration) => {
                            mdns_service_name = Some(registration.fullname().to_owned());
                            mdns_host = Some(mdns::service_host(&short_id));
                            mdns = Some(registration);
                        }
                        Err(message) => mdns_error = Some(message),
                    }
                }
                None => {
                    mdns_error = Some(
                        "mDNS advertisement skipped: no non-loopback bind or LAN address"
                            .to_owned(),
                    );
                }
            }
        }

        Ok(GuestServerHandle {
            info: GuestServerInfo {
                base_url,
                local_url,
                invite_url,
                screen_url,
                qr_svg,
                port,
                mdns_service_name,
                mdns_host,
                mdns_error,
            },
            party,
            updates,
            playback,
            playback_updates,
            invite,
            invite_updates,
            presence,
            shutdown,
            server_thread: Some(server_thread),
            mdns,
        })
    }
}

/// Rejects advertised hosts that are really URLs, `host:port` pairs or contain whitespace.
///
/// Plain host names, IPv4 literals and IPv6 literals (with or without brackets) are accepted.
fn validate_advertised_host(host: &str) -> Result<(), ServerError> {
    let trimmed = host.trim();
    let starts_bracket = trimmed.starts_with('[');
    let ends_bracket = trimmed.ends_with(']');
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(trimmed);
    let is_ipv6 = unbracketed.parse::<std::net::Ipv6Addr>().is_ok();
    let invalid_chars = trimmed
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '/' | '?' | '#' | '@'));
    let valid_brackets =
        !starts_bracket && !ends_bracket || (starts_bracket && ends_bracket && is_ipv6);
    let valid_colons = !trimmed.contains(':') || is_ipv6;

    if trimmed.is_empty() || invalid_chars || !valid_brackets || !valid_colons {
        return Err(ServerError::Config(
            "advertised_host must be a host name or IP literal without scheme, port, path or whitespace"
                .to_owned(),
        ));
    }
    Ok(())
}

/// Selects the IPv4/IPv6 address published in the mDNS A/AAAA record, or `None` when only a
/// loopback address is available (loopback must never be advertised on the LAN).
fn mdns_address(
    bind_addr: IpAddr,
    advertised_host: Option<&str>,
    detected_lan: Option<Ipv4Addr>,
) -> Option<IpAddr> {
    if bind_addr.is_loopback() {
        return None;
    }
    if !bind_addr.is_unspecified() {
        return Some(bind_addr);
    }
    if let Some(ip) = detected_lan {
        return Some(IpAddr::V4(ip));
    }
    if let Some(host) = advertised_host {
        let literal = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = literal.parse::<IpAddr>()
            && !ip.is_loopback()
            && !ip.is_unspecified()
        {
            return Some(ip);
        }
    }
    None
}

/// Starts a dedicated OS thread running a single-threaded Tokio runtime for the guest server and
/// waits until the listener is registered so the server is ready when this returns.
fn spawn_server(
    listener: std::net::TcpListener,
    app: Router,
    shutdown_rx: watch::Receiver<bool>,
) -> Result<std::thread::JoinHandle<()>, ServerError> {
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
    let thread = std::thread::Builder::new()
        .name("party-server".to_owned())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    let _ = ready_tx.send(Err(format!("failed to build Tokio runtime: {err}")));
                    return;
                }
            };
            runtime.block_on(async move {
                let listener = match TcpListener::from_std(listener) {
                    Ok(listener) => listener,
                    Err(err) => {
                        let _ = ready_tx.send(Err(format!(
                            "failed to register listener with Tokio: {err}"
                        )));
                        return;
                    }
                };
                if ready_tx.send(Ok(())).is_err() {
                    return;
                }
                run_server(listener, app, shutdown_rx).await;
            });
        })
        .map_err(|err| ServerError::Runtime(format!("failed to spawn server thread: {err}")))?;

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(thread),
        Ok(Err(message)) => {
            let _ = thread.join();
            Err(ServerError::Runtime(message))
        }
        Err(_) => {
            let _ = thread.join();
            Err(ServerError::Runtime(
                "server thread exited before it became ready".to_owned(),
            ))
        }
    }
}

/// Serves the router until shutdown is signalled, allowing in-flight connections a short grace
/// period before the future (and listener) is dropped.
async fn run_server(listener: TcpListener, app: Router, mut shutdown_rx: watch::Receiver<bool>) {
    let mut graceful_rx = shutdown_rx.clone();
    let graceful = async move {
        let _ = graceful_rx.wait_for(|stopped| *stopped).await;
    };
    let server = axum::serve(listener, app)
        .with_graceful_shutdown(graceful)
        .into_future();
    tokio::pin!(server);

    let force_exit = async {
        let _ = shutdown_rx.wait_for(|stopped| *stopped).await;
        tokio::time::sleep(SHUTDOWN_GRACE).await;
    };

    tokio::select! {
        _ = &mut server => {}
        _ = force_exit => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_types_are_send_and_sync_for_tauri_state() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<GuestServerHandle>();
        assert_send_sync::<GuestServerInfo>();
        assert_send_sync::<GuestServerConfig>();
        assert_send_sync::<GuestPresence>();
        assert_send_sync::<GuestInviteView>();
        assert_send_sync::<GuestLyrics>();
        assert_send_sync::<GuestLyricsLine>();
        assert_send_sync::<ServerError>();
    }

    #[test]
    fn default_config_matches_lan_defaults() {
        let config = GuestServerConfig::default();
        assert_eq!(config.bind_addr, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        assert_eq!(config.port, 0);
        assert!(config.enable_mdns);
        assert_eq!(config.advertised_host, None);
    }

    #[test]
    fn advertised_host_validation_accepts_hosts_and_ip_literals() {
        for valid in [
            "party.example",
            "192.168.1.42",
            "::1",
            "[fd00::1]",
            "party-abc123.local",
        ] {
            assert!(
                validate_advertised_host(valid).is_ok(),
                "should accept {valid}"
            );
        }
        for invalid in [
            "",
            "http://party.example",
            "party.example/path",
            "party.example:8080",
            "user@party.example",
            "two words",
            "[::1",
            "fd00::1]",
            "party.example#frag",
        ] {
            assert!(
                matches!(
                    validate_advertised_host(invalid),
                    Err(ServerError::Config(_))
                ),
                "should reject {invalid:?}"
            );
        }
    }

    #[test]
    fn mdns_address_never_returns_loopback() {
        let loopback: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let any: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
        let lan = Ipv4Addr::new(192, 168, 1, 42);

        assert_eq!(mdns_address(loopback, None, Some(lan)), None);
        assert_eq!(mdns_address(any, None, Some(lan)), Some(IpAddr::V4(lan)));
        assert_eq!(mdns_address(any, None, None), None);
        assert_eq!(mdns_address(any, Some("127.0.0.1"), None), None);
        assert_eq!(
            mdns_address(any, Some("10.0.0.5"), None),
            Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)))
        );
        assert_eq!(
            mdns_address(any, Some("[fd00::1]"), None),
            Some("fd00::1".parse::<IpAddr>().expect("ipv6"))
        );
    }
}
