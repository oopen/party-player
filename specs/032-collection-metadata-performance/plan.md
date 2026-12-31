# Implementation Plan: Collection Metadata Performance and Responsive UI

**Spec**: [spec.md](spec.md) | **Branch**: `bugfix/032-collection-metadata-performance`

## Constitution Check

- Master sole authority: event additions are Master-local UI synchronization only; guest APIs untouched.
- No new dependencies, no `unsafe`, strict CSP; local-first data unchanged.
- Spec Kit artifacts live under `specs/032-collection-metadata-performance/`.

## Technical Context (measured baseline)

- Fossibot F102, Android 13, app 0.2.2: 38.55% janky frames; 90th percentile 150 ms; 3 skipped-frame bursts 32–36 frames; app CPU 64–244%; WebView CPU up to 394%; WebView RSS 3.7–4.2 GB.
- `metadata_loop` builds/emits full `CollectionSnapshotDto` every ~1.5 s; `monitor_loop` rebuilds/compares/clones full snapshot every 4 s; `publish_collection_snapshot` runs `sync_collection_track_metadata` over all 12k tracks.
- Metadata probes use 4 `spawn_blocking` tasks at normal priority; `apply_metadata_update` holds collection lock across per-track SQLite transaction/FTS update; `claim_metadata_batch`/`apply_metadata_update` perform linear scans.
- Frontend replaces `collection.tracks` and recomputes tag options/sorts over 12k tracks and can trigger Sounds server refresh on each metadata revision.

## Design

### Backend DTO/events
- `CollectionSummaryDto { revision, folders, pending_count, analyzing_count, unanalyzed_count, metadata_probed_count, metadata_pending_count }` (no tracks).
- `CollectionMetadataDeltaDto { revision, tracks: Vec<CollectionTrackDto> }`.
- `CollectionManager::summary()` computes counts/folders without cloning tracks; `track_dtos_for_ids(ids)` converts only changed rows.
- `publish_collection_summary()` emits `party://collection-progress`; `publish_collection_metadata_delta(ids)` emits `party://collection-metadata`.
- Keep `party://collection` full snapshot only for structural changes/startup/final metadata completion and explicit collection commands.

### Backend metadata pipeline
- Add `metadata_cursor` to `CollectionInner`; claim batch scans from cursor with wrap to avoid repeated prefix scans.
- Add `apply_metadata_batch(updates) -> updated source IDs`: mutate matching tracks in one lock pass, collect `TrackRow`s, release lock, one `update_track_metadata_batch` transaction (or legacy persist), bump revision once.
- `metadata_loop`: batch size 8; concurrency 1 Android / 2 desktop; lower worker thread priority inside probe task; apply batch; sync only changed tracks to PartyService; publish summary throttled (~300 ms) and delta; final full snapshot once when queue drains.
- Scan progress (`Path`/`Tree`) uses summary event instead of full snapshot; scan completion keeps full snapshot.
- Monitor loop: skip while metadata pending; track last emitted revision; reduce collection scan frequency; no metadata-triggered full snapshot deep compare.
- `sync_collection_track_metadata` split into changed-track sync for deltas and full sync only for structural snapshots.

### Frontend
- API types/events: `CollectionSummary`, `CollectionMetadataDelta`; `onCollectionProgress`, `onCollectionMetadata` subscriptions + normalization.
- `collectionSummary` state/merge helper updates counts/folders on `collection` without replacing `collection.tracks`; no Sounds refresh triggered.
- Delta application: update visible `collectionPageItems` immediately; queue changed tracks in pending map; flush full `collection.tracks` merge only when Sounds active (throttled coalesced) or when opening Sounds/final snapshot; pure merge helper in `library.ts` with tests.
- Avoid recomputing heavy filter options during progress ticks; `applyCollectionSnapshot` remains full/authoritative.

## Validation

- Rust tests: cursor batch claims, batched apply + persisted metadata counts, summary/delta DTOs, no lock-held DB assumptions.
- JS tests: summary shallow merge preserves tracks reference; delta merge dedupes/updates tracks; existing collection activity tests.
- Sequential low-priority `just check-all`/`just test-all`; docs checks; rebuild APK via GitHub Release matrix for device validation/logcat comparison.

## Risks

- Delta event ordering vs final full snapshot: revision checks and final snapshot authoritative; pending delta map cleared on full snapshot.
- Sounds filter options remain based on `collection.tracks`; deltas flush coalesced (~750 ms) while Sounds open and final snapshot catches up.
- Legacy `configure` without DB path must still persist metadata batch; handle with lock reacquisition on non-DB path only.
