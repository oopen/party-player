//! `party-server` — embedded guest web server for party-player.
//!
//! The server is started by the Master (Tauri) for the duration of a party and exposes a small,
//! guest-safe surface on the LAN (or any bind address chosen by the host):
//!
//! - `GET /` and `GET /join` serve the built mobile-first Guest app; `GET /screen` serves the
//!   built read-only TV/Screen app. Both are embedded from `build/guest/asset-manifest.json` at
//!   compile time by `build.rs` (run `just build-web` first).
//! - `POST /api/session` exchanges the invite token for an `HttpOnly` session cookie. The token
//!   travels in the URL fragment (`/join#<token>`) so it never reaches server access logs or a
//!   `Referer` header, is compared in constant time and is never logged by this crate.
//! - `GET /api/state` returns the current [`party_node::PartySnapshot`] for a valid session.
//! - `GET /api/playback` returns the guest-safe playback view, including optional waveform
//!   `peaks` for the current track.
//! - `GET /api/presence` returns the lightweight online/last-seen list for approved members.
//! - `POST /api/search` runs a guest query through an optional host-provided
//!   [`GuestSearchProvider`] (or returns 503 when none is configured), forwarding the optional
//!   validated artist filter and cursor and returning merged structured metadata plus an
//!   `artist_filter` echo. Expired/mismatched cursors surface as HTTP 409 with
//!   `code: "cursor_expired"`.
//! - `POST /api/suggest` returns up to 8 structured [`GuestSuggestion`] items (legacy string
//!   providers are mapped to plain query suggestions by the trait default).
//! - `POST /api/quality` is a session-authenticated, body-limited batch endpoint for at most 20
//!   allowlisted `youtube`/`soundcloud`/`local` track keys returning structured quality or
//!   `resolved`/`unavailable`/`unsupported` statuses (never signed stream URLs).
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
//! connected guests receive a fresh snapshot immediately.
//!
//! # Security notes
//!
//! - The session cookie is persistent (`Max-Age` 30 days), `HttpOnly; SameSite=Strict; Path=/`
//!   and intentionally has no `Secure` attribute because the LAN listener is plain HTTP; a
//!   TLS-terminating tunnel sits in front of it for remote access. Server-side revocation stays
//!   authoritative at deliberate party stop, invite rotation and explicit revoke-all.
//! - HTTP request bodies are limited to 16 KiB and WebSocket messages to 8 KiB.
//! - Every response carries a strict self-only Content Security Policy (no inline scripts/styles)
//!   and no CORS headers are sent; built static assets use strong ETags and versioned caching.
//! - No request path logs tokens, session ids or invite URLs. [`GuestServerInfo::invite_url`] and
//!   [`GuestServerInfo::qr_svg`] contain the token by design and should be shown, not logged.

mod actions;
mod error;
mod http;
mod lyrics;
mod mdns;
mod net;
mod qr;
mod relay;
mod search;
mod session;
mod state;
mod storage;

use std::collections::HashSet;
use std::future::IntoFuture;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use party_node::{PartyService, PartySnapshot};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, watch};

pub use error::ServerError;
pub use lyrics::{GuestLyrics, GuestLyricsLine, GuestLyricsProvider};
pub use qr::qr_svg;
pub use relay::{
    GuestRelayConfig, GuestRelayLaneReport, GuestRelayProvider, GuestRelayStatusRequest,
    GuestRelayStatusResponse, RelayJobResponse, RelayUploadAck, RelayUploadChunkMeta,
    RelayUploadError,
};
pub use search::{
    ERROR_CODE_CURSOR_EXPIRED, ERROR_CODE_INVALID_ARTIST, ERROR_CODE_INVALID_QUALITY_BATCH,
    GuestQualityInfo, GuestQualityItem, GuestQualityRequest, GuestQualityResponse,
    GuestQualityResult, GuestQualityTier, GuestSearchDurationFilter, GuestSearchItem,
    GuestSearchPage, GuestSearchProvider, GuestSearchSource, GuestSuggestion, GuestThumbnail,
    GuestThumbnailProvider, GuestTrackBadges, MAX_ARTIST_FILTER_CHARS, MAX_QUALITY_BATCH_ITEMS,
    MAX_SEARCH_CURSOR_CHARS, QUALITY_PROVIDERS, validate_artist_filter, validate_cursor,
    validate_quality_batch,
};
pub use state::SharedParty;

use http::build_router;
use session::{SessionStore, generate_invite_token, generate_short_id};
use state::{
    AppState, CLOSE_PARTY_STOPPED, CLOSE_SESSION_ENDED, ConnectionRegistry, PresenceTracker,
};

/// Test-overridable heartbeat, presence and housekeeping timings for the guest server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestServerTimings {
    /// Interval between native WebSocket Ping frames.
    pub ping_interval: Duration,
    /// Maximum time without a native Pong before a connection is closed as stale.
    pub stale_timeout: Duration,
    /// Stable offline debounce before a `GuestOffline` domain event is published.
    pub offline_debounce: Duration,
    /// Legacy offline-grace timing retained for API compatibility. Disconnected guests are no
    /// longer automatically removed from the room.
    pub offline_grace: Duration,
    /// Server-runtime housekeeping tick period.
    pub housekeeping_tick: Duration,
}

impl Default for GuestServerTimings {
    fn default() -> Self {
        Self {
            ping_interval: Duration::from_secs(15),
            stale_timeout: Duration::from_secs(45),
            offline_debounce: Duration::from_secs(30),
            offline_grace: Duration::from_secs(15 * 60),
            housekeeping_tick: Duration::from_secs(1),
        }
    }
}

/// Grace period granted to in-flight connections after shutdown is signalled before the server
/// future is dropped.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);
/// While a track is playing, position-only updates are broadcast at most this often; clients
/// extrapolate between anchors.
const PLAYBACK_RESYNC_INTERVAL: Duration = Duration::from_secs(30);

/// Whether a playback update must be broadcast.
///
/// Semantic state changes always broadcast; pure position progress only broadcasts as a
/// low-frequency resync anchor.
fn playback_update_needs_broadcast(
    previous: &GuestPlaybackView,
    next: &GuestPlaybackView,
    since_last_broadcast: Option<Duration>,
) -> bool {
    let state_changed = previous.playback_id != next.playback_id
        || previous.playing != next.playing
        || previous.paused != next.paused
        || previous.preparing != next.preparing
        || previous.duration_secs != next.duration_secs
        || previous.prepare_progress != next.prepare_progress;
    if state_changed {
        return true;
    }
    if previous == next || next.playback_id.is_none() {
        return false;
    }
    since_last_broadcast.is_none_or(|elapsed| elapsed >= PLAYBACK_RESYNC_INTERVAL)
}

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
    /// Preferred stable TCP port attempted before falling back to `port`/an ephemeral port.
    ///
    /// When state persistence is enabled and no explicit preference is provided, the persisted
    /// preference (default `43123`) is used.
    #[serde(default)]
    pub preferred_port: Option<u16>,
    /// Optional path of the versioned server state file. When `None`, identity, secrets and
    /// sessions stay in memory (test/ephemeral mode).
    #[serde(default)]
    pub state_path: Option<PathBuf>,
}

impl Default for GuestServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 0,
            enable_mdns: true,
            advertised_host: None,
            preferred_port: None,
            state_path: None,
        }
    }
}

/// Version of the guest WebSocket/HTTP realtime protocol.
pub const GUEST_PROTOCOL_VERSION: u8 = 2;

/// Guest-safe playback state and position anchor shared with `/screen` and the guest page.
///
/// Waveform peaks are intentionally not part of this high-frequency state: they travel once per
/// playback in [`GuestWaveformView`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GuestPlaybackView {
    /// Playback instance identifier matching the current snapshot track, when known.
    #[serde(default)]
    pub playback_id: Option<String>,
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
}

/// Static waveform peaks for one playback instance.
///
/// Sent once when ready and cached by clients keyed by `playback_id`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GuestWaveformView {
    /// Playback instance identifier matching the current snapshot track.
    #[serde(default)]
    pub playback_id: Option<String>,
    /// Normalized waveform peaks (`0.0..=1.0`), or empty when unavailable.
    #[serde(default)]
    pub peaks: Vec<f32>,
}

/// Atomic initial/reconnect state sent over WebSocket `sync` and HTTP `/api/sync`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuestSyncView {
    /// Stable, non-secret server instance id for safe protocol/debug detection.
    #[serde(default)]
    pub server_instance_id: String,
    /// Current guest-safe party snapshot.
    pub snapshot: PartySnapshot,
    /// Current lightweight playback state and position anchor.
    pub playback: GuestPlaybackView,
    /// Waveform peaks for the current playback when already computed.
    #[serde(default)]
    pub waveform: Option<GuestWaveformView>,
    /// Current visible presence list.
    pub presence: Vec<GuestPresence>,
    /// Current invite links and QR codes.
    pub invite: GuestInviteView,
    /// Non-secret relay configuration for automatic detection and consent prompts.
    #[serde(default)]
    pub relay: GuestRelayConfig,
}

/// Presence entry for one approved party member.
///
/// Returned by [`GuestServerHandle::presence`] and `GET /api/presence`. The host participant
/// (`"host"`) is always reported online with `last_seen_secs = None`; guests report whether they
/// had recent authenticated activity or an open WebSocket (`online`) and, when known, how many
/// whole seconds elapsed since their last activity (`last_seen_secs`). Offline guests remain in
/// the room/presence list with `online = false`; they are never automatically removed and can
/// return with their session cookie at any time.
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
    /// Preferred port that was attempted on startup, when one is configured/persisted.
    #[serde(default)]
    pub preferred_port: Option<u16>,
    /// Whether the preferred port was unavailable and the server fell back to another port.
    #[serde(default)]
    pub preferred_port_fallback: bool,
    /// Stable non-secret server instance id (persisted when state persistence is enabled).
    #[serde(default)]
    pub server_instance_id: String,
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
    app_state: AppState,
    updates: broadcast::Sender<Arc<String>>,
    playback: Arc<Mutex<GuestPlaybackView>>,
    playback_updates: broadcast::Sender<Arc<String>>,
    last_playback_broadcast: Mutex<Option<Instant>>,
    waveform: Arc<Mutex<GuestWaveformView>>,
    waveform_updates: broadcast::Sender<Arc<String>>,
    invite: Arc<Mutex<GuestInviteView>>,
    invite_updates: broadcast::Sender<Arc<String>>,
    relay_config: relay::SharedRelayConfig,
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
        // Detect host kicks/removals and revoke/close affected sessions with `4003 removed`.
        self.app_state.reconcile_removed_participants();
        let _ = self.app_state.sync_party_reachability(Instant::now());
        let snapshot = match self.party.lock() {
            Ok(party) => party.snapshot(),
            Err(_) => return,
        };
        if let Some(encoded) = actions::encode_server_message(&actions::ServerMessage::Snapshot {
            data: Box::new(snapshot),
        }) {
            let _ = self.updates.send(encoded);
        }
        self.app_state.broadcast_presence();
    }

    /// Updates the guest-safe playback view.
    ///
    /// The stored view is refreshed on every call so reconnects and HTTP sync get the latest
    /// position, but broadcasts are limited to state changes and a low-frequency position resync.
    pub fn set_playback(&self, view: GuestPlaybackView) {
        self.set_playback_inner(view, false);
    }

    /// Like [`Self::set_playback`], but always broadcasts the new position anchor immediately
    /// (for seeks and other discrete playback jumps).
    pub fn set_playback_immediate(&self, view: GuestPlaybackView) {
        self.set_playback_inner(view, true);
    }

    fn set_playback_inner(&self, view: GuestPlaybackView, force: bool) {
        let now = Instant::now();
        let (previous, clear_stale_waveform) = match self.playback.lock() {
            Ok(mut guard) => {
                let previous = guard.clone();
                let clear_stale_waveform = guard.playback_id != view.playback_id;
                *guard = view.clone();
                (previous, clear_stale_waveform)
            }
            Err(_) => return,
        };
        if clear_stale_waveform
            && let Ok(mut waveform) = self.waveform.lock()
            && waveform.playback_id != view.playback_id
        {
            *waveform = GuestWaveformView::default();
        }
        let since_last = self
            .last_playback_broadcast
            .lock()
            .ok()
            .and_then(|guard| *guard)
            .map(|last| now.saturating_duration_since(last));
        if !force && !playback_update_needs_broadcast(&previous, &view, since_last) {
            return;
        }
        if let Ok(mut last) = self.last_playback_broadcast.lock() {
            *last = Some(now);
        }
        if let Some(encoded) =
            actions::encode_server_message(&actions::ServerMessage::Playback { data: view })
        {
            let _ = self.playback_updates.send(encoded);
        }
    }

    /// Updates the waveform peaks for one playback instance and broadcasts them once when changed.
    pub fn set_waveform(&self, view: GuestWaveformView) {
        let changed = match self.waveform.lock() {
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
        if changed
            && let Some(encoded) =
                actions::encode_server_message(&actions::ServerMessage::Waveform { data: view })
        {
            let _ = self.waveform_updates.send(encoded);
        }
    }

    /// Returns the waveform for the current playback, if it is ready and still relevant.
    #[must_use]
    pub fn waveform(&self) -> Option<GuestWaveformView> {
        let current_id = self
            .playback
            .lock()
            .ok()
            .and_then(|playback| playback.playback_id.clone())?;
        let waveform = self.waveform.lock().ok()?.clone();
        (waveform.playback_id.as_deref() == Some(current_id.as_str()) && !waveform.peaks.is_empty())
            .then_some(waveform)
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
        if let Some(encoded) =
            actions::encode_server_message(&actions::ServerMessage::Invite { data: updated })
        {
            let _ = self.invite_updates.send(encoded);
        }
    }

    /// Updates the non-secret relay configuration exposed to guests in the sync view.
    pub fn set_relay_config(&self, config: GuestRelayConfig) {
        *self
            .relay_config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = config;
    }

    /// Returns the current non-secret relay configuration.
    #[must_use]
    pub fn relay_config(&self) -> GuestRelayConfig {
        self.relay_config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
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
    /// Online participants are sorted first, then by display name. Disconnected guests remain
    /// visible offline indefinitely; they are never automatically removed. The reserved host
    /// participant is always reported online with `last_seen_secs = None`.
    #[must_use]
    pub fn presence(&self) -> Vec<GuestPresence> {
        state::collect_presence(&self.party, &self.presence)
    }

    /// Regenerates the invite token, persists it, updates the invite URL/QR, revokes existing
    /// guest sessions (closing affected sockets with `4003 session-revoked`) and returns the
    /// updated invite view. Old invites and old session cookies stop working.
    ///
    /// # Errors
    ///
    /// Returns an error when secure randomness/QR generation fails or the persisted state cannot
    /// be written.
    pub fn rotate_invite_token(&self) -> Result<GuestInviteView, ServerError> {
        let token = generate_invite_token()?;
        let invite_url = format!("{}/join#{token}", self.info.base_url);
        let new_qr = qr_svg(&invite_url)?;
        self.app_state.sessions.rotate_invite_token(token)?;
        let updated = match self.invite.lock() {
            Ok(mut guard) => {
                guard.lan_invite_url = invite_url;
                guard.lan_qr_svg = new_qr;
                guard.clone()
            }
            Err(_) => {
                return Err(ServerError::Runtime(
                    "invite state is unavailable".to_owned(),
                ));
            }
        };
        // Invite rotation is a deliberate revocation boundary (FR-014): clear sessions and close
        // existing guest/screen sockets with the existing session-ended terminal code.
        self.app_state.sessions.revoke_all()?;
        self.app_state
            .connections
            .close_all(CLOSE_SESSION_ENDED, "session-revoked");
        Ok(updated)
    }

    /// Clears all guest sessions (including persisted state) and closes every active WebSocket
    /// with application close code `4003` and reason `session-revoked`.
    pub fn revoke_all_sessions(&self) {
        let _ = self.app_state.sessions.revoke_all();
        self.app_state
            .connections
            .close_all(CLOSE_SESSION_ENDED, "session-revoked");
    }

    /// Resets the persisted preferred port to the default (`43123` or the configured default) and
    /// returns the new preference.
    ///
    /// # Errors
    ///
    /// Returns an error when the persisted state cannot be written.
    pub fn reset_preferred_port(&self) -> Result<Option<u16>, ServerError> {
        self.app_state.sessions.reset_preferred_port()
    }

    /// Deliberately stops the party: persists/clears guest sessions, closes active WebSockets
    /// with close code `4001` (`party-stopped`), then shuts the server down.
    pub fn stop_party(mut self) {
        let _ = self.app_state.sessions.revoke_all();
        self.app_state
            .connections
            .close_all(CLOSE_PARTY_STOPPED, "party-stopped");
        let deadline = Instant::now() + Duration::from_millis(250);
        while self.app_state.connections.active_count() > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.stop();
    }

    /// Stops the HTTP/WebSocket server, closes guest WebSockets and unregisters mDNS.
    ///
    /// This is a transient shutdown: sessions and persisted state are preserved and no
    /// `party-stopped` close code is sent, so guests reconnect after a Master restart.
    ///
    /// Blocks until the server thread has exited (at most about 500 ms of connection grace plus
    /// mDNS unregister time) so the TCP port is released before this returns.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        // Transient shutdown/Drop preserves persisted sessions; flush best-effort before exit.
        let _ = self.app_state.sessions.persist();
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
        Self::start_with_services_and_timings(
            party,
            config,
            search,
            thumbnails,
            lyrics,
            GuestServerTimings::default(),
        )
    }

    /// Starts the server with optional backends and explicit heartbeat/presence timings.
    pub fn start_with_services_and_timings(
        party: Arc<Mutex<PartyService>>,
        config: GuestServerConfig,
        search: Option<Arc<dyn GuestSearchProvider>>,
        thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
        lyrics: Option<Arc<dyn GuestLyricsProvider>>,
        timings: GuestServerTimings,
    ) -> Result<GuestServerHandle, ServerError> {
        Self::start_with_services_and_timings_and_relay(
            party, config, search, thumbnails, lyrics, None, timings,
        )
    }

    /// Starts the server with optional backends, a relay status provider and explicit timings.
    ///
    /// When `relay` is `None` or the relay config is disabled, `POST /api/relay/status` validates
    /// the request shape and returns an empty prompt list.
    pub fn start_with_services_and_timings_and_relay(
        party: Arc<Mutex<PartyService>>,
        config: GuestServerConfig,
        search: Option<Arc<dyn GuestSearchProvider>>,
        thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
        lyrics: Option<Arc<dyn GuestLyricsProvider>>,
        relay: Option<Arc<dyn GuestRelayProvider>>,
        timings: GuestServerTimings,
    ) -> Result<GuestServerHandle, ServerError> {
        let advertised_host = config
            .advertised_host
            .as_deref()
            .map(str::trim)
            .filter(|host| !host.is_empty());
        if let Some(host) = advertised_host {
            validate_advertised_host(host)?;
        }

        let sessions = SessionStore::load_or_new(config.state_path.clone(), config.preferred_port)?;
        let preferred_port = sessions.preferred_port();
        let (listener, port, preferred_port_fallback) =
            bind_listener(config.bind_addr, config.port, preferred_port)?;
        // Persist fresh/normalized state even when binding fell back to an ephemeral port; the
        // preferred port preference is intentionally kept for the next start.
        let _ = sessions.persist();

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

        let token = sessions.invite_token_string();
        let server_instance_id = sessions.server_instance_id();
        let short_id = generate_short_id()?;
        let invite_url = format!("{base_url}/join#{token}");
        let screen_url = format!("{base_url}/screen#{token}");
        let qr_svg = qr_svg(&invite_url)?;

        let (updates, _) = broadcast::channel::<Arc<String>>(state::SNAPSHOT_CHANNEL_CAPACITY);
        let (playback_updates, _) =
            broadcast::channel::<Arc<String>>(state::PLAYBACK_CHANNEL_CAPACITY);
        let (waveform_updates, _) =
            broadcast::channel::<Arc<String>>(state::WAVEFORM_CHANNEL_CAPACITY);
        let (invite_updates, _) = broadcast::channel::<Arc<String>>(state::INVITE_CHANNEL_CAPACITY);
        let (presence_updates, _) =
            broadcast::channel::<Arc<String>>(state::PRESENCE_CHANNEL_CAPACITY);
        let (shutdown, _) = watch::channel(false);
        let playback = Arc::new(Mutex::new(GuestPlaybackView::default()));
        let waveform = Arc::new(Mutex::new(GuestWaveformView::default()));
        let invite = Arc::new(Mutex::new(GuestInviteView {
            lan_invite_url: invite_url.clone(),
            public_invite_url: None,
            lan_qr_svg: qr_svg.clone(),
            public_qr_svg: None,
        }));
        let relay_config = Arc::new(Mutex::new(GuestRelayConfig::default()));
        let presence = PresenceTracker::with_timings(&timings);
        let known_approved = {
            let mut known = HashSet::new();
            if let Ok(party_guard) = party.lock() {
                for member in party_guard.snapshot().members {
                    known.insert(member.participant.as_str().to_owned());
                }
            }
            Arc::new(Mutex::new(known))
        };

        let state = AppState {
            party: Arc::clone(&party),
            sessions,
            updates: updates.clone(),
            playback_updates: playback_updates.clone(),
            waveform_updates: waveform_updates.clone(),
            invite_updates: invite_updates.clone(),
            presence_updates: presence_updates.clone(),
            last_presence: Arc::new(Mutex::new(Vec::new())),
            invite: Arc::clone(&invite),
            relay_config: Arc::clone(&relay_config),
            relay,
            presence: presence.clone(),
            playback: Arc::clone(&playback),
            waveform: Arc::clone(&waveform),
            shutdown: shutdown.clone(),
            search,
            thumbnails,
            lyrics,
            search_gate: search::SearchGate::new(),
            quality_gate: search::SearchGate::new(),
            timings: timings.clone(),
            connections: ConnectionRegistry::new(),
            known_approved,
        };
        // Skip voting starts from an online-only reachable snapshot; live heartbeat WebSockets
        // are added as they connect and the host is always locally reachable inside the service.
        if let Ok(mut party_guard) = party.lock() {
            party_guard.set_reachable_participants(Vec::new());
        }
        let app = build_router(state.clone());
        let server_thread = spawn_server(
            listener,
            app,
            state.clone(),
            timings.clone(),
            state.shutdown.subscribe(),
        )?;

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
                preferred_port,
                preferred_port_fallback,
                server_instance_id,
                mdns_service_name,
                mdns_host,
                mdns_error,
            },
            party,
            app_state: state,
            updates,
            playback,
            playback_updates,
            last_playback_broadcast: Mutex::new(None),
            waveform,
            waveform_updates,
            invite,
            invite_updates,
            relay_config,
            presence,
            shutdown,
            server_thread: Some(server_thread),
            mdns,
        })
    }
}

fn prepare_listener(listener: &std::net::TcpListener) -> Result<u16, ServerError> {
    listener.set_nonblocking(true).map_err(ServerError::Bind)?;
    listener
        .local_addr()
        .map(|address| address.port())
        .map_err(ServerError::Bind)
}

/// Binds the preferred stable port when available, otherwise falls back to `configured_port` (or
/// an ephemeral port). The returned bool is `true` when a preferred port was requested but could
/// not be bound.
fn bind_listener(
    bind_addr: IpAddr,
    configured_port: u16,
    preferred_port: Option<u16>,
) -> Result<(std::net::TcpListener, u16, bool), ServerError> {
    if let Some(preferred) = preferred_port {
        match std::net::TcpListener::bind(SocketAddr::new(bind_addr, preferred)) {
            Ok(listener) => {
                let port = prepare_listener(&listener)?;
                return Ok((listener, port, port != preferred));
            }
            Err(preferred_error) => {
                let mut candidates = Vec::new();
                if configured_port != 0 && configured_port != preferred {
                    candidates.push(configured_port);
                }
                candidates.push(0);
                for candidate in candidates {
                    if let Ok(listener) =
                        std::net::TcpListener::bind(SocketAddr::new(bind_addr, candidate))
                    {
                        let port = prepare_listener(&listener)?;
                        return Ok((listener, port, true));
                    }
                }
                return Err(ServerError::Bind(preferred_error));
            }
        }
    }
    let listener = std::net::TcpListener::bind(SocketAddr::new(bind_addr, configured_port))
        .map_err(ServerError::Bind)?;
    let port = prepare_listener(&listener)?;
    Ok((listener, port, false))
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
    state: AppState,
    timings: GuestServerTimings,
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
                run_server(listener, app, state, timings, shutdown_rx).await;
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
async fn run_server(
    listener: TcpListener,
    app: Router,
    state: AppState,
    timings: GuestServerTimings,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let housekeeping_rx = shutdown_rx.clone();
    let housekeeping = tokio::spawn(http::housekeeping_loop(state, timings, housekeeping_rx));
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
    housekeeping.abort();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_broadcast_policy_only_resyncs_positions_at_low_frequency() {
        let initial = GuestPlaybackView {
            playback_id: Some("pb-1".to_owned()),
            playing: true,
            position_secs: Some(10.0),
            duration_secs: Some(180.0),
            ..GuestPlaybackView::default()
        };
        let moved = GuestPlaybackView {
            position_secs: Some(11.0),
            ..initial.clone()
        };
        assert!(!playback_update_needs_broadcast(
            &initial,
            &moved,
            Some(Duration::from_secs(5))
        ));
        assert!(playback_update_needs_broadcast(
            &initial,
            &moved,
            Some(PLAYBACK_RESYNC_INTERVAL)
        ));
        assert!(!playback_update_needs_broadcast(&initial, &initial, None));
        let paused = GuestPlaybackView {
            paused: true,
            ..moved.clone()
        };
        assert!(playback_update_needs_broadcast(
            &initial,
            &paused,
            Some(Duration::from_secs(1))
        ));
        let next_track = GuestPlaybackView {
            playback_id: Some("pb-2".to_owned()),
            ..initial.clone()
        };
        assert!(playback_update_needs_broadcast(
            &initial,
            &next_track,
            Some(Duration::from_secs(1))
        ));
    }

    #[test]
    fn public_types_are_send_and_sync_for_tauri_state() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<GuestServerHandle>();
        assert_send_sync::<GuestServerInfo>();
        assert_send_sync::<GuestServerConfig>();
        assert_send_sync::<GuestServerTimings>();
        assert_send_sync::<GuestPresence>();
        assert_send_sync::<GuestInviteView>();
        assert_send_sync::<GuestPlaybackView>();
        assert_send_sync::<GuestWaveformView>();
        assert_send_sync::<GuestSyncView>();
        assert_send_sync::<GuestQualityInfo>();
        assert_send_sync::<GuestQualityItem>();
        assert_send_sync::<GuestQualityRequest>();
        assert_send_sync::<GuestQualityResponse>();
        assert_send_sync::<GuestQualityResult>();
        assert_send_sync::<GuestSearchItem>();
        assert_send_sync::<GuestSearchPage>();
        assert_send_sync::<GuestSuggestion>();
        assert_send_sync::<GuestTrackBadges>();
        assert_send_sync::<GuestLyrics>();
        assert_send_sync::<GuestLyricsLine>();
        assert_send_sync::<GuestRelayConfig>();
        assert_send_sync::<GuestRelayLaneReport>();
        assert_send_sync::<GuestRelayStatusResponse>();
        assert_send_sync::<ServerError>();
    }

    #[test]
    fn default_config_matches_lan_defaults() {
        let config = GuestServerConfig::default();
        assert_eq!(config.bind_addr, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        assert_eq!(config.port, 0);
        assert!(config.enable_mdns);
        assert_eq!(config.advertised_host, None);
        assert_eq!(config.preferred_port, None);
        assert_eq!(config.state_path, None);

        let timings = GuestServerTimings::default();
        assert_eq!(timings.ping_interval, Duration::from_secs(15));
        assert_eq!(timings.stale_timeout, Duration::from_secs(45));
        assert_eq!(timings.offline_debounce, Duration::from_secs(30));
        assert_eq!(timings.offline_grace, Duration::from_secs(900));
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
