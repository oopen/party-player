# Implementation Plan: History Workspace and Up Next Polish

**Branch**: `feature/013-history-workspace` | **Date**: 2026-12-28 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Master UI: `apps/master/src/routes/+page.svelte` (workspace nav, history markup/state,
  right Up next column), new `apps/master/src/lib/components/AnalysisProgress.svelte`,
  `apps/master/src/lib/components/TrackStatusBadges.svelte` optional status visibility.
- No backend protocol changes required: `TrackHistoryEntry` and `TrackInsight` already
  expose dedupe metadata and progress stages (`decoding`, `dsp`, `rhythm`, `style`,
  `metadata`, `done`).

## Design

1. **History workspace**
   - Add `'history'` to `Workspace`, `NAV_ITEMS` (History icon), mobile grid to 6 columns.
   - Add `deduplicatedHistory` derived from newest-first sorted history, deduped by
     `provider:source_id` with normalized `title|artist` fallback.
   - Filter unique history with existing search logic; display unique and collapsed counts.
   - Reuse history row metadata/replay actions in a full-width workspace panel with search,
     empty/filtered-empty states and touch-sized controls.
   - Remove `RightColumnTab`/`rightTab` state and history markup from right column.

2. **Up next right column**
   - Replace tab header with a focused Up next header (count, fair queue summary, duration,
     mobile close).
   - Rename panel/labels to Up next and keep mobile slide-over behavior.
   - Align queue rows with `items-center`, remove thumbnail top offset, adjust spacing and
     keep two-line title, owner/rank/up-next marker, metrics, transition chip and remove
     button.

3. **Analysis progress**
   - New `AnalysisProgress.svelte`:
     - Maps insight state/cache prefetch/stages to a 0–100 % bar and stage chips
       Waveform (`decoding`/`dsp`), BPM (`rhythm`), Style (`style`), Details (`metadata`),
       Done (`done`).
     - Shows fetch progress while prefetching, queued/waiting states, active spinner/label,
       green completed state (100 %) and failed state with retry button.
     - Uses accessible `role="progressbar"` semantics and compact responsive typography.
   - Add `showStatus` prop to `TrackStatusBadges` so Up next can render metrics/tags
     without duplicating status/retry pills.
   - Use both in queue rows (progress above metrics/tags).

4. **Docs/specs**
   - Add `specs/013-history-workspace/*`, update host guide wording and spec index.

## Validation

- `just check-js`, `just build-web`, `just check-all`, `just test-all`, `just check-docs`.
- Hot-reload review in running `just dev-native` at desktop/mobile widths.
