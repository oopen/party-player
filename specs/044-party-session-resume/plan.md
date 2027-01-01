# Implementation Plan: Resume Party Session Across App Restarts

**Spec**: [spec.md](spec.md)
**Branch**: `feature/044-party-session-resume`

## Technical Context

- `crates/party-core/src/scheduler.rs`: `FairTurnScheduler` and internal `ParticipantState`
  / `RoundState` contain the exact rounds, pending order, current proposal, features and
  sequence counters. `Lobby`, `AuditLog`, `SkipMotion`, `TrackFeatures`, `Proposal` and
  identifiers already implement serde.
- `crates/party-node/src/service.rs`: `PartyService` owns lobby/scheduler/display names/
  proposal titles/track metadata/audit/current playback/skip/auto-fill/sequences;
  `history`, `likes`, `reachable_participants` and `events` are runtime/persisted-elsewhere
  fields.
- `apps/master/src-tauri/src/db.rs`: SQLite `meta(key, value)` table is the canonical
  app-data store; `get_meta`/`set_meta` already exist. One app-data DB is used in WAL mode.
- `apps/master/src-tauri/src/lib.rs`: startup opens DB then seeds history/likes, applies
  host identity, configures collection, preloads analysis and starts the guest server.
  `monitor_loop` detects snapshot changes every 500 ms; `cleanup_on_exit` flushes DB and
  shuts the guest server down.
- Master UI runtime panel and `ConfirmRuntimeAction` already provide confirmation dialogs
  and Tauri runtime commands.

## Design

### 1. Persisted party domain state (party-core / party-node)
- Derive `Serialize`/`Deserialize` for `FairTurnScheduler`, `ParticipantState` and
  `RoundState`.
- Add `PARTY_SESSION_VERSION = 1` and `PersistedPartySession` in `party-node` containing:
  version, party name, `Lobby`, `FairTurnScheduler`, display names, proposal titles,
  host-verified track metadata, audit log, host participant, sequence counters
  (`participant`/`proposal`/`playback`/`auto_fill`), current playback state, track features,
  skip motion/requester, auto-fill proposal and auto-fill suppression.
- Store map fields keyed by `(provider, source_id)` as sorted vectors of explicit
  provider/source/value entries so JSON object keys are always strings.
- `PartyService::persisted_session()` clones the durable state.
- `PartyService::restore_persisted_session(session)` validates the version and a valid
  host member, replaces the durable fields while preserving the existing event bus, and
  starts with empty runtime history/likes/reachability. Invalid versions or missing hosts
  return a typed `ServiceError::InvalidSession` without mutating the current service so the
  Master keeps its clean default host room.
- `PartyService::start_new_room()` resets to a fresh room with the same party name and join
  policy, only the host approved (keeping the current host display name), empty queue/
  current playback/skip/auto-fill/history/audit, while preserving monotonic identifier
  sequences (no collision with persisted history or revoked sessions) and library-level
  likes, track metadata and track features.
- Unit tests cover round-trip equality of members/current/pending/rounds/auto-fill/skip,
  restored host fallback, invalid version rejection, and new-room clearing.

### 2. SQLite persistence and startup restore (Master)
- Constants `PARTY_SESSION_META_KEY = "party_session_v1"` and a bounded payload size guard.
- `persist_party_session(state)`: when the app DB is available, serialize the current
  `PersistedPartySession` and write it via `PartyDb::set_meta`; log bounded errors without
  failing the action. No filesystem path or signing secret is included.
- `restore_party_session(state)`: read meta JSON, parse/validate version, call
  `restore_persisted_session`; malformed/unknown versions log and fall back to the default
  host room. Called during setup after opening DB and before host identity/likes seeding
  and before `start_party_sync`.
- Persist whenever `monitor_loop` observes a new party snapshot, in `cleanup_on_exit`
  before DB checkpoint, and synchronously in the new-room command. Runtime history/likes
  stay in their existing SQLite tables; restore does not seed duplicate history entries.

### 3. Start new room command and UI
- Add `start_new_room` async Tauri command around a helper: cancel downloads/prefetch,
  clear loading/auto-DJ plans/transition override, restore audio focus, stop audio with
  fade, reset controller active/handled ids, reset auto-fill arming monitor flags, lock
  party and call `start_new_room()`, revoke all guest sessions through the running guest
  server handle, publish cleared snapshot/presence, notify analysis, wake playback, and
  persist the new state.
- Add `startNewRoom` in `apps/master/src/lib/api.ts`.
- Extend runtime UI (`ConfirmRuntimeAction`, `RuntimeAction`) with **Start new room** in
  the Party runtime panel and a destructive confirmation explaining that all guests are
  removed and the Up next queue is cleared. Add externalized i18n keys in Master catalog.
- The invite link token/QR remains valid for fresh guests after the reset.

### 4. Tests and documentation
- party-core scheduler serde round-trip through proposal ordering (covered via party-node
  persisted session test).
- party-node tests: persistence round-trip and new-room reset.
- Master tests with temporary SQLite DB: persist/restore round-trip, malformed meta falls
  back cleanly, new-room helper clears party and writes fresh persisted state.
- UI/API wiring checked by TS typecheck and component/helper tests where practical.
- Update `docs/developer/architecture.md`, `docs/users/host-guide.md`,
  `docs/users/guest-guide.md`, `docs/developer/spec-kit.md` and add convergence note
  after validation.

## Validation

- `just dev-fmt`
- Sequential bounded `just check-all`, `just test-all`, `just check-docs` under
  `nice -n 19` + shared validation lock.
- Device/APK rebuild to be handled with the next release request.

## Risks / Trade-offs

- Persisting on each snapshot change (debounced by the 500 ms monitor loop) trades up to
  half a second of state on an abrupt kill for avoiding synchronous DB writes per UI delta;
  graceful exit and new-room flush immediately. Constitution requires consistent recovery;
  recovered snapshot remains self-consistent because it is serialized under the party lock.
- Restoring current playback makes the controller resume the track from its start after a
  restart; this matches existing auto-advance behavior and keeps the room active.
- Guest sessions are revoked on new room, so guests see the existing session-ended screen
  and scan/join again; this guarantees old participants cannot silently re-enter the room.
