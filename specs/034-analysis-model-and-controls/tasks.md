# Tasks: Analysis Model, Terminology and Activity Controls

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md) | **Status**: In progress (implementation complete; validation pending)

## Phase 1 - Branch/spec prep and terminology
- [x] T001 Create `bugfix/034-analysis-model-controls` from `origin/main` and carry spec 033 worker-pool/UI draft changes cleanly.
- [x] T002 Update UI copy/i18n/docs to File scan / Tag reading / DJ analysis / DJ-ready / On demand; separate folder modal tag vs DJ lines; settings sections cleanup.

## Phase 2 - Playback correctness and resume
- [x] T003 Extract/test active-playback predicate with `playing && !paused`; use in backend `playback_is_active` and frontend `collectionPlaybackActive`; paused playback never pauses tag reading or on-demand DJ analysis (`get_power_status` now reports battery policy only).
- [x] T004 Clear cooldown and notify analysis on skip/remove/stop/queue-empty; ensure pending analysis resumes immediately and add tests.

## Phase 3 - On-demand bounded DJ analysis and no manual bulk
- [x] T005 Bound DJ candidate window to current + 2 next queued tracks; cancel/leave-window -> On demand; cache DJ-ready; retry failed on re-entry; tests.
- [x] T006 Remove Reanalyze all/folder/track UI/API command exposure; update docs; ensure no public way to launch full DJ analysis.
- [x] T007 Purge residual collection analysis jobs on startup/hydration preserving done; add regression test. Add residual background DJ banner + Stop action cancelling queue/lanes and resetting non-done tracks.

## Phase 4 - Activity bar interaction and tag reading controls
- [x] T008 Make activity bar open Music folders modal with accessible button; isolate Pause/Resume/Stop controls from modal click; notification-center entries do not currently exist for analysis (activity bar is the notification surface).
- [x] T009 Add Tag reading Pause/Resume/Stop session controls and wire to metadata loop/notify; preserve pending tags and DJ-ready/playback.
- [x] T010 Finish persistent 4-worker metadata pool/batch 16 with per-probe timeout, fallback filename, worker replacement; update architecture/host-guide/testing docs.

## Phase 5 - Validation
- [x] T011 Run sequential `just check-all`/`just test-all`/`just check-docs` with `nice -n 19` + flock; fix regressions.
- [ ] T012 Build signed APK via Release matrix, install on Fossibot, collect logcat/gfxinfo/top, verify tag throughput, paused/stopped resume, no Reanalyze controls, activity click opens Music folders, UI fluidity and no xrun; add convergence notes.

Validation progress (2026-12-31, signed arm64 APK `g0fd4ba2`):
- Verified: 12 158 tags read after rescan (10 908 SD + 1 250 internal); no Reanalyze
  controls; activity bar click opens Music folders during scan; Support shows GitHub
  Sponsors; no ANR, crash or skipped frames in logcat/top during rescans (app ~409 MB
  PSS). Remaining: Pause/Resume/Stop tag-reading session test with pending metadata and
  playback xrun check.
