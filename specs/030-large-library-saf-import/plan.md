# Implementation Plan: Large Library SAF Import and On-Demand DJ Analysis

**Spec**: [spec.md](spec.md)

## Technical Context

- Android logcat confirmed `SAF procfs descriptor open failed: Permission denied (os error 13)` from `File::open("/proc/self/fd/<n>")`; every analysis attempt failed.
- SAF scan is capped at `MAX_SCAN_ENTRIES = 10_000` in `SafPlugin.kt`/`android_saf.rs` and probes every audio file via `open_document_fd` before importing; large SD folders appeared stuck at 0.
- Imports currently enqueue full collection analysis jobs for every track, leaving 10 000+ queued analyses.
- Foreground analysis lanes already analyze current/next/queued local tracks from the party snapshot; background collection jobs are not needed for the on-demand model.
- Workspace forbids `unsafe`; official `tauri-plugin-fs 2.8.0` Android plugin uses `detachFd` + `File::from_raw_fd` internally, offering a safe Rust API (`FsExt::fs().open`).

## Design

### 1. SAF descriptor fix
- Add `tauri-plugin-fs = "2.8.0"` workspace dependency and register `tauri_plugin_fs::init()`.
- Kotlin `SafPlugin`: replace descriptor map/open/release with `resolveDocument` returning the validated document URI for `treeUri` + `documentId`.
- Rust `android_saf`: store global `AppHandle`; `open_document_fd` resolves URI via plugin then opens with `FsExt::fs().open(FilePath::Url(uri), read-only OpenOptions)`; keep seek check/error mapping. `analysis_input`/`streaming_input` reuse it.

### 2. Streaming SAF scan
- Kotlin: remove `MAX_SCAN_ENTRIES` cap; keep batch/depth limits.
- Rust `scan_tree_streaming(tree_uri, cancel, on_batch)`: iterate plugin batches, convert to `TreeDocumentEntry` with no metadata probe, honor cancellation, no batch/entry cap.
- Scan branch in `lib.rs`: accumulate entries while reporting `set_scan_found` + throttled snapshots, then import with `add_tree_folder` (already chunks DB writes) and clear discovery count.

### 3. Collection state and on-demand analysis
- New `"unanalyzed"` state for imported/non-analyzed tracks; no `analysis_jobs` rows on import/scan.
- `add_folder_with_progress` / `add_tree_folder`: new tracks `unanalyzed`; content change clears analysis and sets `unanalyzed`; preserve done analyses and probed metadata on unchanged rescan; SAF new tracks mark `metadata_probed=false`.
- Hydration/configure migration: delete collection analysis jobs; reset pending/analyzing/failed to `unanalyzed`; one-time meta flag resets `metadata_probed=false` for non-done tree tracks; preserve done. `clear_cache analyses` similarly resets without enqueue.
- Foreground lane: `promote_job_to_foreground` sets analyzing; `finish_job` sets done/failed; cancel resets to `unanalyzed`; success/failure updates collection; `analysis_done` skip prevents re-analysis after restart; prune local error/retry entries when keys leave candidates so re-queueing retries.
- Manual `reanalyze` remains explicit and enqueues `ManualReanalysis` jobs.

### 4. Lightweight metadata worker
- Collection fields `metadata_inflight`, methods `claim_metadata_batch`, `apply_metadata_update`, `release_metadata_inflight`; `probe_metadata_for_source` opens path/tree file and parses lofty tags/duration only.
- DB `update_track_metadata_batch` transaction updates track rows + FTS.
- `metadata_loop` in `lib.rs`: bounded concurrency 4, wake on `metadata_notify`, throttled snapshots (~1.5 s) plus final emit, persisted `metadata_probed` avoids re-probe after restart.

### 5. Snapshot/UI contract
- DTO additions: folder `scan_discovered_count`, `unanalyzed_count`, `metadata_probed_count`, `metadata_pending_count`; track `metadata_probed`; snapshot `unanalyzed_count`, `metadata_probed_count`, `metadata_pending_count`.
- Master UI: `unanalyzed` state, storage labels Internal storage / SD card from tree URI, discovered count while scanning, metadata progress phase in activity bar, on-demand badges/hints.
- Activity phase priority scanning -> metadata -> analyzing; unanalyzed-only library is idle.

### 6. Validation
- Rust tests for migration/no auto jobs/>10k import/metadata/foreground transitions; JS helper/UI tests.
- `just dev-fmt`, `check-all`, `test-all`, `build-web`, `check-web-build`, Android Kotlin/Rust build and debug APK.
- Docs/spec-kit updates; no `docs/website/`.
