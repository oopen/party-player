# Feature Specification: Collection Metadata Performance and Responsive UI

**Feature Branch**: `bugfix/032-collection-metadata-performance`
**Created**: 2026-12-31
**Status**: Implemented (device validation pending)
**Input**: Fossibot logcat/gfxinfo after 0.2.2: 38.55% janky frames, 3 Choreographer stalls of 32–36 frames (~530–600 ms) during background tag reading, app CPU 64–244%, WebView CPU up to 394%, WebView RSS 3.7–4.2 GB, device memory nearly full. Metadata and on-demand analysis both work; playback has no xrun.

## User Scenarios & Testing

### User Story 1 - Stay responsive while tags are read (P1)
As a host importing 12k tracks, I want screen switches and taps to stay responsive while tags are read in the background.

**Independent Test**: On a 12k-track library during active metadata reading, switch Search/Sounds/History/Room/Settings repeatedly: no 500 ms–1 s stall, no main-thread skipped-frame burst, and the tag progress bar updates. Playback continues without xrun.

### User Story 2 - Progress without full collection floods (P1)
The UI needs live counts/folder progress but not a full 12k-track snapshot every 1.5 s.

**Independent Test**: While metadata is reading, Rust emits lightweight collection summary events and small changed-track deltas; full snapshots are limited to structural changes/start/final completion. Event payloads stay small and WebView RSS does not balloon.

### User Story 3 - Efficient background metadata worker (P1)
Tag probing should use low-priority bounded work, batched DB/FTS writes, and avoid holding collection locks during disk/SQLite I/O.

**Independent Test**: Probe 12k tracks with one Android SAF worker; metadata updates are applied in batches with one DB transaction per batch; no collection lock is held across SQLite writes; claims/updates avoid per-track linear scans.

## Requirements

- **FR-001**: Add lightweight `party://collection-progress` event (`CollectionSummaryDto`: folders, counts, revision; no tracks) emitted throttled during scan/metadata/analysis foreground progress; frontend updates only counts/folders and preserves the existing `tracks` array reference so heavy derived state is not invalidated.
- **FR-002**: Add delta `party://collection-metadata` event with only changed `CollectionTrackDto` rows; frontend merges deltas without a full snapshot recompute, updates only visible Sounds page immediately and defers/lazily flushes full `collection.tracks` merges; no repeated server refresh on metadata revisions.
- **FR-003**: Metadata worker uses batch claims (cursor/queue), applies metadata in memory in batches, persists one `update_track_metadata_batch` transaction per batch outside the collection lock, bumps revision once, lowers worker thread priority, uses concurrency 1 on Android SAF (2 desktop), and emits full collection snapshot only on final completion (plus structural changes).
- **FR-004**: Scan progress during import emits lightweight progress instead of full snapshots; monitor polling skips while metadata pending, uses revision tracking, and avoids periodic deep comparison/cloning of 12k snapshots.
- **FR-005**: Changed-track metadata sync to `PartyService` runs only for changed rows; full-snapshot sync remains only for structural snapshots.
- **FR-006**: Frontend never triggers `scheduleCollectionRefresh` on metadata progress/delta; Sounds page rows update via deltas and full snapshot refresh happens at most on structural/final completion.
- **FR-007**: Tests cover batched metadata apply/persist, cursor claims, progress/delta merge helpers, and preserve existing on-demand analysis and playback behavior; full `just check-all`/`just test-all` pass.

## Constraints

- Master remains authority; no guest protocol changes; strict CSP; no new dependencies; no `unsafe`.
- Keep on-demand heavy analysis and tag reading functional; audio thread untouched.
- Do not modify `docs/website/`.

## Success Criteria

- SC-001: While metadata reads on 12k tracks, no full snapshot is emitted per ~1.5 s tick; progress/delta payloads are small; screen switches avoid 500 ms–1 s frame stalls.
- SC-002: WebView RSS/CPU and app CPU drop materially versus the captured baseline; playback has no xrun.
- SC-003: All Rust/JS tests and docs checks pass; APK rebuild ready for Fossibot validation.
