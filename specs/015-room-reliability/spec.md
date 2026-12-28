# Feature Specification: Room Reliability, Reliable Presence and In-App Notifications

**Feature Branch**: `feature/015-room-reliability`

**Created**: 2026-12-28

**Status**: Implemented

**Input**: Replace snapshot-diff polling with a typed domain event bus for Master
notifications (guest join/request/approval, offline/quit/removed, skip votes, track likes),
make presence depend only on live heartbeat-verified WebSocket connections with a 15-minute
offline grace period, and keep guest/screen connections and sessions stable across Master
restarts, port changes and network blips.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Receive meaningful in-app notifications for party events (Priority: P1)

The host sees reliable in-app notifications in the Master for guest join requests, approved
joins, guests going offline/quitting/being removed, skip votes opening/passing/rejecting and
tracks being liked/unliked. Notifications arrive from typed domain events emitted by the
authoritative party state transitions, appear as toasts while the host is active, and are kept
in a searchable notification center with unread counts and history.

**Why this priority**: Hosts currently infer changes from snapshot updates or toasts that can
miss events or duplicate them; event-driven notifications make moderation and party
awareness trustworthy.

### User Story 2 - Tune and mute notifications (Priority: P2)

The host groups/coalesces noisy notifications (for example repeated like toggles on the same
track or several guests going offline together), marks notifications read, clears history, and
sets per-category preferences or a master mute. Transient WebSocket reconnects never create
notifications.

**Why this priority**: A busy party produces many events; notification noise would make the
center useless and train hosts to ignore it.

### User Story 3 - Trust that "online" means a live connection (Priority: P1)

The Master and guests see a participant as online only while at least one authenticated
WebSocket connection is alive and answering native Ping/Pong heartbeats. WebSocket closes and
missed heartbeats mark a guest offline immediately; HTTP polling/fetches never keep a guest
online. A guest disconnected for a short network blip returns to online without re-joining.

**Why this priority**: Presence drives moderation, skip-vote quorum and room trust; stale
"online" ghosts or flapping status undermine all three.

### User Story 4 - Keep the Room stable through offline gaps (Priority: P1)

When a guest goes offline, they remain visible in Room as offline for a 15-minute grace period.
Reconnecting within that window restores online status and the existing identity without a new
join. If the grace expires, the participant is removed from Room and any active fair-queue turn
slot is released, while the session is preserved by default so the guest does not need a new QR
scan to return.

**Why this priority**: Phones lock, browsers background and Wi-Fi drops mid-party; users should
not lose their place or clutter the Room permanently after leaving.

### User Story 5 - Reconnect seamlessly after restarts, port changes and network blips (Priority: P1)

Guest and party-screen clients keep their last rendered party state while reconnecting with
exponential backoff and jitter, resume through `/api/sync` and `/ws`, and only clear their
session on HTTP 401 or an explicit "party stopped" close. The Master prefers the persisted
guest-server port, persists the invite token, server instance id and signed guest sessions so
guests survive a Master restart, and warns the host to reshare the link if an ephemeral
fallback port or changed tunnel URL requires it.

**Why this priority**: Restarting the Master (update, crash recovery, settings change) must not
force the whole room to re-scan a QR code or lose displayed playback state.

### User Story 6 - Keep room secrets protected on disk and out of logs (Priority: P1)

Invite tokens, session signing secrets, persisted sessions and server instance identifiers are
stored only in app data with restrictive permissions, are never logged or exposed to guests,
and can be rotated/revoked by the host. Corrupt or tampered state is discarded safely.

**Why this priority**: Persisting sessions and invite tokens increases the blast radius of a
local file leak or verbose log line.

## Requirements

### Domain events and Master notifications

- **FR-001 Typed event bus**: Define a typed domain event model with event metadata (event id,
  timestamp, optional actor/participant, track or vote identifiers, reason) and emit events
  synchronously from authoritative transitions in `party-core`/`party-node` and the Master like
  store. Notification delivery MUST subscribe to these events, not poll snapshots or diff
  successive `PartySnapshot` values. Event definitions and ordering MUST be pure and testable
  without network, audio or UI.
- **FR-002 Event coverage**: Emit domain events for at least: guest join requested, guest join
  approved, guest offline (stable offline transition), guest quit/explicit leave, guest removed
  (host kick or offline-grace expiry with reason), skip vote opened, skip vote passed, skip vote
  rejected/closed without passing, track liked and track unliked. Events carry enough context
  for a human-readable Master notification without reading another snapshot.
- **FR-003 Notification center**: The Master provides a notification center with bounded
  persisted history, unread count, read/unread state, mark-all-read, clear action, category
  filters and timestamps. History is Master-only and never included in guest snapshots or
  WebSocket payloads.
- **FR-004 Toasts and grouping/coalescing**: High-signal new notifications show an accessible
  toast while the Master is in the foreground. Repeated/related events are grouped or
  coalesced within a short window (for example like/unlike toggles for the same track,
  multiple offline events, or repeated join requests for the same guest) and the notification
  center shows grouped counts. Coalescing MUST NOT drop final state or unread accounting.
- **FR-005 Preferences and mute**: Per-category notification preferences (guest presence/joins,
  skip votes, likes) and a master mute/do-not-disturb toggle are persisted in Master settings.
  Muted categories suppress toasts while keeping history (clearly labeled) unless the host
  explicitly disables history for that category; preferences are applied in the notification
  pipeline, not in domain emitters.
- **FR-006 No reconnect noise**: Transient WebSocket reconnects, socket replacement, screen
  reloads, heartbeat jitter and brief offline blips that recover within the offline debounce MUST
  NOT emit offline/online notifications or duplicate join/approval notifications. Offline
  notifications fire only once per stable online-to-offline transition; explicit quit/removal
  and grace-expiry events fire immediately.

### Reliable presence and offline grace

- **FR-007 Heartbeat-based live presence**: The guest server sends native WebSocket Ping frames
  every 15–20 seconds (proposed default: every 15 s) and requires a Pong from each connection,
  tracking `last_pong_at` separately from message/HTTP activity. A connection that misses
  heartbeats beyond the stale window (proposed default: 45–60 s, e.g. 3 missed pongs) is closed
  and unregistered. Presence `online` is true only while the participant has at least one
  live, heartbeat-verified authenticated WebSocket connection. Authenticated HTTP activity
  (state/sync/search/likes/etc.) MUST NOT mark a participant online.
- **FR-008 Party screen and host presence**: The read-only party screen connection never creates
  or keeps guest presence. The reserved host participant remains pinned online in Room as
  today.
- **FR-009 Offline grace and room removal**: A participant with no live WebSocket is shown
  offline (visible in Room with last-seen) for a 15-minute offline grace period. Reconnecting
  within the grace period restores online status immediately without re-approval or a new join
  request. When the grace expires, the participant is removed from Room with a reason and any
  active fair-queue turn slot is released. **Proposed default (decision/assumption)**: preserve
  the guest's server-side session and cookie/identity mapping, so the returning guest is not
  forced to re-scan the QR code; returning after removal re-enters according to the current
  join policy. This default is recorded in the decisions section and must be confirmed before
  implementation.
- **FR-010 Presence semantics broadcast**: Presence updates are broadcast on visible changes
  (online/offline/last-seen bucket changes, removal) and coalesced; heartbeat ticks that do not
  change visible presence do not spam snapshots or notifications.

### Stable endpoint, persisted sessions and restart reconnect

- **FR-011 Persisted server identity and secrets**: Persist in app data the preferred
  guest-server port, stable invite token/secret, session-cookie signing secret, persisted guest
  sessions (including participant mapping when present), and a stable server instance id. Files
  are versioned, written atomically, and created with restrictive permissions (user-only access;
  directory and files not group/world readable on Unix; user-only ACL on Windows). Secrets MUST
  NEVER appear in logs, diagnostics exports, guest responses or Tauri events visible to guests.
- **FR-012 Port bind and fallback**: On party/server start, attempt to bind the persisted
  preferred port first (default proposal: 43123). If it is unavailable, bind an ephemeral port
  instead, update the running invite URLs/QR automatically, and notify the host prominently in
  the Master UI (toast/banner) that the link changed and must be reshared. Do not silently
  overwrite the preferred port on fallback; retry the preferred port on the next start. Reset
  preferred-port action is available to the host.
- **FR-013 Close semantics**: Use explicit application WebSocket close codes/reasons so clients
  can distinguish an intentional party stop from a Master restart/crash or network drop. At
  minimum define `party-stopped` (for example code 4001, reason `party-stopped`), session
  revoked/removed (for example code 4003) and stale heartbeat (for example code 4004), closing
  with a close frame whenever the Master stops the party deliberately. Master restart/crash or
  network loss produces an abnormal close (for example 1006 without a close frame) and MUST be
  treated as transient.
- **FR-014 Guest/screen reconnect loop**: Both guest and party-screen clients reconnect using
  exponential backoff with jitter (proposed baseline 500 ms–1 s, cap 15–30 s), honoring
  `Retry-After`/429 and retrying 5xx/network errors. While disconnected they preserve the last
  displayed snapshot, playback/queue/composition state and show a non-blocking "Reconnecting…"
  indicator instead of clearing content or flashing empty states. On reconnect they resume with
  `/api/sync` + `/ws` sync bootstrap (and preserve keyed DOM/state). Time-sensitive actions are
  not replayed blindly on reconnect.
- **FR-015 Session clearing rules**: Guest and screen clients clear their local session only on
  HTTP 401 (rejected/expired/revoked session, prompting the invite flow) or an explicit
  `party-stopped` close. They MUST NOT clear session, queue state or displayed party state on
  abnormal closes, server restarts, timeouts, failed fetches or temporary 5xx responses.
- **FR-016 Tunnel URL caveat**: When OpenTunnel is enabled, persisting the local port stabilizes
  the origin only when the tunnel URL/route is unchanged. The runtime/invite UI and guest error
  state document that a changed public tunnel URL requires the host to reshare the new link/QR;
  guests on the old tunnel origin retry with capped backoff and show a clear unable-to-connect
  state without deleting their local session or displayed state until they return via the new
  link. LAN invite URLs continue to follow the bound port as in FR-012.
- **FR-017 Host token rotation and revocation**: The host UI can rotate the invite token (old
  invites stop working; new invite URL/QR broadcast to guests/screen) and revoke all guest
  sessions (becomes 401 / explicit close, clears participant mappings as configured). Rotating
  secrets invalidates old signed cookies and persisted sessions safely; revocation takes effect
  over active WebSockets, not only on the next HTTP request.
- **FR-018 Security and privacy**: Invite/session secrets use constant-time comparison,
  cryptographically secure randomness, and redacted `Debug`/log formatting. Persisted state
  corruption/tampering is detected and reset to safe fresh state without crashing startup.
  Session files and signing secrets are never bundled into shareable diagnostics or thrown in
  error messages. Session fixation/reuse is prevented when sessions are revoked or a guest is
  kicked. Guest-visible payloads expose no server secrets, filesystem paths or other guests'
  session data.
- **FR-019 Validation and acceptance**: Unit/property tests cover domain-event emission per
  transition, notification grouping/preferences/mute, presence heartbeat/stale/grace/removal and
  turn-slot release with fake time. Integration tests cover native Ping/Pong stale closes,
  HTTP activity not affecting online, persisted sessions/tokens across server restart, port
  fallback and host warning, close-code semantics, 401-vs-transient reconnect behavior, token
  rotation/revocation and file permissions. Manual/soak validation covers Master restart,
  phone sleep/network loss within and beyond grace, changed tunnel URL and long-running
  WebSocket stability. `just check-all`, `just test-all`, `just build-web` and
  `just check-docs` pass locally before completion.

## Decisions and Assumptions

- **Offline grace default**: 15 minutes visible-offline before removal from Room; proposed
  default preserves the session cookie/session record while releasing the active fair-queue turn
  slot. Whether a guest returning after grace expiry is auto-approved or re-enters the join
  lobby (and whether their likes/queue ownership remain) follows the current join policy unless
  the maintainer chooses a stricter default; this must be confirmed at plan review.
- **Heartbeat constants**: proposed 15 s native Ping interval and 45 s stale timeout (3 missed
  Pongs), exposed as test-overridable constants rather than user settings.
- **Notification offline debounce**: propose 30 s (or stale-heartbeat expiry, whichever is
  clearer) for the stable offline notification; reconnect within the window cancels it.
- **Close codes**: propose 4001 `party-stopped`, 4003 `session-revoked`/`removed`, 4004
  `stale-heartbeat`; codes are documented in the protocol and guest client.
- **Preferred port fallback**: keep the configured preferred port for retry on the next start
  even when an ephemeral port is used this time.
- **Session persistence scope**: persisted sessions cover both participant-linked and
  pre-join session cookies; `party-stopped`/logout clears them as specified by host controls.

## Success Criteria

- Master notifications for the listed party events arrive from typed domain events, never from
  snapshot diff polling, with working toasts, unread counts, persisted history, grouping,
  preferences and mute.
- A guest with only HTTP polling (no live WS) is offline; a live WS with answered Ping/Pong is
  online; missed heartbeats close the connection within the stale window.
- A guest offline for under 15 minutes reconnects as online without re-join; after 15 minutes
  the participant is removed from Room and turn slot released while the session can still
  recover per the confirmed decision.
- Restarting the Master preserves invite token, port preference, instance id and guest
  sessions; guests resume via `/api/sync` + `/ws` without clearing state; explicit party stop
  clears sessions via the documented close code.
- Port fallback notifies the host to reshare the link; changed tunnel URLs are surfaced clearly.
- Token rotation/revocation, restrictive file permissions and no-secret logging are verified by
  tests and manual inspection.
- `just check-all`, `just test-all`, `just build-web` and `just check-docs` pass locally.

## Out of Scope

- Push notifications, email/SMS/OS native notifications or web push for guests.
- Master-to-guest notifications or a guest notification center.
- Remote/cloud session sync or sharing sessions across Master installations.
- Multi-master/clustered party servers or load-balanced guest servers.
- Automatic re-issuing or migration of OpenTunnel public URLs across restarts beyond detecting
  and surfacing the change.
- Persisting party queue/playback state beyond what already exists (crash recovery remains in
  the existing party persistence path).
- Playlist/history redesign or changes to fair-queue ordering beyond releasing a removed
  participant's active turn slot.
