# Feature Specification: Post-Release 0.2.2 UX Correctness Fixes

**Feature Branch**: `bugfix/031-post-release-ux-fixes`
**Created**: 2026-12-30
**Status**: Implemented
**Input**: Field feedback after v0.2.2: folder removal confirmation hidden behind the folder management dialog, on-demand DJ analysis appearing stuck at 0%, Followed artists disappearing, duplicate loading-more indicators, and the automatic queue fill switch missing from the Up next panel when tracks are queued.

## User Scenarios & Testing

### User Story 1 - Confirm destructive folder removal visibly (P1)

As a host managing Music folders, I want the "Remove Music from Sounds?" confirmation to appear above the folder dialog so I can confirm or cancel without guessing where the dialog is.

**Independent Test**: Open Music folders, press Remove on a folder, verify the confirmation paints above the folder dialog, focus/Escape apply to the confirmation only, the folder dialog is inert, and after successful removal focus returns inside the still-open folder dialog. Error toasts remain visible above the confirmation.

### User Story 2 - Understand on-demand analysis progress (P1)

As a host with a large imported library, I want the activity bar and Sounds summary to show actual analysis work instead of a stuck library-wide 0%, so I can tell the difference between "waiting on demand" and active analysis.

**Independent Test**: Import a library with all tracks `unanalyzed`: activity bar stays idle and Sounds/folder rows show "on demand". Queue a local track: activity bar shows analyzing + active stage progress (or indeterminate), the track transitions `unanalyzed -> analyzing -> done`, and finishes/cancels/failures clear progress. Cached provider tracks never retain a stuck "analyzing 5%" row.

### User Story 3 - Keep Followed artists visible and persisted (P1)

As a host, I want Followed artists to stay visible in Search even when empty or searching, and subscriptions to survive folder changes, restarts and cache cleanup.

**Independent Test**: Open Search with no follows/active query: compact Followed artists hint remains visible. Follow an artist and kill the app before refresh completes: restart still shows the follow. Existing `cache/settings.json` migrates once to app data and is removed from cache; removing app data resets settings without resurrecting legacy follows. Concurrent settings writes cannot overwrite a newer follow list.

### User Story 4 - Show one loading indicator on load more (P2)

As a host scrolling Search or Sounds, I want a single visible load-more indicator and a clear full-refresh state.

**Independent Test**: Trigger append/load-more in Search and Sounds: only the bottom button shows spinner/"Loading…", the Sounds header keeps "Showing X of Y" instead of "Updating…", and screen readers get one polite status. Full non-append refresh still shows "Updating…".

### User Story 5 - Keep automatic queue fill accessible in Up next (P1)

As a host, I want the automatic queue fill switch always visible in the Up next panel header, not only when the queue is empty, with a usable mobile touch target.

**Independent Test**: Open Up next on desktop and mobile with queued tracks or empty queue: the header switch is visible and toggles `auto_fill_enabled`; Settings still exposes its switch; only one Up next switch exists; before settings load the switch is disabled/busy instead of claiming "On".

## Requirements

- **FR-001**: Destructive confirmation dialogs render above all Master modals/sheets (`z-[78]`, below toasts at `z-[80]`); originating folder/expanded dialogs are `inert` while confirmation is open; focus returns inside the folder dialog after successful removal; busy cancellation in shared ConfirmDialog cannot close the dialog.
- **FR-002**: On-demand analysis is presented honestly: library-wide `analysisPercent` is not shown in the activity bar; active track stage progress (or indeterminate) is used; Sounds summary/folder rows show `on demand`; foreground local analysis publishes throttled collection snapshots on start/progress and final snapshots for local and cached tracks; timeout clears progress; paused badge is not shown while active progress is advancing.
- **FR-003**: Followed artists panel is always rendered in Search (populated or empty hint, active search or not). Follow state persists immediately before network refresh; settings writes are serialized under the settings lock, atomic (unique temp, write + sync, rename, cleanup), and protect against stale refresh/re-follow races. Settings live in `app_data_dir`; valid legacy cache settings migrate once and the legacy file is removed; read/parse errors do not overwrite files with defaults; `app_data_dir` failure falls back to cache.
- **FR-004**: One visible loading indicator is shown for load-more in Search and Sounds; Sounds header shows `Updating…` only for non-append full loading; one visually hidden polite status announces load-more; auto-scroll hint key is removed if unused.
- **FR-005**: Automatic queue fill switch lives in the Up next header for both empty and populated queues; mobile target is 44px high; state/title/aria reflect settings load and busy state.
- **FR-006**: JS/Rust tests cover analysis progress/paused behavior, progress clearing, atomic settings writes, and existing validation passes. Specs and docs reflect the behavior; historical merged specs are not rewritten.

## Constraints

- Keep Master as single authority; no guest protocol changes.
- Keep strict CSP (no inline scripts/styles), no `unsafe`, no new dependencies, stable releases only.
- Do not modify `docs/website/`; no secrets/local paths in tracked files.
- Follow git-flow and Conventional Commits; no tags/releases without explicit request.

## Success Criteria

- SC-001: Confirmation is visibly above the folder modal and focus/keyboard behavior is deterministic; error toasts remain visible.
- SC-002: A 10k-track on-demand library shows no misleading 0% bar; queueing one track visibly progresses and completes; no cached row stays stuck analyzing.
- SC-003: Followed artists never disappear due to empty search, folder operations, restart, cache clear or concurrent settings writes; migration is one-time.
- SC-004: Load-more shows one visible indicator in both Search and Sounds; Up next switch is present and accessible with populated/empty queues.
- SC-005: `just check-all` and `just test-all` pass, plus docs checks.

## Assumptions & Out of Scope

- Existing foreground analysis lane remains the on-demand implementation; no new ML pipeline.
- Cached provider analysis progress stays in track insights/queue UI; collection bar focuses on collection/local on-demand work.
- Spec 016 relay remains isolated on its own branch.
