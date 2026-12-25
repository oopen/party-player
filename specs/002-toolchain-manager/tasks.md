# Tasks: Managed Media Toolchain

**Input**: `specs/002-toolchain-manager/`

## Phase 1: Crate and manifest

- [x] T001 Add `crates/party-toolchain` to workspace with dependencies (sha2, hex, ureq, zip, tar, xz2, tempfile) [FR-001, FR-004].
- [x] T002 Implement `error.rs`, `manifest.rs` with validation, target mapping and artifact selection [FR-001, FR-002].
- [x] T003 Unit tests for manifest validation and target selection.

## Phase 2: Installer state machine

- [x] T004 Implement `state.rs` (state model + atomic write) and `fetch.rs` (`Fetcher`, `UreqFetcher`) [FR-005].
- [x] T005 Implement `smoke.rs` (`SmokeTester`, `ProcessSmokeTester`) [FR-004].
- [x] T006 Implement `manager.rs`: staging, SHA-256 verification, raw/zip/tar_xz extraction with traversal protection, smoke tests, atomic activation, previous/rollback, update freeze [FR-003, FR-005–FR-008].
- [x] T007 Integration tests with fake fetcher/smoke: raw/zip installs, tamper rejection, smoke failure, freeze, rollback, state persistence, traversal rejection [US1, US2, SC-001, SC-002].

## Phase 3: CLI and M0 evidence

- [x] T008 Implement `party-toolchain` CLI (install, status, rollback, run, set-frozen) [FR-010].
- [x] T009 Add `manifests/dev-linux-aarch64.json` with pinned yt-dlp nightly and Deno artifacts/checksums.
- [x] T010 Run real spike: install yt-dlp nightly, verify checksum, `run yt-dlp --version`; run a small search/extraction probe and record evidence in `docs/m0-gates.md` (G1/G5 partial) [US3, SC-004].
- [x] T011 Run fmt/clippy/tests; update README/architecture; commit and merge `feature/002-toolchain-manager`.
