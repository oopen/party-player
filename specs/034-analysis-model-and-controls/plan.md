# Implementation Plan: Analysis Model, Terminology and Activity Controls

**Spec**: [spec.md](spec.md)
**Related**: [spec 033](../033-metadata-throughput/spec.md) (worker pool throughput), spec 032 (lightweight collection events), spec 030 (on-demand migration).

## Workspace Context (before compaction)

- `origin/main` is at `7f4422f` (spec 032 merged; tag `v0.2.2` remains older).
- Local branch `sync/main-into-develop-032` has uncommitted draft changes:
  - `apps/master/src-tauri/src/lib.rs`: persistent 4-worker metadata pool, batch 16 (spec 033 draft).
  - `apps/master/src/routes/+page.svelte`: draft removal of Reanalyze all/folder/track UI.
  - `specs/033-metadata-throughput/` draft and `docs/developer/spec-kit.md` index update.
- Create a clean `bugfix/034-analysis-model-controls` branch from `origin/main` when
  resuming, carrying/reorganizing the spec 033 draft changes into the implementation.

## Technical Context

- Backend Master `apps/master/src-tauri/src/lib.rs`:
  - `playback_is_active()` uses `PlaybackStatus.playing || ...`; `playing` is true for a
    loaded track even when paused. `get_power_status` and `analysis_loop` inherit this.
  - `analysis_candidate_order()` currently includes all current/pending proposals.
  - `analysis_loop()` pauses background lanes during playback/foreground/power and uses
    750 ms cooldown; `CollectionManager::claim_next_job`/manual reanalyze jobs power full
    background analysis.
  - `CollectionActivityBar` is read-only UI; activity state derived from collection events.
- Backend `apps/master/src-tauri/src/collection.rs` / `db.rs`: collection analysis job
  queue, `unanalyzed` state, foreground lifecycle, migration reset helper.
- Frontend `apps/master/src/routes/+page.svelte`, `lib/library.ts`, `lib/api.ts`, i18n:
  collection activity derived with frontend `collectionPlaybackActive`; manual reanalyze
  actions/buttons; activity bar at top; Music folders modal `openCollectionFoldersDialog`.
- Spec 033 draft metadata pool: 4 persistent low-priority std threads with std mpsc +
  Tokio oneshot replies, batch 16; add per-probe timeout/replacement and fallback update.

## Design

### 1. Terminology and UI copy (FR-001, FR-008)
- Update i18n/raw strings and docs: `File scan`/`Scanning folders`, `Tag reading`/`Reading
  tags`/`Tags read`/`Tags pending`, `DJ analysis`, `DJ-ready`, `On demand`, `Analyzing…`,
  `Analysis failed`.
- Folder modal shows separate lines for tags and DJ status; activity bar shows phase
  labels; settings sections renamed with clear copy; remove obsolete background analysis
  policy description and library-wide percentages/counts from manual jobs.
- Update host-guide, architecture, testing docs, spec-kit index; new spec 034 is
  authoritative for terminology and supersedes manual Reanalyze opt-in.

### 2. Playback active correctness and resume (FR-006)
- Backend: extract pure helper evaluating active playback from `PlaybackStatus` + loading/
  seeking/transition state: false when `paused` is true; true only when `!paused` and
  (`playing` or `preparing`/loading/seeking/transition active). Use in `playback_is_active`;
  `get_power_status` now reports only the battery/tag-reading policy so active playback
  never marks tag reading as paused.
- Frontend `collectionPlaybackActive`: `(playback.playing && !playback.paused) ||
  playback.preparing` plus transient audioBusy/awaitingAudio only while loading, never
  paused loaded state.
- On skip/remove/stop/queue-empty paths: clear loading/seek/transition states, reset
  `monitor.background_cooldown_until`, call `state.analysis_notify.notify_one()` so pending
  tag/DJ work resumes immediately. Ensure `analysis_loop` recomputes active state and
  never keeps `Paused during playback` when paused/stopped.
- Unit tests for active predicate paused/playing/stopped/seek/loading and power reason.

### 3. On-demand DJ analysis window (FR-003)
- Add `ANALYSIS_LOOKAHEAD = 2` (current + 2 next pending proposals). Build analysis
  candidate order using current first, then the first 2 pending proposals in queue order
  across active round/next rounds; do not enqueue/analyze the rest.
- Foreground/on-demand lane analyzes only window candidates; when a track leaves the
  window before completion, cancel lane and `reset_cancelled_foreground` -> `unanalyzed`
  (On demand); completed DJ-ready cached and skipped; failed retried only when it re-enters
  window or content changes. Status `DJ-ready`/`On demand`/`Analyzing…`/`Failed` mapped in
  collection deltas/summary.
- No background full collection analysis jobs created by imports/rescans or manual UI.
- Current/next DJ analysis runs even during active playback with bounded lane; paused
  playback never pauses it; tag workers stay low priority.

### 4. Remove manual bulk DJ analysis and residual safeguards (FR-004, FR-005)
- Remove UI buttons/actions/state/functions for Reanalyze all/folder/track (draft already
  in +page.svelte) and remove `reanalyzeCollection` from Master API client/imports; remove
  `reanalyze_collection` from Tauri invoke handler (keep internal `CollectionManager`
  reanalyze only if tests/migrations need it, gated/internal, with no public command).
- Startup/hydration: ensure residual collection analysis jobs are deleted and non-done
  pending/analyzing/failed tracks reset to `unanalyzed` on every load/migration as needed
  (preserve done). Verify existing `reset_collection_analysis_to_on_demand` behavior and
  add regression test.
- Residual runtime background job safeguard: if any collection background job exists
  (priority BackgroundDiscovery/ManualReanalysis), emit/persist a collection/activity
  notification `Background DJ analysis · N tracks` with Stop action; Stop cancels queued
  jobs and background lanes, resets non-done tracks to `unanalyzed`, preserves done and
  playback; notify UI. In normal new builds no such jobs exist; banner only appears for
  legacy/residual state.

### 5. Activity bar controls and modal click (FR-007)
- `CollectionActivityBar` accepts callbacks: `onopen` (open Music folders modal), optional
  Pause/Resume and Stop handlers for tag reading/residual background jobs.
- Main activity content wrapped in accessible `<button type="button">` with aria-label to
  open Music folders, title `Open music folders`, hover/focus styles; Pause/Resume/Stop
  buttons outside the main button (or stopPropagation) so they never open the modal.
- `+page.svelte` passes `onopen={() => openCollectionFoldersDialog()}`; ensure modal opens
  over current workspace and focuses close control; Escape behavior unchanged.
- Add tag reading Pause/Resume (session-local; Stop leaves pending tags; no effect on
  DJ-ready/playback) wired to metadata loop pause flag/notify; optional Stop for residual
  background jobs. If notification center gets analysis entries, click routes to same
  open action.

### 6. Tag reading throughput and timeout (FR-002, FR-009)
- Persistent pool of 4 named low-priority worker threads (std mpsc jobs with Tokio oneshot
  replies); no per-file thread creation and no shared Tokio blocking pool priority
  poisoning.
- Batch 16; apply metadata batch as spec 032 (DB outside collection lock, stale-claim
  guard, likes/waveform overlay); delta + summary progress throttled; final snapshot.
- Per-probe timeout 8–10 s: on timeout send fallback `MetadataUpdate::default()` (marks
  filename fallback/probed), release/replace stuck worker slot, continue; prevent loop on
  one pathological file. No artificial per-batch sleep.
- Respect pause flag for tag reading and battery policy (if retained as tag-reading
  policy), but never pause for paused playback. Keep metadata claim/apply tests; add test
  for fallback/probed-on-timeout if extracted logic allows.

## Validation

- Rust tests: playback active predicate; DJ lookahead window/cancel/cache/retry; purge
  legacy jobs preserves done; Stop clears queue/resets; metadata pool/batch/timeout logic;
  no public reanalyze command assertion (API/i18n tests).
- JS tests: active playback predicate; terminology strings/helpers; activity bar open
  callback/control isolation (component or helper test); summary/delta tests remain green.
- Sequential local validation with `nice -n 19` + shared lock:
  `just dev-fmt`, `just check-all`, `just test-all`, `just check-docs`.
- Build signed APK via GitHub Release matrix, install on Fossibot, capture logcat/gfxinfo:
  compare to baseline (38.55% janky, 3 stalls 32–36 frames, WebView 4 GB RSS); verify tag
  throughput, fluid navigation, paused/stopped resume, no Reanalyze controls, activity
  click opens folders modal, no xrun.

## Risks

- Removal of public reanalyze command may require test adaptation; keep internal test-only
  helper if needed.
- Stop/cancel background lane cooperative cancellation must not corrupt DB or done cache;
  verify requeue/reset paths.
- Tag worker timeout abandonment leaves one blocked OS thread at worst; cap replacements
  and mark fallback so queue cannot stall.
- Settings migration copy: keep persisted `pause_analysis_on_battery` compatibility while
  repurposing UI semantics to tag reading; document migration.
