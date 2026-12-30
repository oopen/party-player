# Feature Specification: Large Library SAF Import and On-Demand DJ Analysis

**Feature Branch**: `feature/029-master-guest-ux-artists` (spec 030 stacked bugfix/feature)

**Created**: 2026-12-30

**Status**: In progress

## User Scenarios & Testing

### User Story 1 - Import huge SAF folders reliably (P1)

The host adds a very large Android SAF folder (10 000+ tracks on an SD card). The folder is enumerated without a hard 10 000-track cap and without opening every audio file during scan. Tracks appear promptly with filename fallback metadata, progress shows discovered count, and the folder remains usable while work continues.

**Independent Test**: Import a simulated or real SAF folder of > 10 000 entries; all tracks are imported, scan finishes, progress is visible, and no audio file is opened during enumeration.

### User Story 2 - SAF audio files open on Android (P1)

On Android, analysis/playback/tag reading opens SAF document descriptors through the official `tauri-plugin-fs` bridge instead of `/proc/self/fd`, which Android denies with `Permission denied`.

**Independent Test**: On a device, open a SAF track; no `SAF procfs descriptor open failed` log and analysis/tag probing succeeds for supported files.

### User Story 3 - On-demand DJ analysis (P1)

Importing a library never automatically queues full DJ analysis (BPM, ML models, full waveform). Heavy analysis runs only when a track enters the active playback queue/current playback. Tracks removed from the queue before analysis starts are not analyzed; completed analysis is cached; manual "Reanalyze" remains explicit opt-in.

**Independent Test**: Import > 10 000 tracks: all are `unanalyzed`, no analysis jobs/CPU work is queued, top bar shows metadata progress only. Queue a track: exactly that track is analyzed and becomes `done`; remove another queued track before start: it stays `unanalyzed`.

### User Story 4 - Lightweight metadata refresh (P2)

Imported SAF tracks receive title/artist/album/duration tags in the background with bounded concurrency, progress in the UI, persisted `metadata_probed`, and no ML analysis.

**Independent Test**: Import tracks with filename fallback; background metadata worker fills tags/duration and marks them probed; restart does not re-probe completed tracks.

### User Story 5 - Migrate existing broken SAF libraries (P1)

Existing pending/analyzing/failed tracks from older/library-wide analysis are migrated to `unanalyzed` without automatic jobs; a one-time migration re-probes SAF metadata and clears obsolete errors; already `done` analyses are preserved.

**Independent Test**: Open a database with pending/failed SAF tracks and analysis jobs: all non-done tracks become `unanalyzed`, jobs are deleted, done tracks remain done, and metadata is marked for refresh once.

## Requirements

- **FR-001**: Android SAF document opening uses `tauri-plugin-fs` (`detachFd` inside the official plugin) via a resolved document URI returned by `SafPlugin`; no `/proc/self/fd` open and no `unsafe` in our crates.
- **FR-002**: SAF scan enumerates batches without opening/probing files, with no 10 000-entry limit; cancellation is honored between batches; UI exposes discovered count; no silent truncation.
- **FR-003**: Import creates tracks in `analysis_state = "unanalyzed"` with no analysis jobs; content changes reset analysis to `unanalyzed`; scan resets legacy pending/analyzing/failed tracks to `unanalyzed`; imports do not automatically queue heavy analysis.
- **FR-004**: Foreground heavy analysis runs for tracks in current playback or pending queue (existing candidate order) and calls collection finish/fail; done tracks are not re-analyzed; failed tracks can retry after leaving/re-entering the queue; removed queued tracks cancel cleanly and return to `unanalyzed` if not finished.
- **FR-005**: Background metadata worker probes tags/duration only (lofty) with bounded concurrency, marks `metadata_probed`, updates DB/FTS, and exposes progress counts; one-time migration re-probes existing non-done SAF tree tracks.
- **FR-006**: Collection snapshots expose `unanalyzed_count`, metadata counts, folder `scan_discovered_count`, and track `metadata_probed`; Master UI shows storage medium labels (Internal storage / SD card), discovered count, metadata progress, and on-demand state without confusing automatic pending queue counts.
- **FR-007**: Activity bar phases: scanning -> metadata -> analyzing (only actual analysis jobs/foreground), idle when only `unanalyzed` tracks remain; manual `reanalyze` stays explicit opt-in.
- **FR-008**: `clear_cache` analyses resets tracks to `unanalyzed` without enqueuing automatic jobs.
- **FR-009**: Tests cover migration, no automatic jobs, >10 000 track import, metadata updates, foreground transitions, UI helpers/activity states; docs/spec-kit updated and validation through `just`.

## Decisions

- Heavy analysis remains the existing foreground analysis lane for queue candidates; no new ML pipeline.
- Metadata is lightweight and automatically progressed for imported tracks; heavy analysis is strictly on-demand.
- Keep official Tauri FS plugin dependency pinned at stable `2.8.0` (already in lockfile transitively).
