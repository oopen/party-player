# Tasks: Collection Metadata Performance and Responsive UI

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md) | **Status**: Implemented

## Phase 1 - Backend events and batch metadata
- [x] T001 Add `CollectionSummaryDto`/`CollectionMetadataDeltaDto`, `CollectionManager::summary`, `track_dtos_for_ids`, metadata cursor, and `apply_metadata_batch` with DB write outside collection lock (`apps/master/src-tauri/src/collection.rs`).
- [x] T002 Rework `metadata_loop` to batch/concurrency/priority, publish throttled `party://collection-progress` + `party://collection-metadata`, and final full snapshot (`apps/master/src-tauri/src/lib.rs`).
- [x] T003 Replace scan progress full snapshots with summary events; remove metadata-triggered full snapshot polling/deep compare in monitor loop; sync PartyService only changed tracks (`apps/master/src-tauri/src/lib.rs`).
- [x] T004 Add Rust tests for cursor claims, batched metadata apply/persist and summary/delta DTOs (`apps/master/src-tauri/src/collection.rs`).

## Phase 2 - Frontend lightweight progress/delta
- [x] T005 Add collection summary/delta types, normalizers and event subscriptions (`apps/master/src/lib/api.ts`).
- [x] T006 Add pure helpers for summary shallow merge and delta track merge and tests (`apps/master/src/lib/library.ts`, `shared-helpers.test.ts`).
- [x] T007 Handle progress without replacing tracks or refreshing server queries; apply deltas to visible page and lazily coalesce full tracks merge; flush on Sounds/final snapshot (`apps/master/src/routes/+page.svelte`).

## Phase 3 - Validation and docs
- [x] T008 Update docs/spec-kit index and host guide for performance behavior; add spec 032 convergence notes.
- [ ] T009 Run `just check-all`, `just test-all` sequentially with `nice -n 19`; verify docs; build/publish signed test APK after validation.

## Convergence Notes

- Baseline measured on Fossibot F102 (Android 13, app 0.2.2): 38.55% janky frames,
  90th percentile 150 ms, 99th percentile 300 ms, three Choreographer stalls of 32–36
  frames (~530–600 ms), app CPU 64–244%, WebView CPU up to 394%, WebView RSS 3.7–4.2 GB;
  playback had no xrun.
- Implemented lightweight `party://collection-progress` summaries and
  `party://collection-metadata` deltas; frontend keeps `collection.tracks` separate from
  progress, applies visible-page deltas immediately, defers full merge while hidden,
  guards stale revisions and replays pending deltas after page queries.
- Metadata worker batches DB writes outside the collection lock, uses a cursor claim
  scanner, low-priority dedicated tasks sequentially, bounded retries/timeout cleanup and
  final authoritative snapshot; background/local analysis and cached-track analysis emit
  deltas instead of full snapshots; scan progress uses lightweight summaries with
  throttling; monitor skips while metadata/scan active and keeps a 60 s safety reconcile.
- Delta DTOs preserve likes, like counts and waveform availability from SQLite; scan/remove/
  re-add race guards ignore updates whose claim was cleared; DB failures release claims
  instead of pretending success; migration/atomic settings behavior from spec 031 remains.
- Independent parallel audits reviewed backend, frontend and spec/docs; findings fixed
  (revision ordering, progress decoupling, pending-map memory, cached analysis deltas,
  thread priority poisoning, scan-time monitor snapshots, stale claims, DB failure,
  like/waveform preservation, normalization).
- Local validation passed sequentially with `nice -n 19` and shared lock: `just check-all`,
  `just test-all`, `just check-docs` (Rust workspace tests including 10k import and new
  batch/cursor test; JS suites with 40 Master tests).
- Residual: signed APK rebuild and Fossibot logcat/gfxinfo comparison pending to confirm
  reduced jank/RSS/CPU; periodic 60 s monitor safety refresh remains; desktop path scans
  still probe metadata inline in their low-priority scan task; failed metadata reads keep
  filename fallback and complete as probed.
