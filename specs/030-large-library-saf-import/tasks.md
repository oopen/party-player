# Tasks: Large Library SAF Import and On-Demand DJ Analysis

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: In progress

## Phase 1 - SAF reader and streaming scan

- [x] T001 Add `tauri-plugin-fs` dependency/plugin and replace `/proc/self/fd` with resolved document URI + official Android Fs bridge in `SafPlugin`/`android_saf`.
- [x] T002 Remove 10 000 SAF scan cap and per-file metadata probing; add streaming batch scan with cancellation and discovered-count progress.
- [x] T003 Preserve metadata/analysis on unchanged rescan and chunk-import large folders.

## Phase 2 - On-demand analysis and migration

- [x] T004 Introduce `unanalyzed` state; stop enqueueing collection analysis jobs on import/scan.
- [x] T005 Migrate existing pending/analyzing/failed tracks and jobs to on-demand; one-time SAF metadata reset; preserve done; update clear-cache analyses.
- [x] T006 Fix foreground lifecycle (promote/cancel/finish/fail, done skip, retry after leaving queue) and prune local errors.

## Phase 3 - Lightweight metadata worker

- [x] T007 Add metadata probe/claim/apply methods and DB batch update.
- [x] T008 Add bounded-concurrency metadata loop, notifications and throttled snapshots.
- [x] T009 Expose metadata/unanalyzed/discovered counts in collection DTOs.

## Phase 4 - Master UI

- [x] T010 Frontend types/helpers: `unanalyzed`, storage labels, metadata/unanalyzed counts, activity phases.
- [x] T011 Update CollectionActivityBar and folder dialog/track rows with discovered/metadata/on-demand UI and i18n.
- [x] T012 Add/update JS helper and activity tests.

## Phase 5 - Validation and docs

- [x] T013 Update docs/spec-kit/spec tasks for 029 and 030; run check-docs.
- [x] T014 Run `just dev-fmt`, `check-all`, `test-all`, web build/check (local validation passed; Android APK/device validation still pending).
- [x] T015 Record convergence notes and residual device validation items.

## Convergence notes

- Local validation passed: `dev-fmt`, `check-js`, `test-js`, `check-rust`/`check-clippy`, `test-rust` (including 10k+1 import test after O(N²) fix), `check-docs`, `build-web` and `check-web-build`.
- Spec 016 pure core (`crates/party-relay` + `packages/shared/src/relay`) is added and tested in workspace; integration tasks remain open.
- Residual: Android debug/release APK build and Fossibot device validation for SAF >10k import, metadata progress, on-demand analysis, playback, and Party screen.
