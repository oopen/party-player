# Decision Note: Ignore Rescan While a Folder Scan Is Already Active

**Date**: 2026-12-31
**Status**: Validated on device (2026-12-31, signed arm64 APK `g0fd4ba2`)

## Context

On Fossibot, the SD-card folder became stuck displaying `Queued` with
`1 folder queued` and no active scan after tapping Rescan while the previous import was
still finishing. `rescan_collection_folder` called `register_tree_folder`, which rewrote
the folder's in-memory `scan_state` to `queued`; `enqueue_collection_scan` then rejected
the duplicate because the folder was still in `queued_keys`/`running`. Once the previous
import completed, the queue removed its key but the folder stayed `queued` with no pending
request, so restarting the app was required to resume it.

## Decision

Before registering a rescan, check whether the folder is already present in
`collection_scan_queue` (`queued_keys` or `running`). If so, return the current snapshot
without mutating the folder state or enqueueing a duplicate. This preserves the active
scan/import and prevents an orphaned `queued` state.

## Validation

- Unit test for queue activity detection.
- Bounded sequential `just check-all` / `just test-all`.
- Signed Android APK and Fossibot test: rescan SD folder, tap Rescan again during scan and
  during the post-scan import phase; folder must not remain orphaned queued.
- 2026-12-31 validation on Fossibot (build `g0fd4ba2`, 10 908 SD tracks): tapped Rescan
  during the post-scan import phase while the folder showed `idle` with the Rescan icon
  active and the `party-collection` import thread at ~100 % CPU. After the import
  finished the folder stayed `idle` with 10 908 tracks, no `Queued` badge, no orphaned
  request, and Rescan available again; 2 folders / 12 158 local tracks total, no
  ANR/skipped frames/crash in logcat.
