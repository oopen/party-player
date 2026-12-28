# Feature Specification: History Workspace and Up Next Polish

**Feature Branch**: `feature/013-history-workspace` (local validation changes)

**Created**: 2026-12-28

**Status**: Implemented

**Input**: Move playback history out of the Up next right column into its own workspace tab,
deduplicate history by keeping only the latest play of each track, polish Up next row
alignment, and show an analysis progress bar with current stages (waveform, BPM, style,
details, done).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Browse a deduplicated history workspace (Priority: P1)

A host opens **History** from the workspace navigation (desktop sidebar/mobile bottom
navigation). The workspace lists unique tracks with their most recent play first; older
plays of the same track are collapsed away. Search filters the unique history by title,
artist, guest, provider, outcome or round, and cached entries can be replayed.

**Why this priority**: History is a primary host surface and duplicates clutter repeated
party tracks.

### User Story 2 - Keep Up next focused on the queue (Priority: P1)

The right column is dedicated to **Up next** only: no History tab, count tabs or tab
switcher. On mobile, the Up next slide-over contains only the queue.

**Why this priority**: The right column is small and should focus on the next tracks.

### User Story 3 - Read Up next rows comfortably (Priority: P1)

Up next rows align artwork and controls vertically centered with the text block, use
consistent spacing, retain two-line titles/metadata/remove action and improve scanability
in the narrow column.

**Why this priority**: The queue is checked continuously during a party.

### User Story 4 - See analysis progress per queued track (Priority: P1)

Each Up next row displays an analysis progress bar and compact step indicators while work
is active: **Waveform → BPM → Style → Details → Done**. While audio is
fetching/prefetching or analysis is pending/analyzing/failed, the row shows the active
stage and percentage. Once finished, the full progress box collapses to a compact
**Analyzed** marker so completed rows stay uncluttered. Retry remains available after
failures.

**Why this priority**: Hosts need to know whether Auto-DJ/analysis is ready before the
track plays.

## Requirements

- **FR-001**: Add `history` as a first-class Master workspace with sidebar and mobile
  navigation item; remove History from the right column.
- **FR-002**: Deduplicate displayed history by track identity (`provider:source_id`,
  normalized title/artist fallback), preserving the newest play at the top and hiding
  older plays; expose unique/collapsed counts and keep persisted backend data intact.
- **FR-003**: History workspace provides search, empty/filtered-empty states, deduped
  count, full row metadata (title, artist when present, guest, provider, round, cached
  state, outcome, likes, last-played timestamp) and replay action with offline/cached
  handling.
- **FR-004**: Right column contains only Up next with queue summary/duration and mobile
  close action; mobile bottom nav supports six workspace items.
- **FR-005**: Up next rows vertically center the thumbnail, title/metadata, analysis
  progress and remove control, with improved spacing and alignment.
- **FR-006**: Add a reusable analysis-progress component rendered in Up next showing stage
  label, percent bar, stage chips (Waveform, BPM, Style, Details, Done) and retry on
  failure while active/failed. Handle cached/prefetching/pending/analyzing/done/failed
  insights; the done state is compact and omits the bar/stage chips.
- **FR-007**: Keep i18n-ready English source strings, accessibility labels/progressbar
  semantics, keyboard behavior and mobile touch targets.
- **FR-008**: Update docs/spec artifacts and pass local checks/tests/builds without
  pushing.

## Success Criteria

- Desktop and mobile navigation include History; right column no longer mentions or
  renders History tabs.
- Replaying or completing the same track moves its latest entry to the top and does not
  show older duplicate rows.
- Up next thumbnails are vertically centered and rows remain readable at narrow widths.
- Each Up next row shows analysis progress and completed state with retry when failed.
- `just check-all`, `just test-all`, `just build-web` pass locally.
