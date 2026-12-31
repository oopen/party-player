# Implementation Plan: Post-Release 0.2.2 UX Correctness Fixes

**Spec**: [spec.md](spec.md)
**Branch**: `bugfix/031-post-release-ux-fixes`

## Constitution Check

- Master remains sole state authority: UI-only fixes plus Master-local persistence/snapshot changes.
- No new dependencies, no `unsafe`, strict CSP preserved (no inline styles/scripts added).
- Local-first/privacy preserved: settings stay local; migration deletes legacy cache copy only after successful app-data write.
- Spec Kit artifacts kept under `specs/031-post-release-ux-fixes/`; merged historical specs untouched.

## Technical Context

- Master SvelteKit UI in `apps/master/src/routes/+page.svelte`, `apps/master/src/lib/{library.ts,i18n.ts,components/CollectionActivityBar.svelte,components/ConfirmDialog.svelte}`.
- Shared UI: `packages/ui/src/lib/components/{Dialog,ConfirmDialog}.svelte` overlay stacking and focus handling.
- Rust Master backend: `apps/master/src-tauri/src/{lib.rs,collection.rs}` collection snapshots/progress/settings/followed artists.
- Tests: `apps/master/src/lib/shared-helpers.test.ts`, Rust tests in `collection.rs` and `lib.rs`.
- Validation: `just check-all`, `just test-all` (sequential, low priority), `just check-docs`, `just build-web`.

## Project Structure / Impacted Files

- `packages/ui/src/lib/components/Dialog.svelte`: `layerClass` prop (default `z-[60]`).
- `packages/ui/src/lib/components/ConfirmDialog.svelte` + `apps/master/src/lib/components/ConfirmDialog.svelte`: `layerClass="z-[78]"`; shared busy cancel restores open.
- `apps/master/src/routes/+page.svelte`: folder/expanded dialog `inert`, focus restore; Followed artists always visible; analysis summary labels; single loading indicators + hidden status; Up next header auto-fill switch; collection progress/focus helper changes.
- `apps/master/src/lib/components/CollectionActivityBar.svelte`: active progress/indeterminate and queued detail guard.
- `apps/master/src/lib/library.ts`: `analysisProgress`, paused calculation with active progress.
- `apps/master/src/lib/i18n.ts`: remove orphaned auto-scroll hint key.
- `apps/master/src-tauri/src/collection.rs`: `clear_progress`, foreground transition tests.
- `apps/master/src-tauri/src/lib.rs`: foreground local-only progress/snapshot publishing, cached finish/cancel/fail snapshot clearing, timeout progress clear; settings persistence serialization/atomic write/migration; followed refresh guard.
- Docs: `docs/developer/architecture.md`, `docs/developer/spec-kit.md`, `docs/users/host-guide.md`.

## Design

### Dialog stacking and focus (FR-001)
- Extend shared Dialog overlay wrapper with `layerClass`; use `z-[78]` for confirmations so they sit above Master modals/sheets (`60`–`75`) and below toasts (`80`).
- Make folder management and expanded Now Playing dialogs `inert` while their confirmation is open.
- After folder removal, focus the folder dialog close button; shared ConfirmDialog restores `open = true` if cancelled while busy.

### On-demand analysis presentation/snapshots (FR-002)
- `CollectionActivityState.analysisProgress` derives active track progress; activity bar uses it (or indeterminate), never library-wide percent; detail only shows queued count when an analyzing track also exists.
- Sounds card/folder rows show `on demand` counts; `paused` only applies when no active progress is present.
- Backend foreground local lane promotes/sets progress only for provider `local`, throttles snapshot publications, clears progress on timeout, and publishes final snapshots for local and cached providers so cached rows cannot remain `analyzing`.

### Followed artists and settings durability (FR-003)
- Remove empty/active-search hiding condition for Followed artists panel.
- Persist follow immediately before refresh; serialize persistence under the settings lock; write atomically with unique temp file, `write_all` + `sync_all`, rename, cleanup; no destructive fallback.
- Refresh updates entry only when `followed_at_secs` still matches selected entry; skip writes when nothing selected/changed.
- Settings migration: compute/ensure `app_data_dir` (fallback to cache on failure); only fall back to legacy on `NotFound`; parse before migrating; write app-data copy then delete legacy file; suppress automatic default overwrite on read/parse errors.

### Loading indicators (FR-004)
- Search/Sounds load-more button is the only visible indicator; restore one `sr-only role=status` live region (not visible) for screen readers; remove `aria-live` from disabled button; Sounds header `Updating…` only when `collectionServerLoading`.
- Remove unused `search.autoScrollHint` key.

### Up next auto-fill switch (FR-005)
- Replace empty-state-only switch with a single pill switch button in Up next header (label + state + visual knob), always rendered for empty/populated queues, `h-11 sm:h-8` touch target, disabled/busy/ellipsis while settings load.

## Data Model / Contracts

- No database schema or guest API changes.
- Settings JSON moves from `<cache>/settings.json` to `<app_data>/settings.json` with backward-compatible one-time migration.
- Collection DTO unchanged; foreground progress reuses existing `analysis_stage`/`analysis_progress` fields and `analysis_inflight` snapshot merge.

## Testing / Validation

- JS: `collectionActivityState` reports active progress, does not mark active progress paused; existing tests for activity phases remain.
- Rust: foreground `set_progress`/`clear_progress`/cancel/finish state transitions; atomic settings write replaces file and removes temp files.
- Manual/visual checks: confirmation above folder modal/toast visibility, Up next switch empty/populated/mobile, single load-more indicator, Follow panel always visible.
- Sequential low-priority validation: `just dev-fmt`, `just check-all`, `just test-all`, `just check-docs`.

## Risks & Mitigations

- Full collection snapshots can be expensive on 10k tracks -> throttle foreground progress publications (~750 ms) and rely on stage/final snapshots.
- Settings write blocking while holding lock -> writes are tiny JSON files; ensures ordering over concurrency risk.
- Cached-track snapshot events -> final snapshot publication clears transient analyzing state.
- Up next header height on mobile -> 44px switch requirement accepted; header wraps naturally.
