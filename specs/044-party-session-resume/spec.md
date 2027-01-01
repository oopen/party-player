# Feature Specification: Resume Party Session Across App Restarts

**Feature Branch**: `feature/044-party-session-resume`
**Created**: 2027-01-01
**Status**: Draft
**Input**: Fossibot feedback after v0.2.4:
- Closing and reopening the Master must resume the current session: Room and Up next.
- Offer an explicit action to start a new room, which removes all participants and clears
  the music queue.

## User Scenarios & Testing

### User Story 1 - Resume Room and Up next after restart (P1)
The host restarts or crashes the Master while a party is active with guests, a current
playback and a queued Up next list. On the next launch the Master restores the same room
(party name, join policy, approved members, pending join requests), the current track and
the exact Up next queue order/rounds, including auto-filled proposals and host-verified
track metadata. Existing guest sessions remain valid, so guests reconnect with their
existing cookie and automatically appear in the restored room with their previous identity
and pending tracks. Playback resumes through the normal controller path.

**Independent Test**: Persist a party with host, two guests, pending joins, current
playback, multiple rounds of pending proposals and an auto-filled proposal; serialize to
SQLite and restart a fresh service; assert the snapshot members, current playback, exact
Up next order/rounds and guest identity bindings match. A corrupt or unknown-version
persisted payload is ignored and the app starts a clean room without crashing.

### User Story 2 - Start a new room (P1)
From the Master runtime controls, the host chooses **Start new room** and confirms. The
room is reset: all guest participants, pending join requests, current playback, skip
motions, pending Up next proposals and auto-filled/skip state are cleared. Guest sessions
are revoked and connected guests are disconnected, so they must scan/join again. The host
stays in the room with the configured host identity. Library, likes, history, settings and
invite link stay available, and the cleared state is persisted immediately so a restart
does not bring the old room back.

**Independent Test**: Seed a party with guests and queued tracks; call the new-room action;
assert only the host remains, pending joins and queue/current playback are empty, guest
sessions are revoked, persisted state no longer restores old guests/tracks, and existing
library/history/likes remain untouched.

### User Story 3 - Persistence survives guest and host transitions (P2)
Guest joins/leaves, proposals, host moderation, skip votes, playback advancement and
configuration changes are persisted to the canonical SQLite store so an abrupt process
exit recovers the latest consistent room/queue state. Persistence failures are logged
without crashing playback or guest commands.

**Independent Test**: Apply a sequence of domain mutations, flush/read the SQLite meta
payload, and assert the latest snapshot-critical state is stored; invalid payload handling
and write failure tolerance are covered by unit tests.

## Requirements

- **FR-001 Restore room**: On startup, load the persisted party session from SQLite
  (canonical app database, WAL mode) before starting the guest server, host identity
  configuration and likes seeding. Restore party name, join policy, lobby members and
  pending joins, scheduler participants/rounds/current proposal and exact pending order,
  display names, proposal titles, current playback, skip motion, auto-fill proposal,
  host-verified track metadata and monotonic identifier sequences.
- **FR-002 Resume guest identity**: Persisted guest sessions and participant bindings
  remain compatible with restored members, so existing guest cookies reconnect to the same
  room identity and pending proposals without scanning a new QR code.
- **FR-003 Persist transitions**: Persist the party session whenever the party snapshot
  changes and on graceful exit/new-room reset. Exclude session-unstable data that already
  has its own persisted store (history/likes are seeded from SQLite; live reachability is
  rebuilt from presence). Do not duplicate persisted history entries on restore.
- **FR-004 Safe recovery**: Unknown versions, malformed payloads or restore errors leave
  the app in a clean default room (host present) and log a bounded diagnostic without
  panicking. Persistence writes are bounded and failures are non-fatal.
- **FR-005 New room action**: Provide a Master-only, confirmation-guarded action that
  clears all participants except the host, pending joins, queue/current playback, skip,
  auto-fill and pending analysis candidates tied to the old queue; stops/reset active
  playback; revokes all guest sessions and disconnects guests; preserves host identity,
  library, likes, settings, history and invite token; persists the reset immediately.
  Reset auto-fill arming so an empty new room is not auto-filled unexpectedly.
- **FR-006 UI and strings**: Add **Start new room** to the Master Party runtime panel with
  a confirmation dialog explaining the participant/queue reset; user-facing strings are
  externalized in the Master i18n catalog (English source).
- **FR-007 Boundaries**: Master remains sole authority; no new guest/admin protocol
  operations are exposed; local paths and secrets are never persisted in party state;
  no new dependencies; no `docs/website/` changes.

## Success Criteria

- SC-001: Restarting the Master restores members, current playback, exact Up next order,
  rounds and guest session identity; existing guest page reconnects without re-scanning.
- SC-002: **Start new room** removes all guests/pending joins/queue/current playback,
  revokes guest sessions and survives an immediate restart without old state returning.
- SC-003: Corrupt/stale persisted state starts a clean host room safely.
- SC-004: Unit/integration tests cover round-trip persistence, new-room reset, invalid
  payload handling, UI action wiring and update the active docs/spec index.

## Constraints

- Purely local app-data persistence in the existing SQLite database; use versioned JSON
  in the existing `meta` table (no new schema migration required) and no new dependencies.
- Do not alter historical merged specs; add decision/feature artifacts under spec 044 and
  update the active spec-kit/architecture/guides.
- Keep all comments, code, docs and commits in English.
