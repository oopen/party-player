# Feature Specification: Analysis Model, Terminology and Activity Controls

**Feature Branch**: `bugfix/034-analysis-model-controls` (to be created from `origin/main` after spec 032)
**Created**: 2026-12-31
**Status**: Draft
**Input**: Fossibot feedback after spec 032 build:
- Paused playback was still reported as "Paused during playback" for background analysis.
- Removing/stopping playback did not resume queued analysis.
- The manual "Reanalyze all / folder / track" buttons should not be available: a full library DJ analysis is too long.
- If background work can exist, users must be notified and be able to stop it.
- Clicking the analysis activity notification should open the Music folders modal.
- Clarify and unify simple vs complete analysis terminology and behavior.

## Terminology (authoritative)

Remove `simple analysis`, `full analysis`, `complete analysis`, `Reanalyze` and bare
`Analyzed` from user-facing UI and docs. Use:

| Concept | UI term | Meaning |
|---|---|---|
| Folder enumeration | **File scan** (`Scanning folders…`) | Discover audio files without opening them |
| Lightweight metadata | **Tag reading** (`Reading tags`, `Tags read`, `Tags pending`) | Read title/artist/album/duration/genre/year/format tags |
| Heavy analysis | **DJ analysis** | Compute BPM, beatgrid, key, energy, vocal score, loudness, waveform, transition data |
| Completed heavy analysis | **DJ-ready** | Analysis cache available for Auto-DJ/mix |
| Not heavy-analyzed | **On demand** | DJ analysis runs only when the track enters the active window |
| Active heavy work | **Analyzing…** / `DJ queued` | Only for current/queued tracks in the active DJ window |
| Heavy failure | **Analysis failed** | Retried when the track re-enters the DJ window or content changes |

UI examples:
- Activity bar: `Scanning folders… · 4 200 found`, `Reading tags · 1 498 / 12 158`,
  `Analyzing next track · 42%`.
- Folder modal: two distinct lines:
  - `1 250 tracks · 1 250 tags read · 0 tags pending`
  - `6 DJ-ready · 1 244 on demand`
- Track badges: `On demand`, `Analyzing…`, `DJ-ready`, `Analysis failed`.
- Settings sections: **Tag reading** and **DJ analysis** (no "background collection
  analysis" wording).

## User Scenarios & Testing

### User Story 1 - Automatic lightweight tag reading stays fast and never blocks playback (P1)
After adding/scanning a folder, tags are read automatically in the background by a
low-priority persistent worker pool. UI stays responsive; paused or stopped playback never
pauses or blocks tag reading; one unreadable/hanging file cannot stall the queue.

**Independent Test**: Import 12k tracks on Android SAF; tags progress steadily, UI remains
fluid, a simulated hanging probe is timed out and skipped with filename fallback, and
playback (playing or paused) has no xrun.

### User Story 2 - DJ analysis is strictly on-demand and bounded (P1)
No UI or public command can launch a full-library DJ analysis. Heavy DJ analysis runs
only for the current playback and a short lookahead of queued tracks (default 2 next
tracks), in priority order. Tracks leaving the window cancel cleanly; completed results
are cached.

**Independent Test**: Add 12k unanalyzed tracks: no DJ jobs are created. Queue one track:
current track becomes DJ-ready; next 2 queued tracks may be analyzed; queued tracks beyond
the window remain On demand. Remove a queued track before analysis finishes: it returns to
On demand. All Reanalyze controls are absent.

### User Story 3 - Paused/stopped playback never leaves analysis stuck (P1)
`PlaybackStatus.playing` means loaded/not finished, so active-playback checks must require
`playing && !paused` (plus truly transient preparing/loading/seeking/transition states).
Paused playback is not "playback active"; stopping/skipping/removing the current track or
emptying the queue clears stale states, resets cooldown and wakes analysis.

**Independent Test**: Pause playback while DJ/tag work is pending: no "Paused during
playback" banner and work continues. Remove/stop playback: pending analysis resumes
immediately. Real active playback keeps current/next DJ analysis bounded and tag reading
low priority.

### User Story 4 - Residual background jobs are visible and stoppable (P1)
Legacy/manual background DJ jobs from older builds are purged on startup/update (non-done
tracks return to On demand; DJ-ready preserved). If any background DJ job still exists,
a persistent banner/toast reports `Background DJ analysis · N tracks` with a **Stop**
button that clears the queue/cancels background lanes and leaves done analyses intact.

### User Story 5 - Clicking analysis activity opens Music folders (P2)
Clicking the activity bar (or an analysis notification entry where applicable) opens the
Music folders modal, with keyboard/accessibility support. Internal Pause/Stop controls do
not trigger modal opening.

**Independent Test**: Click/keyboard-activate `Reading tags…` or `DJ analysis…` in the
activity bar: Music folders dialog opens with focus on close button; Escape closes it.
Click Pause/Stop: action runs without opening the modal.

### User Story 6 - Clear controls for long tag reading (P2)
While Reading tags is active, the activity bar offers Pause/Resume (and Stop for the
current session); paused/stopped tag reading leaves tags pending and resumable without
affecting DJ-ready data or playback.

## Requirements

- **FR-001 Terminology**: Apply the authoritative terminology across Master/Screen UI,
  i18n, settings, folders/track badges, activity bar, docs and specs. Remove Reanalyze/
  full/complete/simple wording from user-facing surfaces.
- **FR-002 Tag reading**: Automatic after scan/import; persistent low-priority worker pool
  (4 workers), batches of 16, per-probe timeout (8–10 s) that abandons/replaces a stuck
  worker and marks filename fallback so the queue never hangs; continues while playback is
  playing or paused; resumable across restarts; no DJ analysis computation.
- **FR-003 DJ analysis window**: Only current playback + `ANALYSIS_LOOKAHEAD` (default 2)
  next queued tracks are DJ-analysis candidates, in priority order. Cancel/return to On
  demand when leaving the window before completion; cache done; retry failed when
  re-entering window or after content change. Bounded CPU; current/next allowed while
  actively playing.
- **FR-004 No manual bulk DJ analysis**: Remove `Reanalyze all`, per-folder and per-track
  reanalyze UI actions, and remove the public Tauri/API `reanalyze_collection` entry point.
  Backend internal APIs may remain only if needed for tests/migrations without user
  exposure.
- **FR-005 Legacy cleanup + Stop**: On startup/config hydration delete residual collection
  analysis jobs and reset pending/analyzing/failed to `unanalyzed` (preserve done). If any
  background DJ job exists at runtime, show persistent `Background DJ analysis · N tracks`
  banner with Stop; Stop cancels lanes/queue and resets non-done tracks; no effect on
  playback or DJ-ready tracks.
- **FR-006 Playback state correctness**: Backend `playback_is_active` and frontend
  `collectionPlaybackActive` use `playing && !paused` for active playback; paused playback
  is not active and must never show `Paused during playback`. `get_power_status` reports
  the battery/tag-reading policy only (playback never pauses tag reading or on-demand DJ
  analysis). Skip/remove/stop/queue-empty clears transient states, notifies the analysis
  loop and clears background cooldown to resume immediately.
- **FR-007 Activity bar interaction**: Activity bar is an accessible button/region that
  opens Music folders modal on click/Enter/Space with focus restoration; Pause/Resume/Stop
  controls inside stop propagation; analysis notification center entries (if any) route
  to the same action.
- **FR-008 Settings/status cleanup**: Replace obsolete background collection analysis
  settings/copy with clear **Tag reading** and **DJ analysis** sections. Pause-on-battery
  policy applies to tag reading only; on-demand current/next DJ analysis is not paused by
  paused playback and uses bounded priority. No library-wide analysis percentage or
  misleading `N tracks queued for analysis` from manual jobs.
- **FR-009 Performance**: Preserve spec 032 lightweight `collection-progress` summaries
  and `collection-metadata` deltas, revision guards, separated frontend progress state,
  deferred merge and 60 s safety snapshot. Metadata worker never spawns a thread per file.
- **FR-010 Tests/validation**: Rust/JS tests cover terminology helpers/states, worker
  pool/timeout/generation, DJ window/cancel/cache/retry, purge/Stop, active playback
  predicate paused/stopped/playing, resume notification/cooldown, and modal-open action.
  Sequential `just check-all`/`just test-all`, docs checks, signed APK and Fossibot
  validation (fluidity, tag throughput, pause/stop resume, no forced Reanalyze, banner
  click, no xrun).

## Constraints

- Master remains sole authority; no guest protocol/API changes; strict CSP; no new
  dependencies; no `unsafe`; no `docs/website/` changes; no tag/release without explicit
  request.
- Preserve spec 031/032 behavior and settings compatibility via serde defaults.
- Historical merged specs are not rewritten; this spec supersedes manual Reanalyze opt-in
  from spec 030 and terminology from earlier specs.

## Success Criteria

- SC-001: Tag reading completes on 12k-track Fossibot library materially faster than
  thread-per-file build, with no UI stalls >150 ms during navigation and no xrun.
- SC-002: No user action can launch full-library DJ analysis; no persisted job explosion
  from import/reimport; any residual background job is visible and stoppable.
- SC-003: Pausing playback never shows paused-during-playback analysis, and stopping or
  removing playback resumes/clears pending analysis immediately.
- SC-004: Clicking analysis activity opens Music folders; internal controls do not.
- SC-005: UI consistently uses File scan / Tag reading / DJ analysis / DJ-ready / On
  demand; all local checks/tests green and device validation recorded.
