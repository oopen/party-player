# Tasks: Resume Party Session Across App Restarts

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md) | **Status**: Implemented and locally validated (check-all + test-all green); device validation pending release

## Phase 1 - Domain persistence
- [x] T001 Derive serde for scheduler state and add versioned `PersistedPartySession` with map-safe track metadata/features serialization in `party-core`/`party-node`.
- [x] T002 Implement `PartyService::persisted_session`, `restore_persisted_session` (version validation, host fallback) and `start_new_room`; add unit tests for round-trip, invalid version and reset.

## Phase 2 - Master SQLite persistence and startup restore
- [x] T003 Add SQLite meta persistence helpers in Master (`party_session_v1`), restore on startup before host identity/likes/guest server, persist snapshot changes, graceful exit and bounded error logging.
- [x] T004 Add Master tests for DB persist/restore round-trip, malformed/unknown payload fallback and reset persistence.

## Phase 3 - New room command and Master UI
- [x] T005 Add `start_new_room` Tauri command resetting playback/controller/auto-fill, clearing party, revoking guest sessions and persisting immediately.
- [x] T006 Add API client + Party runtime **Start new room** button/confirmation with externalized i18n strings.

## Phase 4 - Docs and validation
- [x] T007 Update architecture, host/guest guides, spec-kit index and add convergence/validation notes.
- [x] T008 Run sequential `just check-all`, `just test-all`, `just check-docs` and record results.
