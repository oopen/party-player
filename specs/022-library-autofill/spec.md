# Feature Specification: Local Library, Low-Priority Analysis, Storage and Auto-Fill

**Feature Branch**: `feature/022-library-autofill`

**Created**: 2026-12-29

**Status**: Specified (Wave 0, implementation pending)

**Input**: Extend the local Sounds library with more audio formats and rich tags/filters,
make background analysis truly low priority and resumable for large libraries, move
collection/history/likes/notifications/analyses to SQLite WAL + FTS5 with maintenance
tools, share/lazily load ONNX models with fingerprint inference caching, decode audio once
for tags/duration/waveform/DSP analysis, store compact waveform BLOBs, add a Sounds
**Liked** filter, notify on an empty queue and auto-fill exactly one track (most-liked
artists then history, no recent repeats, removable before playback when a user adds or
analyses a better track), allow a custom host/master name and Host badge label, and add
measurable performance benchmarks/scripts.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Discover and filter a rich local library (Priority: P1)

A host adds local music folders containing MP3, FLAC, AAC/M4A/ALAC, CAF, OGG/Opus,
WebM/MKV and WAV files. The library discovers the formats it can decode, reads title,
artist, album, album artist, genre, year, track/disc numbers and duration from embedded
tags (with filename fallback), and lets the host filter by artist, album, genre, year,
style, source and liked state. Files the host cannot decode or that are malformed are
skipped or marked failed without breaking the scan.

**Why this priority**: A party library is only useful if its real metadata is searchable
and filterable, not just title/artist text.

### User Story 2 - Background analysis never fights playback or drains the battery (Priority: P1)

While music is playing, a track is loading, or a transition is active, collection-wide
background analysis pauses. Foreground analysis for the current and queued tracks keeps
its bounded share of CPU so Auto-DJ can prepare the next mix. On battery, low power or
power-saver mode, collection analysis pauses or stops starting new work. Threads and
memory stay bounded, folders are scanned incrementally by modification time and size,
large libraries are processed in batches with progress, and interrupted scans or
analyses resume after a restart.

**Why this priority**: Analysis is a convenience; playback reliability and host device
responsiveness are non-negotiable.

### User Story 3 - Duplicate work is eliminated across decoders, models and analyses (Priority: P1)

The application reads tags from headers without decoding PCM, then decodes an audio file
exactly once to produce duration, waveform peaks, DSP features and model inputs. ONNX
sessions are loaded lazily and shared instead of duplicated per worker. Model inference
results are cached by an audio/model fingerprint so changing metadata or re-running a
scan does not repeat expensive inference for identical audio.

**Why this priority**: CPU, RAM and battery are the main constraints on mobile and low-end
hosts with large libraries.

### User Story 4 - Fast durable storage with search and maintenance tools (Priority: P1)

Collection, history, likes, notifications, analyses, waveforms and inference caches are
stored in one SQLite database in WAL mode with versioned migrations and FTS5 text search.
Writes are batched so scanning and playback never stall on disk syncs. The host can see
a storage space breakdown, export/import library data without secrets or audio files,
and clear derived caches without touching their music folders.

**Why this priority**: JSON rewrites and per-file sidecars do not scale to large libraries
and risk corruption or slow startup.

### User Story 5 - Find liked tracks quickly in Sounds (Priority: P2)

The Sounds workspace shows whether each track is liked (and its like count) and provides
a **Liked** filter alongside tag filters. Hosts can like or unlike local and cached tracks
from Sounds as well as from Now Playing.

**Why this priority**: Likes express party taste and directly feed auto-fill selection.

### User Story 6 - An empty queue notifies the host and auto-fills one track safely (Priority: P1)

When the queue becomes empty with no current playback, the host receives a single
notification. If auto-fill is enabled, the Master queues exactly one eligible track chosen
from the most-liked artists first and then from history, never repeating recently played
tracks. If a user adds a track or a better analyzed track becomes available before the
auto-filled track starts playing, the auto-filled proposal is removed so user intent wins.
Once the auto-filled track starts, it plays like any other track and is skippable normally.

**Why this priority**: Parties should not go silent between guest proposals, but automatic
music must never override explicit guest/host choices.

### User Story 7 - Personalize the Host/Master identity (Priority: P2)

A host sets a custom host display name (for example "DJ Alex") and a short Host badge
label (default **Host**, for example "Master" or "DJ"). The identity appears consistently
in Master, guest and TV surfaces, notifications and audit attribution while keeping the
reserved `host` participant id stable and enforcing display-name uniqueness.

**Why this priority**: Host attribution is visible everywhere and should reflect the
actual host without changing fair-queue or security behavior.

### User Story 8 - Measure library and analysis performance reproducibly (Priority: P2)

Maintainers run a benchmark script through `just` that generates a synthetic 1000-file
library and reports scan, incremental rescan, analysis, inference-cache hit, SQLite
write/query, waveform storage, database size and peak-memory measurements as JSON and a
readable table.

**Why this priority**: Large-library and battery improvements must be provable before and
after each change.

## Requirements

### Library formats, tags and filters

- **FR-001 Extended formats**: Discover and process local files with extensions `.mp3`,
  `.m4a`, `.m4b`, `.mp4`, `.aac`, `.flac`, `.wav`, `.caf`, `.ogg`, `.oga`, `.opus`,
  `.webm`, `.mkv` when the existing pure-Rust decoder pipeline (Symphonia + `opus-decoder`)
  supports their codecs. Enable and verify the required pinned Symphonia features
  (MP3, AAC, ALAC, FLAC, Vorbis, PCM, ADPCM, ISOMP4, RIFF/WAV, CAF, OGG, MKV/WebM).
  Unsupported extensions are ignored; unsupported or malformed audio fails gracefully with
  a clear track error. Hidden files, symlinks, partial/temp files, collection sidecars
  and oversized files remain excluded.
- **FR-002 Rich tags via `lofty`**: Extract and persist bounded, sanitized metadata:
  `title`, `artist`, `album`, `album_artist`, `genre`, `year`, `track_number`,
  `disc_number`, and `duration_secs`, plus container/codec hints when available. Values
  are cleaned of control characters and capped (title 300, artist/album/album artist 200,
  genre 120 characters); year is accepted only in `1000..=2999`; numbers must be positive
  and bounded. Missing tags fall back to filename parsing as today. Multi-value tags are
  normalized deterministically (first non-empty value for single-value filters). Tag
  reading never writes metadata or sidecars into user folders. Malformed files fall back
  to filename metadata and must not panic.
- **FR-003 Library filtering and query API**: The Master exposes a host-only, paginated
  collection query supporting free-text search, origin (`all`/`folder`/`cache`), liked
  only, style tag, artist, album, genre, year (exact or range), and deterministic sorting
  (title, artist, album, duration, BPM, year, recent, likes). Text search covers title,
  artist, album, album artist, genre, year, file name, folder name and analysis style
  tags. The Sounds UI adds artist/album/genre/year controls, a Liked toggle, active-filter
  chips and clear-all, shows album/year/genre on rows, and supports loading more results
  without loading the whole library into memory.
- **FR-004 Incremental scanning by mtime + size**: Folder scans walk the filesystem first
  and compare each file's canonical path, byte size and modification time against the
  stored index. Tags and duration are re-read only for new files, files whose size or mtime
  changed, or tracks with missing metadata. Unchanged tracks keep their analysis,
  waveform and tags. Removed files are removed from the collection (never from disk) and
  their derived cache rows/jobs are cleaned. Changed files invalidate analysis, waveform
  and inference linkage and are requeued. Existing nested-folder deduplication and
  ancestor-claim rules are preserved.
- **FR-005 Batched and resumable scans**: Scanning runs off the UI thread in a
  low-priority worker, processes files in bounded batches (maximum 250 files per database
  transaction), updates in-memory progress throttled to meaningful changes, and never
  holds the collection lock during filesystem or tag I/O. Scan checkpoints (folder,
  phase, last processed path/count) are persisted so an interrupted or restarted scan
  resumes without re-reading completed batches. Large folders report progress and remain
  cancellable/removable; permission errors on subdirectories skip those entries with a
  bounded diagnostic.
- **FR-006 Privacy and local-only rules**: Local filesystem paths remain host-only and are
  never included in guest snapshots, events, search, history or exports by default.
  Local tracks keep `provider = "local"` with opaque stable `source_id` values. No
  analysis, waveform or database sidecar is written into user music folders.

### SQLite storage, search, maintenance and migration

- **FR-007 Canonical SQLite storage (WAL)**: Store collection folders/tracks, history,
  likes, notifications, analyses, waveforms, analysis jobs and inference caches in one
  app-data SQLite database (`party-player.db`) opened with WAL journaling,
  `synchronous=NORMAL`, foreign keys, a busy timeout and WAL checkpointing on graceful
  shutdown. SQLite is the canonical store after migration; legacy JSON files are no longer
  rewritten.
- **FR-008 Versioned migrations and legacy import**: Schema changes run transactionally
  through a versioned migration table/`user_version` with a pre-migration backup. Existing
  `collection.json`, `history.json`, `likes.json`, `notifications.json` and app-data
  analysis sidecars are imported once, idempotently, with validation and bounded sizes,
  after which a migration marker is recorded and the original files are retained as a
  backup. Legacy waveform sidecars in the app-managed cache are upgraded into BLOBs when
  valid and may then be removed; user-folder files are never deleted. A corrupt or
  unreadable database is quarantined with a clear host notice and legacy data is imported
  into a fresh database rather than silently wiping data.
- **FR-009 FTS5 search indexes**: Use bundled SQLite FTS5 for `collection_fts` (title,
  artist, album, album artist, genre, year, file name, folder name and analysis style
  tags), `history_fts` (title, artist, display name, outcome), `notifications_fts`
  (title, detail) and an analysis/style index (`analysis_fts` or the style-tag columns in
  `collection_fts`). Tokenization uses `unicode61` with diacritic removal. FTS rows stay
  synchronized with base tables through explicit transactional upserts/deletes. Search
  input is escaped (quoted terms, stripped/escaped FTS operators), short/punctuation-only
  queries fall back to `LIKE`, and results are deterministic and bounded.
- **FR-010 Batched writes and crash safety**: All multi-row mutations use transactions
  and prepared statements (scan batches, history/likes/notifications coalescing). Rapid
  history, likes and notification changes are debounced/batched (for example 250 ms or
  200 rows) on a dedicated writer path; analysis progress ticks stay in memory and are
  never persisted per tick. Reads use WAL snapshots and do not block on a long write;
  shutdown/export flushes pending writes and checkpoints the WAL.
- **FR-011 Storage breakdown and cache clearing**: Add host-only commands to report a
  storage breakdown (database + WAL, audio cache, thumbnails, lyrics, models, analyses,
  waveforms, inference cache, legacy sidecars, total and file-system free space when
  available) and to clear derived caches by scope: audio, thumbnails, lyrics, models,
  analyses, waveforms, inference cache or all derived caches. Clearing analyses/waveforms
  resets affected tracks to pending/re-analyzable and clears FTS style rows; clearing the
  audio cache updates cached flags in history/collection; local music folders and metadata
  are never deleted. Destructive actions require an explicit UI confirmation.
- **FR-012 Export and import**: Add host-only export/import using versioned, bounded JSON
  saved/opened through the native dialog. Export contains collection metadata/tags,
  full analyses, history, likes and notifications; it excludes invite/session tokens,
  secrets, settings, guest-server state, audio files and raw waveform/inference caches.
  Filesystem paths are omitted by default and included only with an explicit opt-in flag.
  Import validates schema version, size and field bounds, runs transactionally in
  merge or replace mode, rejects malformed input without partial mutation, re-indexes
  FTS, preserves dedupe/like-union rules, validates analysis file sizes/model versions
  and never writes to or deletes audio files. Imported folders (when paths were exported)
  are revalidated as existing directories; stale local files are marked unavailable.
- **FR-013 History/likes/notifications on SQLite**: Migrate existing persistent
  history (capped at 500 unique recent entries), likes (provider/source/participant
  sets) and notifications (capped at 100) into SQLite while keeping the existing DTOs,
  event names and Master/guest behavior unchanged. Startup hydrates in-memory state from
  SQLite and remaining legacy fallbacks; all mutations go through the batched database
  writer and preserve crash consistency.

### Low-priority analysis scheduling and resource control

- **FR-014 Bounded, very-low-priority workers**: Collection analysis runs with at most
  one active background analysis job at a time, using low-priority OS threads and the
  existing bounded ONNX inference pool (one worker on Android, at most two on desktop,
  always leaving at least one logical core free). Extended formats must not increase
  thread or memory bounds. Queue/current/next analysis remains a separate higher-priority
  class.
- **FR-015 Playback-aware pause and yield**: Background collection analysis does not
  start while playback is active (playing, loading/preparing the current track, seeking
  or transitioning). If playback/foreground analysis starts mid-job, the background job
  is cooperatively cancelled between decode/inference chunks and requeued at its original
  priority without persisting partial outputs or sidecars. In-flight foreground analysis
  for the current and queued tracks may continue under its existing bounded budget.
  Background analysis resumes automatically when playback is idle and includes a short
  cooldown between completed jobs.
- **FR-016 Battery and low-power policy**: A platform power-state provider reports
  charging/on-battery, low-battery and power-saver state (Android `PowerManager` /
  `BatteryManager` via the existing native bridge; best-effort desktop platform signals),
  with unknown state treated as normal. When low battery, not charging below a safe
  threshold, or power-saver mode is active, background collection analysis pauses and
  does not start new jobs; foreground queue analysis remains available. A host setting
  controls whether background analysis pauses on battery/low power (default enabled), and
  the policy is exposed in Settings with concise status text.
- **FR-017 Persistent jobs, resume and failure handling**: Analysis jobs are persisted
  with priority, force flag and attempt count. Startup resumes pending/interrupted jobs
  with the same ordering; stale or missing-file jobs fail without retry loops; timed-out
  jobs keep the existing bounded retry/backoff; explicit reanalysis still forces a fresh
  run. Cancellation/requeue never marks a track done or writes partial cache entries,
  and failed tracks remain retryable from Sounds and Now Playing.
- **FR-018 Analysis priority classes**: Order background work deterministically:
  current/next queued tracks (foreground) > user-requested library reanalysis > automatic
  library discovery analysis. Priority is preserved across pause/requeue and restart.
  Progress and status events are coalesced so UI updates do not create a write storm.

### Shared models, single decode pipeline and compact waveforms

- **FR-019 Shared lazy ONNX sessions**: Replace per-engine eager model ownership with a
  shared, lazily initialized model registry keyed by models directory and model version
  for the Beat This! and PANNs sessions. Sessions load once per process (verified
  checksums as today), are reused across all analysis lanes/callers, and serialized
  through a single inference budget so concurrent lanes cannot duplicate memory or
  oversubscribe CPU. Model bootstrap failures remain non-fatal and reported; changing
  models/settings resets and reloads lazily. Startup warmup is optional and skipped under
  battery/low-power or active playback.
- **FR-020 Inference cache by fingerprint**: Compute a deterministic audio fingerprint
  from the decoded input (normalized PCM feed/duration plus decoder window configuration)
  and derive per-stage cache keys including models version and stage parameters. Cache
  completed rhythm and style inference outputs in SQLite keyed by
  `(stage, fingerprint, model_version, params_hash)`; cache hits skip ONNX inference
  while still producing full analysis records. Only completed, non-cancelled runs write
  cache entries; partial/failed/cancelled runs never do. Fingerprint/cache logic is
  deterministic, version-invalidated, size-bounded with LRU eviction, cleared by the
  cache-clear command and covered by hit/miss/invalidation tests.
- **FR-021 Single decode pipeline**: Split media inspection into (a) a header/tag probe
  using `lofty` that reads tags and container duration without decoding PCM, and (b) a
  single streaming decode pass used for DSP analysis, analysis windows, measured duration
  and waveform peaks. Analysis jobs decode an audio file once and emit both
  `TrackAnalysisData` and waveform peaks; playback uses the stored waveform when present,
  and an on-demand waveform for a playing track uses the same decoder/output path and
  stores the result. Cancellation is checked between decode chunks; decode failures fall
  back gracefully (energy-curve waveform only when valid) without persisting invalid
  data.
- **FR-022 Compact waveform BLOB storage**: Store waveform peaks as a versioned compact
  binary BLOB in SQLite instead of JSON sidecars: `version: u8`, `bins: u16 LE` (16..=512,
  default 128), `duration_ms: u32 LE`, followed by `bins` unsigned 8-bit normalized
  samples (`0..=255`). The BLOB length is exactly `8 + bins` bytes (136 bytes at the
  default 128 bins). Reads reject wrong versions/lengths, non-finite durations, silent
  all-zero invalid waveforms according to existing validation rules, and stale
  `file_size`; encoding/decoding is deterministic and round-trips bounds exactly.
  Waveforms are keyed by provider/source/file size and invalidated with the track/cache.
- **FR-023 Analysis persistence and compatibility**: Store full `TrackAnalysisData`
  records (JSON-compatible schema v2, validated file size/models version) plus queryable
  summary columns (duration, BPM, key, confidence, source) in SQLite, keyed by
  provider/source id. Collection summaries and queue/Auto-DJ features read from SQLite
  without decoding. Existing analysis sidecar validation/export behavior remains
  compatible for migration and export/import, while the database is canonical and new
  sidecars are not written into user folders.

### Sounds Liked filter and UI

- **FR-024 Liked filter in Sounds**: Collection row DTOs include `liked` (whether any
  participant, including the host, liked the track) and `like_count`. Sounds provides a
  **Liked** filter (all vs liked only) combinable with search, origin, style, artist,
  album, genre, year and sort; the active-filter indicator and clear-all include it.
  Hosts can like/unlike local and cached tracks from Sounds (and keep the existing
  Now Playing toggle); like changes update SQLite likes, in-memory party likes, history
  like counts and emit the existing events/notifications. Liked state is available for
  both folder and cached origin rows and is never derived from guest-only state.
- **FR-025 Tag and library UI completeness**: The Sounds workspace exposes accessible
  filters for artist, album, genre and year (with bounded options from the library), shows
  tags/track details, analysis status/progress, liked state and existing actions, with
  loading-more pagination, keyboard/focus behavior, mobile touch targets and externalized
  English source strings. Guest surfaces never receive folder paths, local file names or
  host-only library details.

### Queue-empty notification and auto-fill

- **FR-026 Queue-empty notification**: When the party transitions to an empty, idle
  queue (no current playback and no pending proposals after completion, skip, removal,
  failure or initial start), the Master emits exactly one host notification/toast for
  that empty transition using a new `queue` notification category (enabled by default,
  preference persisted, master mute respected). Repeated monitor ticks while idle do not
  duplicate the notification. The message states whether a track was auto-filled
  (including title/artist) or that no eligible track was found; queue-empty and
  auto-fill add/remove actions are recorded in the audit log where applicable.
- **FR-027 Auto-fill exactly one track**: When auto-fill is enabled (host setting,
  default enabled), the same empty transition attempts to add at most one track, marked
  as auto-filled, through the normal media resolution/playback pipeline. It never adds
  more than one auto-filled track, never adds while any current track, transition or
  non-auto-filled proposal exists, and never loops if a candidate fails or is removed;
  the next attempt requires a new empty transition after playback/user activity.
  Auto-filled proposals appear in snapshots with an `auto_filled` flag and are promoted
  only after all user proposals; auto-filled playback does not consume or alter host
  fairness played counts.
- **FR-028 Auto-fill selection and no recent repeats**: Candidate selection is
  deterministic and pure:
  1. **Most-liked artists**: gather playable tracks whose artist metadata is known and
     whose artist has at least one like (artist like total = sum of likes on that
     artist's known tracks; ties broken by distinct likers, then track like count).
     Rank candidate tracks by liked status, like count, analysis confidence/analyzed
     state, then least-recently played.
  2. **History fallback**: if no eligible liked-artist candidate exists, use playable
     history tracks deduplicated by provider/source id, ordered by play frequency
     descending, then most recent play, then like count.
  3. **Eligibility**: local files must still exist; cached/online entries must be
     playable in the current runtime (cached or provider available); failed/missing
     tracks are excluded; prefer analyzed tracks on score ties; final tie-break is
     opaque `(provider, source_id)` order.
  4. **No recent repeats**: exclude the last 20 playback history entries, the current
     playback and any currently queued/auto-filled track; skip to the next candidate if
     exclusions remove the top choice; if none remain, do not auto-fill.
- **FR-029 Remove auto-filled track before playback**: While an auto-filled proposal is
  pending and has not started playback/transition, it is removed immediately (with
  audit entry and notification update) when: (a) any host or guest submits a user
  proposal, or (b) a user-added pending track's analysis completes/changes ordering, or
  (c) analysis of another library candidate produces a strictly higher auto-fill score
  while no user proposal is pending. In case (c) the coordinator may replace it with at
  most one better candidate once; in case (a)/(b) it must not re-add until a later empty
  transition after activity. Once the auto-filled track becomes current playback or a
  transition is attached, it is not automatically removed and follows normal skip/host
  moderation rules.
- **FR-030 Auto-fill safety and observability**: Auto-fill never exposes filesystem paths
  to guests, validates candidate provider/source ids, attributes history/audit entries to
  the host identity for transparency, respects skip votes/host removal once playing, and
  exposes a host setting to disable it. Unit/property tests cover determinism, liked
  artist ordering, history fallback, recent exclusion, exactly-one invariant and
  removal-before-playback races.

### Host/Master name and Host label

- **FR-031 Customizable host name and label**: Persist host identity in settings with
  `host_name` (display name, default `"Host"`, trimmed, 1..=MAX_DISPLAY_NAME_CHARS,
  control characters rejected) and `host_label` (short badge label, default `"Host"`,
  trimmed, max 24 characters, empty resets to `"Host"`). The reserved participant id
  remains `host`. Renaming is rejected if another pending/approved participant already
  uses the name (case-insensitive); changing only the label is always allowed.
- **FR-032 Host identity propagation**: Master Settings provides host name and Host label
  fields with validation and live apply. Changes update the PartyService host member and
  display names used by current playback, pending proposals, notifications, audit
  attribution and snapshots, persist to disk, publish snapshot updates to connected
  guests and show a concise confirmation. `PartySnapshot` exposes `host_label` (serde
  default `"Host"`); Master presence, guest join/player pages and the TV screen render
  the configured label/badge with accessible text. Startup loads the persisted identity
  before starting the guest server, falling back to `"Host"` with a notice on invalid or
  conflicting saved values.

### Performance measurement, validation and documentation

- **FR-033 Reproducible benchmarks/scripts**: Add a benchmark script and `just` recipe
  (for example `just bench-library`) that generates a temporary synthetic 1000-file
  library, exercises the real scanner/SQLite/analysis/cache/waveform paths, and emits
  JSON plus a readable summary. It measures cold scan, unchanged incremental rescan,
  change detection, batch write latency, FTS query latency, per-track and cached analysis
  time, waveform BLOB size, database/WAL size, peak RSS and auto-fill selection time.
  Benchmarks are excluded from default check/test gates, are deterministic in fixture
  shape, and results/baselines are documented for before/after comparison.
- **FR-034 Validation and documentation**: Add unit/property/contract tests for all new
  behavior (formats/tags, scan resume/incremental logic, SQLite migrations/FTS/batching,
  export/import/clear cache/stats, power/priority/lazy-model/fingerprint/decode/BLOB,
  auto-fill selection and removal, host identity, queue-empty notification, guest path
  privacy). Update `docs/developer/versions.md` for any added pinned dependencies
  (SQLite/rusqlite bundled FTS5 and any power-monitor dependency), architecture/host
  guides, user docs and i18n strings. Chosen validation order is owned by the lead:
  `just check-rust`, `just test-rust`, `just check-js`, `just test-js`, `just build-web`,
  `just check-docs`, `just check-versions`, then full `just check-all`/`just test-all`
  sequentially.

## Success Criteria

- At least the supported extended formats are scanned, tagged with artist/album/genre/year
  (when present), filtered by those tags and the Liked toggle, and playable through the
  existing pipeline; malformed/unsupported files fail gracefully.
- Re-scanning an unchanged 1000-file library performs no tag re-reads or re-analysis,
  batches database writes, reports resumable progress and completes without blocking the
  UI; interrupted scans/analyses resume after restart.
- Background collection analysis never starts during active playback/low-power/battery
  conditions, yields/requeues correctly when interrupted, uses one analysis job and
  bounded inference threads, and shares lazily loaded ONNX sessions.
- A file is decoded once for analysis/DSP/waveform, waveform BLOB size is `8 + bins`
  bytes (default 136 bytes), and a fingerprint cache hit skips ONNX inference without
  changing analysis output.
- SQLite WAL + FTS5 is the canonical store for collection, history, likes, notifications,
  analyses and waveforms; legacy JSON/sidecars import once without loss; storage
  breakdown, scoped cache clearing, and validated export/import work without deleting user
  music or leaking secrets/paths.
- Empty queue produces one notification; auto-fill adds exactly one eligible track chosen
  by liked artists then history, excludes recent repeats, is removed before playback when
  a user adds/analyses a better track, and never disturbs fairness.
- Host name and Host label persist and appear consistently in Master, guest, TV,
  notifications and audit while rejecting collisions.
- Benchmark script/report exists and shows measured scan/analysis/query/cache/memory
  numbers; targeted checks, `just check-all`, `just test-all`, `just build-web`,
  `just check-docs` and `just check-versions` pass (run by the lead).

## Decisions and Assumptions

- SQLite is bundled through a pinned stable `rusqlite` version with FTS5 enabled; one
  writer prepares batched transactions while WAL allows concurrent reads. All schema
  changes use versioned transactional migrations with backups.
- `lofty` remains the metadata reader; the existing pure-Rust Symphonia + Opus decoder is
  extended with pinned features rather than adding a second decoder stack. Formats the
  decoder cannot handle are skipped rather than pretending to support them.
- Tags are untrusted input: cleaned, bounded and never used as paths or code. No tag
  editing is added.
- Analysis scheduling runs in the Master app orchestration layer using pure priority/
  power policy helpers; `party-analysis` provides shared model registry, single-decode
  output, fingerprint cache and compact waveform encoding.
- Auto-fill selection is pure logic in `party-core`; `party-node` owns the auto-filled
  proposal lifecycle and fairness exclusion; the Master owns trigger/notification/
  candidate-pool I/O. Auto-filled proposals are not placed in the fair scheduler until
  promoted, so user proposals always win and guest fairness is unaffected.
- Export/import covers user library data explicitly listed in FR-012 and excludes
  secrets, tokens, guest session state and audio files. Paths are opt-in.
- Default auto-fill and pause-on-battery settings are enabled; hosts can disable either
  in Settings. Existing queue behavior, skip votes and guest authority boundaries remain
  unchanged.
- Benchmark fixtures are generated at runtime in temporary directories; no large binary
  fixtures are committed.

## Out of Scope

- Editing/writing audio tags or modifying files in user music folders.
- Cloud sync, guest library browsing, or exposing host filesystem paths to guests.
- Supporting audio formats outside the pinned Symphonia/Opus decoder capabilities
  (for example WavPack, Monkey's Audio, WMA, DSF) or video playback.
- Replacing the existing Auto-DJ/DSP transition engine (spec 023) or the shared UI
  component migration (spec 024).
- Changing the party display name or mDNS/network naming rules; only host display name
  and Host badge label are customizable here.
- Android SAF content-URI library integration (owned by spec 020).
