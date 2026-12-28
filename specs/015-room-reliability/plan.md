# Implementation Plan: Room Reliability, Reliable Presence and In-App Notifications

**Branch**: `feature/015-room-reliability` | **Date**: 2026-12-28 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Domain events: new `crates/party-core/src/events.rs` (typed `DomainEvent`, metadata,
  in-process event bus with redacted display) and `crates/party-core/src/notifications.rs`
  (pure preference/grouping/coalescing rules if not kept in the Master service).
- Authoritative transitions: `crates/party-node/src/service.rs` lobby join/request/approve,
  kick/remove, skip vote open/resolve, `toggle_track_like`, and offline-grace removal with
  turn-slot release. `crates/party-core/src/audit.rs` remains the audit sink.
- Guest server: `crates/party-server/src/lib.rs` (`GuestServerConfig`, `GuestServerHandle`,
  `GuestServerInfo`), `state.rs` (presence rewrite), `http.rs` (heartbeat, stale closes,
  close codes, session revocation, remove HTTP presence touch), `session.rs` (persisted,
  signed sessions, rotation/revocation), `actions.rs` (explicit quit/leave action), and a new
  persistence/heartbeat module. All new state remains inside the embedded server thread model.
- Master backend: `apps/master/src-tauri/src/lib.rs` (event-bus subscriber, notification
  service/store, Tauri commands and `party://notifications`/runtime updates, preferred port
  and persisted server config path, host warnings for port/tunnel changes).
- Master frontend: `apps/master/src/lib/api.ts` (notification DTOs/commands/events and
  runtime warning fields), new notification center/toast components, `toast.svelte.ts`,
  `+page.svelte` header/sidebar controls, preferences UI.
- Guest/screen clients: `crates/party-server/src/guest/index.html` and
  `crates/party-server/src/guest/screen.html` (reconnect state machine, close-code handling,
  preserved state, non-blocking Reconnecting state).
- Persistence: versioned app-data state file (proposed `<app-data>/server-state.json`) with
  preferred port, stable invite token, session cookie signing secret, session records and
  server instance id; notification history in `<app-data>/notifications.json`; preferences in
  existing `AppSettings`. Restrictive permissions on secret/state files.
- Dependencies: reuse existing `getrandom`, `sha2`, `hex`, `serde`; if HMAC is used for signed
  cookies, adopt/pin a stable RustCrypto `hmac` release and record it in
  `docs/developer/versions.md` during implementation.
- Protocol: native WebSocket Ping/Pong (`axum`/`tungstenite`), application close codes
  (proposed 4001 `party-stopped`, 4003 `session-revoked`/`removed`, 4004 `stale-heartbeat`),
  existing `/api/sync` and `/ws` sync bootstrap. No guest admin surface is added.

## Design

1. **Typed domain event bus (`party-core`, `party-node`)**
   - Define `DomainEventId`, `DomainEvent` and typed payload variants for:
     `GuestJoinRequested`, `GuestJoinApproved`, `GuestOffline`, `GuestQuit`, `GuestRemoved`
     (reason: host-removed, offline-grace-expired, etc.), `SkipVoteOpened`, `SkipVotePassed`,
     `SkipVoteRejected`, `TrackLiked`, `TrackUnliked`. Include timestamp, actor/participant,
     display name when available, track/provider/source metadata and vote/round identifiers.
   - Add an `EventBus` with subscribe/publish semantics owned or borrowed by `PartyService`
     and shared read-only with the guest server. Publish after the authoritative mutation
     succeeds (never on rejected actions) and release all locks before invoking subscribers so
     a subscriber cannot deadlock party/server state. Tests construct a bus and assert exact
     event sequences per transition.
   - Master's subscriber forwards events into a notification service via a non-blocking
     channel; guest server presence publishes `GuestOffline` only at the stable transition
     (below). Remove any snapshot-diff based notification triggering.

2. **Master notification service and UI**
   - `NotificationService` consumes domain events, applies per-category preferences/mute,
     coalesces/grouping windows (for example like toggles on one track, offline bursts,
     repeated join requests from same participant) without losing final state or unread
     counts, and persists bounded history with read/unread state.
   - Emit `party://notifications` snapshots; expose Tauri commands to fetch notifications,
     mark one/all read, clear history, and update notification preferences. Keep
     notification payloads Master-only (never add to `PartySnapshot`, `GuestSyncView`, guest
     REST or `/ws`).
   - Master UI: notification bell with unread badge, notification center panel/list with
     category filters, timestamps, grouped entries, mark-all-read/clear; toast integration
     with grouping and mute-aware behavior; settings/preferences section for category toggles
     and master mute. Accessibility labels, keyboard focus and mobile layout.

3. **Heartbeat-verified presence and offline grace (`party-server`)**
   - Rewrite `PresenceTracker` around per-connection records keyed by connection id with
     `connected_at`, `last_pong_at` and session/participant binding, plus per-participant
     connection sets and `disconnected_at`. Only `Message::Pong` refreshes `last_pong_at`;
     text/binary/HTTP activity does not. Set initial `last_pong_at` at socket registration.
   - Server sends native Ping every 15 s (constants overridable in tests) and closes a socket
     at 45 s stale (3 missed Pongs) with code 4004. A periodic tick removes stale sockets and
     recomputes visible presence. Online is true only while at least one connection is live and
     not stale; remove `touch` from `require_session` and all HTTP paths.
   - When a participant's last live socket ends, mark offline immediately (visible in Room with
     last-seen), schedule grace expiry at 15 minutes and emit a debounced `GuestOffline`
     notification event after the short reconnect debounce so blips do not notify. Reconnect
     within grace cancels expiry/offline debounce, restores online and keeps existing session,
     membership and identity without a new join.
   - Grace expiry calls `PartyService` removal with reason `OfflineGraceExpired`, releasing the
     active fair-queue turn slot and emitting `GuestRemoved`; session record/cookie is preserved
     per the spec decision, with participant mapping handled so a returning guest rejoins under
     current policy. Host kick emits `GuestRemoved` reason `HostRemoved` and revokes session.
     Explicit guest leave action (`leave_party`) clears membership and session, emits
     `GuestQuit`, and is exposed in the guest Room UI with confirmation.
   - Windows/rooms: multiple tabs share a session; only when the last live connection is lost
     does presence go offline. Party screen connections are excluded from guest presence. Host
     remains pinned online.

4. **Persisted server state, stable port and restart resume**
   - Extend `GuestServerConfig` with a state file path and preferred port; load/validate the
     versioned state file in `GuestServer::start` (or a preceding store step) before binding.
     Persist `server_instance_id`, `preferred_port`, `invite_token`, `session_signing_secret`
     and session records (signed cookie id/mac metadata, participant binding, created/last-seen
     timestamps). Use atomic write (temp file in same directory + rename), restrictive
     permissions (user-only directory/files on Unix, best available user-only ACL on Windows),
     and safe fallback (quarantine/replace corrupt state, regenerate secrets) without logging
     secret values.
   - Attempt the persisted preferred port (default proposal 43123) first; on bind failure
     fall back to port 0 and record actual bound port plus fallback flag in `GuestServerInfo`
     and runtime DTO. Rebuild invite URL/QR from actual port; emit a host notice/banner asking
     to reshare the link; keep preferred port for next start. Add reset-preferred-port command.
     Tunnel start uses actual bound port; if the public URL changes, runtime/invite UI warns the
     host and documents that a changed tunnel origin requires resharing (browser cookies are
     origin/host scoped).
   - Persist session creation/participant binding/revocation promptly; load existing sessions
     on restart so guest cookies remain valid when origin is unchanged. Sign session cookie
     values (e.g. session id + MAC) with the persisted secret; validate constant-time and
     reject/treat tampered values as 401. Keep bounded session count and prune invalid records.
   - Add host controls to rotate the invite token (new invite URL/QR broadcast; old invites
     rejected) and revoke guest sessions (persisted removal, 4003 close on active sockets,
     401 on HTTP/WS reconnect). Revocation/rotation never prints tokens.

5. **Close semantics and reconnect state**
   - Distinguish deliberate stop from process exit/restart: `stop_party_inner` calls a shutdown
     path that broadcasts close code 4001 reason `party-stopped` and revokes/clears sessions;
     normal Master app exit on restart does not send `party-stopped` so sockets close
     abnormally/without that code and clients reconnect. Removal/revocation closes affected
     connections with 4003 (`removed`/`session-revoked`). Stale heartbeat closes with 4004.
     Track connections per session/participant to actively close them on revocation/removal.
   - Guest and screen JS implement a shared reconnect state: attempt counter, exponential
     backoff with random jitter (for example 500 ms–1 s base, capped 15–30 s), `Retry-After`
     on 429, reset after a successful `/api/sync` or WS `sync`. Preserve the last rendered
     snapshot/playback/queue/lyrics/invite DOM and show `Reconnecting…` banner/status; keep
     REST fallback only while socket is unavailable (as today) but never clear displayed state.
     Retry immediately on browser `online`/visibility resume.
   - Close/error handling: code 4001 clears local session and shows party stopped (no
     reconnect); 4003 clears local session and shows removed/revoked message (no reconnect);
     401 from any fetch/sync clears local session and prompts invite; 1006/1011/1001/5xx/network
     keep last state and reconnect; only successful sync clears reconfirming status. Screen
     uses the same close/retry rules.
   - Extend protocol docs/comments for close codes, sync resume and stable instance id;
     `GuestSyncView` may expose the non-secret instance id so clients can detect a different
     server and log/debug safely without exposing secrets.

6. **Security hardening and documentation**
   - Redacted `Debug` for invite/session/signing secrets; never log tokens, cookies, signatures
     or full state files; keep redaction in diagnostics export; update architecture/host guide
     and Spec Kit index only when implementation proceeds (this artifact only creates specs).
   - Verify file permissions in tests, tamper handling, constant-time comparison, session
     fixation/revocation, removal/quit semantics and that guests cannot access Master
     notification commands/events or read persisted secrets.

## Validation

- `just check-rust`, `just test-rust`, `just check-js`, `just test-js`, `just check-all`,
  `just test-all`, `just check-docs`, `just build-web` (and `just check-versions` if a new
  crate is added).
- New tests: `party-core` event-bus/domain-event and notification rule unit/property tests;
  `party-node` event emission per join/approval/kick/vote/like/offline-expiry transition and
  turn-slot release; `party-server` integration tests with fake time/sockets for ping/pong
  stale closes, HTTP activity not granting online, quiet reconnect debounce, 15-minute grace
  and removal, persisted sessions/secrets across restart, preferred-port fallback + host
  warning, close-code matrix, 401 vs transient reconnect, token rotation/session revocation,
  corrupt state recovery and Unix file modes; Master unit tests for notification
  coalescing/preferences/persistence and runtime warning DTOs; JS/web tests for close-code and
  backoff behavior.
- Manual/soak validation in `just dev-native` plus a LAN phone: Master restart with guest
  resume, phone sleep under/over grace, airplane-mode blip (no notification, Reconnecting
  state preserved), explicit party stop (session cleared), token rotation/revocation, port
  conflict fallback, tunnel URL change warning.

## Risks

- Browsers cannot send protocol Ping frames from JS; liveness relies on the browser's
  standards-compliant automatic Pong to server Pings. Some intermediaries may delay control
  frames; stale timeout must tolerate a full ping interval plus jitter and be validated through
  OpenTunnel.
- Persisted session/signing secrets raise local compromise impact; permissions, redaction,
  revocation and safe corrupt-state recovery are required, and tokens should not be exported.
- Changing the port changes the LAN URL; browser cookies are host-scoped (not port-scoped) so
  persistence helps on the same host, while tunnel hostname changes create a new origin where
  old cookies are unavailable and the host must reshare the link.
- Explicit stop vs Master crash/restart distinction depends on delivering a close frame before
  shutdown; process kill/network loss cannot deliver 4001 and must stay transient by design.
- Event subscribers must never run while party/server mutexes are held; keep event dispatch
  non-blocking and covered by reentrancy/deadlock tests.
- Offline grace removal interacts with fair-queue slots and membership; confirm the
  session-preservation/rejoin-policy decision before implementing FR-009.
- Moving presence off HTTP activity may reveal previously masked dead connections; heartbeat
  constants and reconnect UX must be validated on real phones and through the tunnel.
