# Tasks: Post-Release 0.2.2 UX Correctness Fixes

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md) | **Status**: Implemented

## Phase 1 - Dialog stacking and focus (FR-001)

- [x] T001 Add `layerClass` to `packages/ui/src/lib/components/Dialog.svelte` and set ConfirmDialog overlays to `z-[78]` in both Master and shared wrappers (`apps/master/src/lib/components/ConfirmDialog.svelte`, `packages/ui/src/lib/components/ConfirmDialog.svelte`).
- [x] T002 Make folder management and expanded Now Playing dialogs inert during confirmation and restore focus inside the folder dialog after removal (`apps/master/src/routes/+page.svelte`).
- [x] T003 Fix shared ConfirmDialog busy-cancel reopen behavior (`packages/ui/src/lib/components/ConfirmDialog.svelte`).

## Phase 2 - On-demand analysis UI and snapshots (FR-002)

- [x] T004 Derive `analysisProgress` and active-progress pause logic in `apps/master/src/lib/library.ts`; update `CollectionActivityBar.svelte` to use active progress/indeterminate and avoid duplicate queued text.
- [x] T005 Show `on demand` counts in Sounds summary/folder rows and no library-wide 0% display (`apps/master/src/routes/+page.svelte`).
- [x] T006 Scope collection promote/progress snapshots to local provider, throttle progress publications, publish final snapshot for cached/local completion/cancel/failure, clear progress on timeout, and add `clear_progress` (`apps/master/src-tauri/src/lib.rs`, `apps/master/src-tauri/src/collection.rs`).
- [x] T007 Add JS activity-progress/pause test (`apps/master/src/lib/shared-helpers.test.ts`) and Rust foreground progress/clear tests (`apps/master/src-tauri/src/collection.rs`).

## Phase 3 - Followed artists and durable settings (FR-003)

- [x] T008 Remove empty/active-search hiding condition so Followed artists stays visible in Search (`apps/master/src/routes/+page.svelte`).
- [x] T009 Persist follow before network refresh, serialize settings writes under the lock, implement unique-temp fsync atomic write with cleanup and no destructive fallback (`apps/master/src-tauri/src/lib.rs`).
- [x] T010 Migrate settings from cache to app data once on successful parse and delete legacy file; handle read/parse errors without default overwrite; fallback to cache if app-data dir creation fails; guard stale refresh by `followed_at_secs` (`apps/master/src-tauri/src/lib.rs`).
- [x] T011 Add atomic settings write test (`apps/master/src-tauri/src/lib.rs`); update storage documentation (`docs/developer/architecture.md`, `docs/users/host-guide.md`).

## Phase 4 - Loading indicators and Up next switch (FR-004, FR-005)

- [x] T012 Show `Updating…` only for non-append Sounds refresh; keep single visible load-more indicator in Search/Sounds; restore one visually hidden polite live status and remove unused auto-scroll key (`apps/master/src/routes/+page.svelte`, `apps/master/src/lib/i18n.ts`).
- [x] T013 Replace empty-state-only auto-fill switch with one always-visible 44px header switch in Up next (empty and populated queue, loading/busy states) (`apps/master/src/routes/+page.svelte`).

## Phase 5 - Validation and artifacts (FR-006)

- [x] T014 Update `specs/031-post-release-ux-fixes/`, `docs/developer/spec-kit.md`, and user docs; leave merged historical specs unchanged.
- [x] T015 Run sequential low-priority `just check-all` and `just test-all` plus docs checks.

## Convergence Notes

- Implementation complete on `bugfix/031-post-release-ux-fixes`.
- Validation passed sequentially with low process priority (`nice -n 19`): `just dev-fmt`, `just check-docs`, `just check-all`, `just test-all`.
- Independent parallel audits reviewed modal/Up next UI, on-demand analysis snapshots/progress, settings/follow persistence, loading indicators and Spec Kit/docs consistency; findings were addressed (deadlock/race-safe settings, one-time migration cleanup, late progress guard, throttle, cached clear snapshots, accessible single live status, 44px header switch).
