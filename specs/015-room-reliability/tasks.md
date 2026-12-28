# Tasks: Room Reliability, Reliable Presence and In-App Notifications

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (manual validation pending)

## Phase 1 - Domain event bus and notification rules

- [x] T001 Add typed `DomainEvent`/metadata/event-bus primitives in `party-core::events` with
  unit tests for ordering, lock-free subscriber dispatch and redacted display (FR-001, FR-018).
- [x] T002 Add pure notification preference, grouping/coalescing and stable-offline debounce
  logic with fake-time unit/property tests covering like toggles, offline bursts, join
  requests, mute and unread accounting (FR-003, FR-004, FR-005, FR-006).
- [x] T003 Emit join requested, join approved, guest removed (host/grace reasons), skip vote
  opened/passed/rejected and track liked/unliked events from `party-node` authoritative
  transitions; test exact event sequences and no events on rejected actions (FR-001, FR-002).
- [x] T004 Add explicit guest `leave_party` action/message and guest Room confirmation UI; emit
  `GuestQuit`, end membership/session and reject it for non-members (FR-002, FR-017).
- [x] T005 Connect `PartyService`/presence publishers to the shared event bus without holding
  locks during callbacks; add reentrancy/deadlock tests (FR-001).

## Phase 2 - Master notification service and UI

- [x] T006 Add Master notification service consuming domain events, applying preferences/mute,
  grouping, bounded persisted history and read/unread state; unit tests for restart recovery
  and corrupt file tolerance (FR-003, FR-004, FR-005, FR-006).
- [x] T007 Add Tauri commands and `party://notifications` event/DTOs in `api.ts` for fetching,
  mark read/all read, clear and notification preferences; keep notification data Master-only
  and add tests that guest payloads/commands exclude it (FR-003, FR-005, FR-018).
- [x] T008 Build Master notification center UI (bell/unread badge, panel, category filters,
  timestamps, grouped counts, mark-all-read, clear, empty state) and settings/preferences/mute
  controls with accessible labels, keyboard focus and mobile layout (FR-003, FR-004, FR-005).
- [x] T009 Integrate grouped/mute-aware notification toasts with existing Master toast
  system; verify no toasts/history entries from transient WS reconnects or heartbeat ticks
  (FR-004, FR-006).

## Phase 3 - Heartbeat presence and offline grace

- [x] T010 Rewrite `PresenceTracker` with per-connection `last_pong_at`, participant connection
  sets, stable offline timestamps and pure fake-time tests; remove HTTP `touch` from
  `require_session` and all REST paths (FR-007).
- [x] T011 Implement native Ping every 15 s (overridable constants), Pong-only liveness and
  stale close at 45 s with close code 4004; add server integration tests with fake time for
  pong handling, stale closes and HTTP-only guests staying offline (FR-007, FR-013).
- [x] T012 Exclude party-screen connections from guest presence, keep host pinned online and
  coalesce presence broadcasts to visible changes only (FR-008, FR-010).
- [x] T013 Implement 15-minute offline grace: immediate offline visibility, debounced
  `GuestOffline` notification, reconnect-within-grace restore without re-join, grace-expiry
  removal from Room with `GuestRemoved` reason and active fair-queue turn-slot release while
  preserving session/cookie per confirmed default (FR-006, FR-009, FR-010).
- [x] T014 Publish stable presence/removal transitions on the shared event bus; test offline
  debounce cancellation, multiple tabs/sockets per session and screen-reload silence
  (FR-001, FR-006, FR-007, FR-009).

## Phase 4 - Persisted server identity, port stability and revocation

- [x] T015 Extend `GuestServerConfig`/state with versioned atomic persisted state
  (preferred port, invite token, signing secret, sessions, server instance id) and restrictive
  permissions; implement corrupt/tampered state recovery and tests for restart persistence,
  redaction and Unix file modes (FR-011, FR-018).
- [x] T016 Implement signed session cookies and persisted session validation with
  constant-time checks; test valid/corrupt/expired/revoked cookies and session cap behavior
  (FR-011, FR-017, FR-018).
- [x] T017 Implement preferred-port bind with ephemeral fallback, `GuestServerInfo`/runtime
  fallback fields, invite URL/QR rebuild, host notification/banner to reshare and
  reset-preferred-port command; test bind conflict fallback and preferred retry (FR-012,
  FR-016).
- [x] T018 Make OpenTunnel/start use actual bound port and surface changed public URL warnings
  in runtime/invite UI with host reshare guidance; test URL-change detection (FR-016).
- [x] T019 Add host commands/UI to rotate invite token and revoke all guest sessions; close
  affected active WebSockets with 4003 and invalidate HTTP/WS reconnects with 401; test active
  and future connections (FR-017, FR-018).

## Phase 5 - Close semantics and guest/screen reconnect

- [x] T020 Distinguish explicit party stop from Master exit/restart: send 4001
  `party-stopped` only on deliberate stop, clear/revoke sessions as specified, keep sessions
  on restart; test close frames/codes and persisted-session resume (FR-013, FR-015).
- [x] T021 Implement guest reconnect state machine with exponential backoff + jitter, 429
  `Retry-After`, network/5xx retry and immediate retry on online/visibility events; preserve
  last displayed snapshot/playback/queue/lyrics/invite state and show non-blocking
  `Reconnecting…` status (FR-014, FR-015).
- [x] T022 Implement close-code handling on guest/screen clients: 4001 stops reconnect and
  clears session, 4003 clears session with removed/revoked message, 401 clears session and
  prompts invite, abnormal closes preserve state and reconnect; verify resume through
  `/api/sync` and `/ws` sync before clearing reconnecting state (FR-014, FR-015).
- [x] T023 Add shared JS tests for backoff/jitter/close-code handling and preserve-state
  behavior; verify time-sensitive actions are not replayed blindly on reconnect (FR-014).

## Phase 6 - Convergence, docs and validation

- [x] T024 Update protocol comments, architecture/host/dev docs and Spec Kit index for
  notifications, presence/grace, close codes, persisted state, token rotation/revocation and
  port/tunnel caveats (FR-018, FR-019).
- [x] T025 Run `just check-rust`, `just test-rust`, `just check-js`, `just test-js`,
  `just check-all`, `just test-all`, `just check-docs` and `just build-web`; fix failures
  (FR-019).
- [x] T026 Perform local dev-native + LAN phone validation: Master restart resume, phone
  sleep/airplane blip within grace, offline beyond grace removal/turn release, explicit party
  stop, port conflict fallback, tunnel URL change, token rotation/revocation, notification
  toast/center/preferences/mute (FR-019).
- [x] T027 Obtain maintainer approval of decisions (grace session preservation/rejoin policy,
  heartbeat/debounce constants, close codes) and local visual validation before commit/push
  (FR-019).
