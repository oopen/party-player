# Feature Specification: Sounds / Collection Library

**Feature Branch**: `feature/012-sounds-collection` (implemented locally on the current
validation branch before final commit split)

**Created**: 2026-12-28

**Status**: Implemented

**Input**: Add a Master **Sounds / Collection** workspace with cached music, multiple user
music folders, persisted track analysis, reanalysis, search and sorting/filtering by
style and artist, and queueing into the democratic party queue.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Find and play local music (Priority: P1)

A host adds one or more folders from disk in **Sounds**, sees discovered audio files with
artist, title and analysis results, searches/filters the library, and queues any local
track into the party. The track plays through the same playback, waveform, lyrics and
Auto-DJ pipeline as online tracks.

**Why this priority**: Local music is a core party source and must work offline without
uploading or copying files.

### User Story 2 - Keep cached online music at hand (Priority: P1)

A host sees previously downloaded YouTube and SoundCloud tracks in the same Sounds
library, can filter to cached music, and re-adds them to the queue without internet
access or re-downloading.

**Why this priority**: Cached music is already on disk but was previously discoverable
only through queue/history.

### User Story 3 - Analyze folders and reanalyze on demand (Priority: P1)

Adding a folder scans it and schedules background analysis (BPM, key, style tags, energy,
vocal score, loudness) using the existing analysis lanes. Results and statuses persist
across app restarts. The host can reanalyze a folder, a single track or the whole library,
and can watch progress without blocking playback.

**Why this priority**: Auto-DJ and style filters depend on analysis, and the host must be
able to refresh it after files or settings change.

### User Story 4 - Filter by style and artist (Priority: P2)

The host filters library rows by text, source (all/cached/folders), style tag and artist,
and sorts by title, artist, duration, BPM or recent additions.

**Why this priority**: Larger collections need quick discovery before queueing.

### User Story 5 - Privacy and host-only filesystem access (Priority: P1)

Folder paths are shown only in the Master UI for folder management. Guest snapshots,
history, thumbnails and playback APIs never receive filesystem paths: local tracks use
`provider = "local"` with an opaque stable `source_id`, and guests cannot submit local
tracks to the queue.

**Why this priority**: A guest web client must never gain access to host filesystem
layout.

## Requirements

- **FR-001 Workspace**: Add a desktop/mobile **Sounds** workspace in the Master sidebar and
  mobile bottom navigation with an accessible, responsive library layout.
- **FR-002 Folder management**: Add N user folders via a native multi-folder picker (with a
  manual path fallback), display folder path/name and counts, rescan, reanalyze and remove
  folders (removing never deletes user files).
- **FR-003 Scanning**: Recursively discover supported audio files (mp3, m4a, aac, flac, wav,
  ogg, opus, webm, mkv), skip hidden files/symlinks/sidecars and deduplicate nested folders.
  Read title/artist/duration from embedded tags when available, falling back to filename
  parsing.
- **FR-004 Persistence**: Persist the folder index, metadata, analysis summaries, analysis
  state and timestamps in app data (`collection.json`). Persist full analysis sidecars in
  app data (`<app-data>/analysis/local-<source_id>.analysis.v1`), never inside user music
  folders. Resume pending/analyzing jobs after restart.
- **FR-005 Analysis/reanalysis**: Analysis runs in a single background lane with
  progress/stage updates, a bounded low-priority ONNX inference pool and dev-profile
  optimization for analysis crates so playback/UI keep priority under CPU pressure.
  Reanalysis force-bypasses existing sidecars. Cancelled or interrupted passes never
  finalize sidecars or poison persistent mirrors; a failed track shows a retry/reanalyze
  action.
- **FR-006 Cached music**: List cached audio downloads (YouTube/SoundCloud) in the same
  library with cached origin, title/artist enrichment from persisted history/queue state,
  analysis summary when already available, and one-click queueing.
- **FR-007 Library controls**: Provide text search (title, artist, folder), origin filter
  (all/cached/folders), style filter, artist filter and sort (title, artist, duration, BPM,
  recent), with an accessible result count and empty/filtered-empty states. Folder
  management (add via picker/path, rescan, reanalyze, remove) lives in a dedicated
  **Music folders** dialog opened from the Sounds header so the library top stays compact.
  The Master search bar also suggests matching collection titles and queues a selected
  collection track directly.
- **FR-008 Local playback**: Queueing a library track uses `provider = "local"` and the
  opaque stable `source_id` (`SHA-256` hex of the canonical path prefix). Local tracks play
  through the normal controller, waveform, Auto-DJ transitions, analysis features, lyrics
  and history. Missing files fail gracefully and advance the queue.
- **FR-009 Guest safety**: Guest snapshot/history expose only `provider = "local"`,
  opaque `source_id`, title and existing metadata; guest WebSocket actions continue to
  accept only YouTube/SoundCloud providers. Thumbnail/guest UI handling skips local
  thumbnails; provider labels render "Local".
- **FR-010 i18n/accessibility**: User-facing strings are concise English source strings;
  controls have visible labels or accessible names, keyboard focus, touch-sized targets
  on mobile, and progress/status announcements.
- **FR-011 Validation**: Rust/JS checks, tests and web build pass locally, and the
  running dev app is reviewed visually before committing or pushing.

## Success Criteria

- Host can add at least two folders, see tracks appear, watch analysis finish, reanalyze,
  filter by artist/style, sort, and queue/play a local track while guest UI stays free of
  filesystem paths.
- Cached online tracks are listed and can be queued offline.
- Restarting the app preserves folders, analysis summaries and statuses; no analysis or
  waveform sidecar is written into user music folders.
- `just check-all`, `just test-all`, and `just build-web` pass locally.
- Local dev window reviewed by the maintainer before any push.

## Out of Scope

- Editing audio tags or writing metadata into user files.
- Cloud sync of libraries or guest library browsing.
- Waveform generation for non-playing local tracks.
- Android SAF tree URI support beyond the native picker/path fallback limitations.
- Pushing branches, CI runs or releases before local maintainer approval.
