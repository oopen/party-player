# Convergence: Resume Party Session Across App Restarts

**Date**: 2027-01-01
**Status**: Implemented; local validation complete (device/APK validation pending next release)

## Coverage

- `party-core`: scheduler state (`FairTurnScheduler`, participant/round state) serializes
  for versioned persistence while preserving exact rounds and pending playback order.
- `party-node`: `PersistedPartySession` round-trips lobby members/pending joins, current
  playback, skip motion, exact pending proposals/rounds, auto-fill, host-verified track
  metadata/features and monotonic ids. Invalid version/missing host payloads are rejected
  without mutating live state. `start_new_room` clears guests/pending joins/queue/current
  playback/skip/auto-fill/history/audit and keeps host identity, join policy, library track
  metadata/features, likes and identifier sequences.
- Master: SQLite `meta` key `party_session_v1` is restored during startup before host
  identity/likes seeding/guest server startup; snapshot changes and graceful exit persist
  it; corrupt payloads fall back cleanly. `start_new_room` stops/reset playback and
  controller state, disables auto-fill arming, clears the queue, revokes guest sessions,
  persists the reset and publishes the cleared state.
- UI: Party runtime panel adds confirmation-guarded **Start new room** with externalized
  English-source i18n strings; API client exposes `start_new_room`.
- Docs: architecture, host guide, guest guide and spec-kit index updated.

## Validation

- `just check-clippy` passed.
- `just check-js` passed (svelte-check 0 errors, existing warnings only).
- `just test-rust` passed (workspace + rodio feature tests; new party-node and Master
  SQLite/reset tests included).
- `just test-js` passed across shared/ui/master/guest workspaces.
- `just check-docs` passed.
- Integrated `just check-all` and `just test-all` passed sequentially (Rust workspace +
  rodio, JS shared/ui/master/guest, docs/scripts/workflows/web build).
- APK/device restart validation remains pending on Fossibot before shipping a release.
