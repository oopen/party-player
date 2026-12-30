# Implementation Plan: Background Local Folder Scan and Full SAF Analysis

**Branch**: `feature/028-background-local-folder-analysis` | **Date**: 2026-12-30 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Master Tauri backend: `apps/master/src-tauri/src/{lib.rs,collection.rs,android_saf.rs,db.rs}`.
- Analysis crate: `crates/party-analysis/src/{lib.rs,audio.rs}` currently opens audio by `Path` (`File::open`, `OpusFileDecoder::open`, Symphonia over `File`).
- Android SAF bridge: `SafPlugin.openDocumentFd` returns a `/proc/self/fd/<n>` path to a seekable `std::fs::File`, and `android_saf::streaming_input` already builds a reopenable `party_audio::StreamingInput` for playback.
- Collection persistence uses SQLite (`PartyDb`) and in-memory `CollectionManager`; folder DTO already has `scan_progress: Option<f32>` (currently always `None`). SAF tree tracks are currently forced to `analysis_state = "failed"` in `add_tree_folder`, `reanalyze`, and `claim_next_job`.
- Frontend Master Svelte app: `apps/master/src/routes/+page.svelte`, library helpers in `apps/master/src/lib/library.ts`, API types in `apps/master/src/lib/api.ts`, i18n in `apps/master/src/lib/i18n.ts`. The Sounds progress block is inline in Sounds; the folder manager is a modal dialog that stays open while `pickCollectionFoldersAction` awaits scan.
- Tests: Rust workspace + `party-analysis` unit tests; JS root `node --test` + workspace Vitest; `apps/master/src/lib/shared-helpers.test.ts`.
- Android host is aarch64 without stable arm64 NDK; local Kotlin compile/APK requires explicit local arm64 NDK environment (do not change pinned NDK/CI policy).

## Design

### 1. Reader-backed analysis in `party-analysis`

- Add `AnalysisSource` / `ReaderInput` abstraction in `crates/party-analysis/src/audio.rs`:
  - `enum AnalysisInput<'a> { Path(&'a Path), Reader(ReaderInput) }`
  - `struct ReaderInput { extension: Option<String>, byte_len: u64, open: Arc<dyn Fn() -> Result<Box<dyn ReadSeek + Send + Sync>, String> + Send + Sync> }` (using `party_audio::ReadSeek` or a local trait alias as appropriate).
- Add reader variants for decode paths:
  - Opus: `OpusFileDecoder::open_reader(reader, extension, Some(byte_len))`, no path metadata/duration probe requirement (use decoder total_duration or payload hint).
  - Symphonia fallback: define reader wrapper implementing `symphonia::core::io::MediaSource` (seekable, byte length) and pass to `MediaSourceStream` with extension hint; reader variants of duration header probe, packet timestamp scan and decode.
- Refactor common analysis post-decode code into an internal method taking `BoundedAudio` so `analyze_file_with_options_and_waveform` (path) and `analyze_reader_with_options_and_waveform` (reader) share DSP/models/waveform/ReccoBeats and sidecar policy. Reader variant:
  - accepts `cache_sidecar: Option<&Path>` and `force`; skips primary sidecar for SAF/reader use; uses supplied `byte_len` for `TrackAnalysisData.file_size` and sidecar validation; never writes beside any content URI.
  - keeps cancellation, progress stages and partial records.
- Add reader-vs-path parity tests using a seekable in-memory reader built from the Opus fixture and WAV fixture: same fingerprint/duration/BPM/key/waveform shape; verify cache sidecar invalidation on byte size change and cancellation.

### 2. Collection job queue and SAF analysis in `apps/master/src-tauri`

- Extend `CollectionJob` with `source: CollectionJobSource` (`Path(PathBuf)` or `Tree { tree_uri, document_id, file_name, file_size }`); keep `source_id/title/artist/...`. `claim_next_job`:
  - accept tree tracks from available tree folders;
  - for path tracks keep existing missing-file failure;
  - for tree tracks do not reject; mark analyzing and return job with tree source;
  - deserialize `LocalSource` info from track record.
- `add_tree_folder`:
  - never mark new/changed tree tracks `failed`; set `pending` and enqueue analysis jobs (`enqueue_job_locked` + DB job rows via existing batch path);
  - if a tree track is unchanged and has legacy failure error `"Audio analysis is not available for SAF folders yet."` (or failed with that reason), reset to `pending`, clear error, enqueue; genuine failures stay failed;
  - for existing tracks with content changed, reset analysis and enqueue instead of failed.
- `reanalyze`: allow tree tracks (remove `LOCATION_TREE` failure branch); invalidate/force job like path tracks.
- Hydration/healing in `configure`/`configure_with_db`/`hydrate_from_db_locked`:
  - when loading tracks, convert `analyzing` -> `pending` as today; additionally convert tree tracks with legacy SAF-unsupported error to `pending`, clear error, and enqueue missing jobs; ensure persisted DB state updated.
  - add regression tests with legacy tree track row failed with that message -> pending + queued job.
- `CollectionManager::scan_progress`:
  - add in-memory `scan_progress: HashMap<String, f32>` in `CollectionInner` (plus queued/active state persisted via folder `scan_state`).
  - populate `CollectionFolderDto.scan_progress` from map.
  - add progress callbacks to path scan and tree add: callback `FnMut(processed, total)`; update map/checkpoint and return changed for throttled snapshot publishes.
- `start_collection_analysis_lane`:
  - branch on `job.source`: path keeps existing `engine.analyze_file_with_options_and_waveform`; tree on Android builds reader input via new `android_saf::analysis_input(tree_uri, document_id, file_name, file_size)` using `open_document_fd` reopen factory and `extension` from file name; calls `engine.analyze_reader_with_options_and_waveform`.
  - On success store waveform in DB using stored file size (not `fs::metadata`) for both path and SAF; on SAF no sidecar in user folder (`write_primary_sidecar=false`, cache sidecar app-data only if DB missing).
  - On permission/missing errors from reader open: mark source/folder unavailable, emit existing SAF warning, fail track with concise error (no panic); analysis loop continues other jobs.
  - Notify `analysis_notify` after scans enqueue jobs; existing pause/cooldown/priority rules remain.
- Waveform playback:
  - `play_saf_track`: remove unconditional `mark_waveform_unavailable`; allow existing waveform loading path (DB stored waveform) to serve SAF waveform. If no stored waveform yet and analysis pending, existing UI can show loading/unavailable appropriately; plan inspect waveform request path and adjust only SAF forced-failure block.
- `android_saf.rs`:
  - Add `analysis_input(...)` returning `party_analysis::ReaderInput` (or a small type exposing `extension`, `byte_len`, `open` callback) built from `open_document_fd`; reuse message mapping for revoked/missing/unsupported errors. On non-Android no-op error.
  - Keep existing `streaming_input` playback behavior; avoid duplicating fd lifecycle logic.
  - Add unit tests for reader factory where possible (non-Android compile stub).

### 3. Background scan queue and non-blocking commands

- Add `CollectionScanQueue` in Master backend (new module or in `lib.rs`/`collection.rs`):
  - struct holds `Mutex<VecDeque<ScanRequest>>`, `Notify`, `HashSet` of queued folder keys, started flag; `ScanRequest` kinds:
    - `Path { state: AppState, path }`
    - `Tree { state: AppState, tree_uri, display_name }` (Android).
  - Worker loop spawned at setup using `tauri::async_runtime::spawn`; each request runs on a low-priority thread via `run_low_priority_task` (one at a time). After completion/failure call `publish_collection_snapshot` and `analysis_notify`.
  - Deduplicate pending requests by normalized folder key (canonical path or tree URI); if same folder already queued, skip/return current snapshot. Coalesce rescan into queued scan.
  - Cancellation/remove: track removed folder ids or a generation set; `remove_collection_folder` marks folder removed for queue and worker checks before/after scan; if removed while queued skip; if removed while running, after scan remove won't be re-added (scan task checks folder still present/cancellation flag periodically). Simplest robust: serialize queue and let remove cancel via a shared `Arc<Mutex<HashSet<String>>>` cancelled keys checked between batches; remove clears queued requests and marks canceled; worker aborts scan and cleans partial folder/tracks. Tests cover remove-while-queued/running.
- Refactor `add_folder` / `add_android_tree_folder`:
  - Split/register phase `register_path_folder_for_scan(path) -> RegisteredPath` (canonicalize/validate/name/folder id; register folder `scan_state="queued"` or `"scanning"` persisted and emit snapshot) and `scan_registered_path_folder(registered, progress_cb, cancel)` reusing current add_folder logic from walk through batches/finalize, optionally `resume` flag.
  - `add_folder` public sync wrapper retains existing tests/behavior; background worker calls scan method with progress.
  - For Android tree: register/upsert folder as queued/scanning before native `scan_tree`; background worker runs `android_saf::scan_tree` then `add_tree_folder_with_progress` (or `add_tree_folder` with callback) and publishes snapshots. On scan error mark unavailable/notice and leave folder not stuck.
  - `add_collection_folder`, `pick_collection_folders`, `rescan_collection_folder`:
    - await only native picker (desktop file dialog / Android `pick_tree`; manual path validation quick) then enqueue valid paths/tree and return `publish_collection_snapshot` immediately (includes queued folders);
    - for desktop picker: canonicalize/validate each selected path quickly, enqueue valid, collect failures/emit notice/return snapshot (same as existing semantics but no walk/probe wait).
    - for manual path: syntax/canonicalize validation; if invalid return error synchronously; valid enqueue and return snapshot.
    - Android picked tree: enqueue tree request; return snapshot with folder queued/scanning. On initial scan errors worker emits notice / marks folder unavailable; UI top bar clears.
    - rescan desktop/Android enqueues rescan request; returns promptly.
  - Startup resume: enqueue interrupted path/tree folders via queue worker (existing `resume_pending_scans` can be adapted; ensure tree folder resume on Android? existing only path; preserve path behavior; maybe reconcile tree permissions and enqueue rescan for non-idle tree folders too).
  - Keep `reanalyze_collection` sync enqueue snapshot (no blocking) and notify worker.
  - Emit throttled snapshots from scan callbacks: use existing `CollectionManager.set_scan_progress(folder_id, progress)` returning changed; publish snapshot at batch boundaries / progress delta >= 5% or ~250ms. Avoid bumping revision for progress-only updates if possible.
  - `scan_progress`: path progress `processed / total tracks` (walk phase indeterminate `None`; after walk set 0..1); tree scan indeterminate (`None`) until add_tree_folder batches progress; folder row `scan_state` queued/scanning/idle.
  - Add helper `folder_scan_state` not breaking DB rows; ensure `FolderRow.scan_state` accepts queued/scanning/idle.

### 4. Frontend UI

- API types in `apps/master/src/lib/api.ts`: `CollectionFolder.scan_state` already string; ensure `scan_progress` optional; maybe add `CollectionSnapshot` fields if needed.
- Pure helper in `apps/master/src/lib/library.ts` (or new `collection-progress.ts`) + tests:
  - `collectionActivityState(collection, powerStatus, playbackActive?)` returns:
    - `idle` when no scanning folder and pending/analyzing counts 0;
    - scanning info: scanning folder names/count, queued count, progress percent or indeterminate;
    - analysis info: analyzed/total folder counts, pending/analyzing, percent clamped;
    - paused reason (reuse normalized power state/playback status) and accessible label.
  - Unit tests in `apps/master/src/lib/shared-helpers.test.ts` or new test file.
- New `apps/master/src/lib/components/CollectionActivityBar.svelte`:
  - placed directly below persistent `<header>` inside root flex column in `+page.svelte` (visible all workspaces; ensure not inert-hidden; maybe top status role).
  - render only when activity exists; compact one-line mobile, fuller desktop; progress bar with `role="progressbar"`, `aria-valuemin/max/now` for determinate or indeterminate class; status text; optional pause reason; no buttons required (non-blocking).
  - i18n keys in `apps/master/src/lib/i18n.ts` (English source) e.g. `collection.activity.scanning`, `collection.activity.queuedFolders`, `collection.activity.analyzing`, `collection.activity.paused`, `collection.activity.scanIndeterminate`, `collection.activity.progress`.
- Remove inline Sounds progress `<section>` block at ~8584 (and duplicate derived if unused); keep card "in progress" counts and folder dialog per-folder status.
- Folder dialog & actions in `+page.svelte`:
  - `pickCollectionFoldersAction`: after `pickCollectionFolders` returns, apply snapshot, schedule refresh, **close `collectionFoldersOpen`** and reset `collectionPathOpen`/manual input (if dialog open), toast success; if no changes and picker cancelled don't close? Backend returns snapshot; determine added/queued via folders scan_state / counts or return snapshot change. Since command returns immediately with queued folder, `changed` detection works (folder count/folder states changed). Close when new/queued folder(s) added.
  - `addCollectionPathAction`: after enqueue return, apply snapshot, close path form/dialog, clear input, toast; button busy only during quick validate/enqueue, not scan.
  - `rescanCollectionFolderAction`: stays prompt; show folder busy maybe queue quickly; apply.
  - Folder list: show scan status (`Queued`, `Scanning {percent}%` or `Scanning...`) and analysis counts; disable/rename buttons appropriately (rescan can enqueue if scanning? show busy state from folder.scan_state queued/scanning or existing busy id; allow remove to cancel).
  - Ensure modal remains accessible; auto-close after add means UI unblocked. Maybe user can reopen Music folders while background runs (already).
- Host identity settings cleanup (from prior request):
  - In `+page.svelte` remove right-hand Host badge label block, make grid single column; remove unused keys `settings.host.labelLabel`, `labelHint`, `labelPlaceholder`, `labelFixedHint`, `labelTooLong` from `i18n.ts`; keep preview/save/fixed Host badges.
- Tests for helper and maybe component not required; run Svelte check.

### 5. Documentation and tests

- New `specs/028-background-local-folder-analysis/{spec.md,plan.md,tasks.md}`.
- Update `docs/users/host-guide.md`, `docs/users/faq.md`, `docs/developer/architecture.md` to remove SAF analysis/waveform limitation and describe background scan/queue/top progress; update `docs/developer/spec-kit.md` table.
- Rust tests in `collection.rs`, `lib.rs`/`android_saf.rs` non-Android stubs:
  - scan queue serialization/dedup/cancel/progress snapshots; folder registered queued before return;
  - tree track add/reanalyze enqueues pending jobs; legacy failed healing; tree claim returns tree source;
  - reader analysis parity/cancellation/cache tests in `party-analysis`;
  - waveform storing for tree job path (DB test if feasible) and permission error handling.
- JS tests: collection activity helper states/progress/pause; existing tests updated if API shape changed.
- Validation sequentially with flock/niced env: `just dev-fmt` (if needed), `just check-rust`, `just test-rust`, `just check-js`, `just test-js`, `just build-web`, `just check-web-build`, `just check-docs`, `just check-workflows`, then `just check-all && just test-all`; Android Kotlin compile with local arm64 NDK as scratch if available and preferably debug APK; final manual device verification pending user APK.
- Never touch `docs/website/`; no local paths/secrets in tracked files.

## Risks and Mitigations

- **SAF provider seek behavior**: `open_document_fd` already rejects non-seekable providers. Reader input reopens per pass; tests on device needed; errors map to existing clear SAF messages and mark unavailable.
- **Large folders / UI event storm**: single low-priority scan worker + throttled snapshots (progress delta / batch) and analysis existing 5% progress emulation; no revision bump for progress-only updates.
- **Concurrent scan/remove/rescan**: serialize via queue, cancellation set and checks between batches; tests for remove while queued/running. Commands return promptly.
- **Legacy failed SAF tracks**: heal only exact legacy unsupported message; genuine failures preserved; verify on user library via rescan/startup.
- **Android aarch64 NDK mismatch**: local Kotlin/Rust Android compile uses installed arm64 scratch NDK only for validation; repository pinned stable NDK/CI unchanged.
- **Workflow/version**: no version bump required for feature branch (next release planned separately).
