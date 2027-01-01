# Decision Note: Restore Persisted Local DJ Analysis for Up Next

**Date**: 2027-01-01
**Status**: Validated locally (check-all + test-all green); device validation pending release

## Context

Spec 034 moved heavy DJ analysis to a bounded on-demand window (current playback + next
two queued tracks). Local collection tracks analyzed in a previous app session are stored
as a `done` row in the collection index/database (with the full `TrackAnalysisData` in
SQLite or the app-owned local sidecar), but the in-memory `analysis_records` map starts
empty after every restart.

`preload_cached_analyses()` only handled cached provider audio and explicitly skipped
`provider == "local"`. Meanwhile the on-demand loop considered a local track already done
based solely on `collection.analysis_done()`, so it skipped the track forever. As a result,
after a restart/update, local tracks in Up next stayed stuck on `Waiting for audio` /
`DJ queued` and never became `DJ-ready`; Auto-DJ also lost their persisted features.
The Up-next insights also reported local SAF tree tracks as missing audio because
`cached_audio_path()` only accepts filesystem paths.

## Decision

- Add `CollectionManager::analysis_record(source_id)` to reload the full persisted
  `TrackAnalysisData` for a completed local track from SQLite (validated against the
  current file size/models version) or its app-owned analysis sidecar.
- Extend `try_preload_cached_analysis()` to rehydrate such local records into
  `analysis_records`, clear stale errors/retries, and re-apply their DJ features to the
  party scheduler when the track is inside the bounded current/next window.
- Treat a local track as analytically ready only when both the collection row is `done`
  and its full record is present in memory. If the collection says `done` but the record
  cannot be loaded, the on-demand window re-analyzes it instead of skipping it forever.
- Report available local SAF tree tracks as `cached` in track insights so Up next does not
  display `Waiting for audio` while the local file is actually available.

## Validation

- Collection unit test asserting a done local DB row reloads its full record
  after reopening, while non-done rows do not.
- Master test simulating an app restart with a persisted local index + sidecar and a queued
  Up-next track: before preload the insight is pending; after preload it is DJ-ready with
  BPM, cached state, scheduler features and in-memory record restored.
- Sequential `just check-all`, `just test-all`, `just check-docs`.
