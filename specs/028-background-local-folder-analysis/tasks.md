# Tasks: Background Local Folder Scan and Full SAF Analysis

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (device SAF validation pending)

> Validate sequentially through `just` with niced/flocked/bounded env. Never modify `docs/website/`; no secrets or local paths in tracked files.

## Phase 1 - Reader-backed analysis (party-analysis)

- [x] T001 Add reader/reopen input abstraction and reader-backed decode paths (Opus + Symphonia fallback) in `crates/party-analysis/src/audio.rs`.
- [x] T002 Refactor `AnalysisEngine` to share post-decode pipeline and expose `analyze_reader_with_options_and_waveform` with cache sidecar/byte-size support in `crates/party-analysis/src/lib.rs`.
- [x] T003 Add reader-vs-path parity, sidecar invalidation and cancellation tests in `party-analysis`.

## Phase 2 - Collection analysis for SAF and legacy healing

- [x] T004 Extend `CollectionJob`/`claim_next_job` with Path/Tree source support; enqueue tree tracks as pending in `add_tree_folder` and allow SAF in `reanalyze`.
- [x] T005 Heal legacy SAF `failed` tracks with unsupported-analysis error at configuration/hydration and rescan; keep genuine failures failed.
- [x] T006 Add `android_saf::analysis_input` reader factory and use it in collection/foreground analysis lanes; store SAF waveform/analysis in app DB only; handle permission revocation.
- [x] T007 Remove forced SAF waveform-unavailable behavior in playback and serve stored waveform when available.
- [x] T008 Add Rust tests for tree jobs, legacy healing, reader analysis, waveform storage and errors.

## Phase 3 - Background scan queue and progress

- [x] T009 Add serialized background `CollectionScanQueue` with dedupe/cancellation, low-priority worker, startup resume and analysis notification.
- [x] T010 Split/refactor path and SAF scan registration vs execution; populate `scan_progress`, publish throttled snapshots.
- [x] T011 Make add/pick/rescan commands return promptly after enqueue; close UI dialog; support adding more folders while work runs; preserve validation errors.
- [x] T012 Add tests for queue ordering/dedupe/remove cancellation/queued folder snapshots/scan progress.

## Phase 4 - Frontend UI

- [x] T013 Add pure `collectionActivityState` helper + JS tests for scan/analysis/paused/idle progress.
- [x] T014 Add accessible global `CollectionActivityBar.svelte` below header on all tabs and remove duplicate inline Sounds progress panel.
- [x] T015 Auto-close folder dialog after successful add enqueue; show queued/scanning per-folder status; allow adding more folders while background work runs.
- [x] T016 Remove Host badge label info block from Settings and drop unused i18n keys; keep preview/fixed Host badge.

## Phase 5 - Docs, validation, convergence

- [x] T017 Update user/developer docs and Spec Kit index for spec 028; check docs/scripts/workflows.
- [x] T018 Run `just check-all` and `just test-all`, web build/check, Rust/JS tests; Android Kotlin compile/APK validation as environment allows.
- [x] T019 Record convergence notes, manual device verification needs, and prepare PR/APK for user testing.

## Convergence notes

- Local validation passed for Rust workspace/party-analysis/collection/SAF flow, JS tests (root scripts + workspace), Svelte/TypeScript checks, web build budgets, docs/scripts/workflows, and a local arm64 Android debug APK build (debug-signed, scratch arm64 NDK used only for local validation; repository/CI NDK policy unchanged).
- Device validation on Fossibot F102 remains required after installing the new APK: verify the existing 1250 SAF tracks transition from failed to pending/analyzing/done, add folders while background work runs, confirm the top activity bar across tabs and SAF waveform playback, and test permission revocation/re-pick.
- Playlist URL expansion remains out of scope; SAF provider streaming analysis uses reopenable document descriptors without copying files.
