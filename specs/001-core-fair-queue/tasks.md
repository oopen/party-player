# Tasks: Core Fair Queue — Lobby and Auto-DJ Director

**Input**: `specs/001-core-fair-queue/`

## Phase 1: Lobby and audit

- [x] T001 Implement `lobby.rs`: `JoinPolicy`, `JoinRequest`, `JoinOutcome`, `LobbyError`, `Lobby` with request/approve/reject/pending/approved APIs [FR-001, FR-002].
- [x] T002 Add lobby audit events (`JoinRequested`, `JoinAdmitted`, `JoinRejected`) to `audit.rs` and test serde round-trip [FR-010].
- [x] T003 Unit tests for lobby policies, name validation, duplicates, arrival order, approve/reject [US1].

## Phase 2: Auto-DJ Director

- [x] T004 Implement Auto-DJ types and settings in `autodj.rs` (`AutoDjProfile`, `AutoDjSettings`, `BeatGrid`, `CuePoint`, `TrackAnalysis`, `TransitionStyle`, `TransitionEffect`, `TransitionDecision`) [FR-003, FR-008, FR-009].
- [x] T005 Implement candidate evaluation and timing for `FadeOutIn`, `BeatAlignedFade`, `CrossfadeBarAligned` [FR-004, FR-005, FR-007].
- [x] T006 Implement `BassSwapCrossfade`, `FilterSweepCrossfade`, `DownbeatCut` with Smart-profile gates and effects [FR-006].
- [x] T007 Implement integer scoring, fixed-priority tie-break and human-readable reasons [FR-004].
- [x] T008 Unit tests: each candidate selection, profile restrictions, missing grid fallback, BPM tolerance, confidence gates, intro cut default/trusted, tie-break [US2].
- [x] T009 Property tests: overlapping timing invariants, `outgoing_end <= duration`, no overlap when BPM incompatible, FadeOutIn always returned for invalid/missing analysis [SC-002, SC-003].

## Phase 3: Integration and verification

- [x] T010 Export new APIs from `lib.rs`, update README/architecture stack notes as needed.
- [x] T011 Run fmt, clippy `-D warnings`, `cargo test --workspace`; record results; complete Spec Kit convergence notes in `specs/001-core-fair-queue/`.
