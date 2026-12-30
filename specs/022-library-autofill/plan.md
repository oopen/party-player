# Implementation Plan: Local Library, Low-Priority Analysis, Storage and Auto-Fill

**Branch**: `feature/022-library-autofill` | **Date**: 2026-12-29 |
**Spec**: [spec.md](spec.md)

## Technical Context

- **Master backend** (`apps/master/src-tauri/src/`):
  - `lib.rs`: Tauri commands/state, analysis lanes, waveform handling, playback
    controller, history/likes/notifications persistence, collection commands, settings.
  - `collection.rs`: current JSON index, scanner, tag extraction via `lofty`, analysis
    jobs, snapshots.
  - New modules (kept out of the oversized `lib.rs`): `db.rs` (SQLite connection,
    migrations, FTS, batched writer, storage stats, cache clear, export/import) and
    `library.rs`/`power.rs` (query DTOs and power monitor glue) as needed.
- **Analysis/media crates**:
  - `crates/party-analysis/src/{lib.rs,audio.rs,scheduling.rs,reccobeats.rs}`: shared
    ONNX model registry, lazy loading, fingerprint inference cache, single decode pass
    producing DSP + waveform, compact waveform codec, cancellable/priority-aware work.
  - `crates/party-audio/src/{lib.rs,playback.rs}`: decoder/format feature enablement;
    unified decode output reused by waveform and analysis; keep existing playback API
    and tests compatible.
- **Domain/orchestration**:
  - `crates/party-core/src/`: new pure `autofill` selector/scoring module,
    notification category/preferences extension, pure policy helpers/tests.
  - `crates/party-node/src/service.rs`: auto-fill proposal lifecycle, user-priority
    promotion, snapshot `auto_filled`/`host_label`, host rename/label, audit entries,
    fairness exclusion tests.
- **Server/guest surfaces**:
  - `crates/party-server/src/{state.rs,http.rs,guest/index.html,guest/screen.html}`:
    expose `host_label` from snapshot; render configured Host badge; keep guest privacy
    unchanged (no local paths).
- **Master frontend**:
  - `apps/master/src/lib/api.ts`: DTOs, new commands/events, query/filter contracts.
  - `apps/master/src/routes/+page.svelte`: Sounds tag filters + Liked toggle +
    pagination, Settings storage/host/analysis/auto-fill controls, notification
    preferences.
- **Dependencies**:
  - Add direct pinned `rusqlite = "=0.44.0"` (already resolved transitively in the
    lockfile) with bundled SQLite and FTS5 enabled; verify `PRAGMA compile_options`
    includes `ENABLE_FTS5` in tests. Document SQLite/rusqlite in
    `docs/developer/versions.md` (licences: SQLite public domain, rusqlite MIT).
  - `lofty` 0.26.0 stays; extend metadata reads (no new dependency).
  - Add pinned Symphonia features (MP3, AAC, ALAC, FLAC, Vorbis, PCM, ADPCM, ISOMP4,
    RIFF/WAV, CAF, OGG, MKV/WebM) on the existing `=0.6.1` workspace dependency and
    verify each format with fixture tests.
  - Power-state detection uses the existing Android native bridge for
    `PowerManager`/`BatteryManager` and a best-effort desktop path; if a stable
    battery crate is needed, pin it, verify its licence/sources and record it in
    `docs/developer/versions.md` (no alpha/beta/RC).
  - No new JS dependencies; no new model downloads/URLs.

## Design

### 1. SQLite storage layer (`db.rs`)

- Open `<app-data>/party-player.db` with:
  `PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;`
  `PRAGMA busy_timeout=5000; PRAGMA wal_autocheckpoint=1000;`.
- Schema migrations table (`schema_migrations(version, applied_at_secs)`) or
  `PRAGMA user_version`; each migration runs in a transaction after a pre-migration
  backup copy/SQLite backup. Startup:
  1. open/create DB and run migrations;
  2. if first migration and legacy JSON files exist, transactionally import
     `collection.json`, `history.json`, `likes.json`, `notifications.json` and app-data
     `analysis/*.analysis.v1` sidecars (validate sizes/versions, cap rows, preserve
     `source_id` and opaque ids), set `legacy_imported_v1`, leave legacy files intact;
  3. migrate valid app-managed waveform sidecars only if present (read JSON
     `WaveformSidecar` v3/v4, encode BLOB, then remove legacy file);
  4. hydrate in-memory mirrors (history/likes/notifications) and enqueue pending
     analysis/scan work.
  - Corrupt/incompatible DB: rename to `party-player.db.corrupt-<timestamp>`, create a
    fresh DB, re-import legacy files if present, emit a host notice.
- Schema v1 (tables and key columns):
  - `folders(id TEXT PK, path TEXT UNIQUE NOT NULL, name TEXT NOT NULL,
    added_at_secs INTEGER NOT NULL, last_scanned_secs INTEGER,
    scan_state TEXT NOT NULL DEFAULT 'idle', scan_checkpoint TEXT)` — path is
    host-only.
  - `tracks(source_id TEXT PK, folder_id TEXT NOT NULL REFERENCES folders(id) ON DELETE
    CASCADE, path TEXT NOT NULL, file_name TEXT NOT NULL, title TEXT NOT NULL,
    artist TEXT, album TEXT, album_artist TEXT, genre TEXT, year INTEGER,
    track_number INTEGER, disc_number INTEGER, container_format TEXT,
    duration_secs REAL, file_size INTEGER NOT NULL, modified_secs INTEGER NOT NULL,
    added_at_secs INTEGER NOT NULL, analysis_state TEXT NOT NULL DEFAULT 'pending',
    analysis_error TEXT, analyzed_at_secs INTEGER)` plus indexes on `folder_id`,
    `artist`, `album`, `genre`, `year`, `analysis_state`.
  - `history(id TEXT PK, played_at_secs INTEGER NOT NULL, playback_id TEXT NOT NULL,
    round INTEGER NOT NULL, participant TEXT NOT NULL, display_name TEXT,
    title TEXT NOT NULL, provider TEXT NOT NULL, source_id TEXT NOT NULL,
    artist TEXT, cached INTEGER NOT NULL, outcome TEXT NOT NULL, liked INTEGER NOT NULL,
    like_count INTEGER NOT NULL, skip_yes INTEGER, skip_no INTEGER,
    skip_eligible INTEGER)`; indexes `(played_at_secs DESC)`,
    `(provider, source_id)`; trim to 500 newest in same transaction.
  - `likes(provider TEXT NOT NULL, source_id TEXT NOT NULL, participant TEXT NOT NULL,
    created_at_secs INTEGER NOT NULL, PRIMARY KEY(provider, source_id, participant))`.
  - `notifications(id TEXT PK, event_id INTEGER, category TEXT, kind TEXT, group_key TEXT,
    title TEXT, detail TEXT, tone TEXT, timestamp_secs INTEGER, read INTEGER,
    count INTEGER, muted INTEGER)`; trim to 100.
  - `analyses(provider TEXT NOT NULL, source_id TEXT NOT NULL, file_size INTEGER NOT NULL,
    models_version TEXT NOT NULL, fingerprint TEXT, duration_secs REAL, bpm REAL,
    key_camelot TEXT, musical_key TEXT, confidence REAL, source TEXT,
    data_json TEXT NOT NULL, updated_at_secs INTEGER NOT NULL,
    PRIMARY KEY(provider, source_id))`.
  - `waveforms(provider TEXT NOT NULL, source_id TEXT NOT NULL, file_size INTEGER NOT NULL,
    waveform_version INTEGER NOT NULL, bins INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL, peaks BLOB NOT NULL, updated_at_secs INTEGER NOT NULL,
    PRIMARY KEY(provider, source_id))`.
  - `inference_cache(fingerprint TEXT NOT NULL, stage TEXT NOT NULL,
    model_version TEXT NOT NULL, params_hash TEXT NOT NULL, output_blob BLOB NOT NULL,
    size_bytes INTEGER NOT NULL, created_at_secs INTEGER NOT NULL,
    last_used_secs INTEGER NOT NULL,
    PRIMARY KEY(fingerprint, stage, model_version, params_hash))` with LRU pruning
    (e.g. 64 MiB cap, configurable const).
  - `analysis_jobs(source_id TEXT PK, priority INTEGER NOT NULL, force INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0, enqueued_at_secs INTEGER NOT NULL)` and
    `scan_jobs(folder_id TEXT PK, checkpoint TEXT, updated_at_secs INTEGER)` (or
    folder checkpoint columns) for resume.
- FTS5 virtual tables:
  - `collection_fts(source_id UNINDEXED, title, artist, album, album_artist, genre,
    year, file_name, folder_name, style_tags, tokenize='unicode61 remove_diacritics 2')`
    synchronized explicitly on track insert/update/delete and analysis tag updates.
  - `history_fts(id UNINDEXED, title, artist, display_name, outcome, tokenize=...)`.
  - `notifications_fts(id UNINDEXED, title, detail, tokenize=...)`.
  - `analysis_fts(provider UNINDEXED, source_id UNINDEXED, style_tags, source,
    tokenize=...)` (or reuse style tags in `collection_fts`; ensure analyses searchable
    by style tags/source).
  - Query builder: split free text into quoted prefix tokens; strip/escape `"`, `*`,
    `(`, `)`, `:`, `^`, `OR`/`NEAR` operators; use `ORDER BY rank`/deterministic
    secondary keys; fallback to `LIKE '%escaped%'` for <2 chars or FTS errors.
- Batched writer:
  - `Db` exposes read queries via WAL connections and writes through a mutexed writer
    connection or a dedicated writer thread/channel. Scan batches run one transaction
    per ≤250 files (`INSERT ... ON CONFLICT DO UPDATE`, delete removed, FTS sync,
    enqueue jobs); history/likes/notifications mark dirty and flush every 250 ms or
    200 rows via `spawn_blocking`/writer thread; `flush()` runs on export/shutdown and
    executes `PRAGMA wal_checkpoint(TRUNCATE)` on exit. Analyze/scan workers never hold
    the DB mutex across file I/O.
- Storage stats/clear cache/export/import:
  - `get_storage_stats` walks app cache/data dirs with bounded depth and reads SQL
    `SUM(LENGTH(...))`/row counts for DB tables; returns categories + total + optional
    free space.
  - `clear_cache(scope)` handles `audio`, `thumbnails`, `lyrics`, `models`, `analyses`,
    `waveforms`, `inference_cache`, `all_derived`; DB deletes run in transactions and
    reset collection analysis states/FTS rows as needed; audio cache prune removes
    matching cache rows and updates DTO/history cached flags; never touches folder
    paths or user files.
  - Export/import DTO v1 JSON (`format_version`, `exported_at_secs`, `app_version`,
    `include_paths`, `collection.folders[]/tracks[]`, `analyses[]`, `history[]`,
    `likes[]`, `notifications[]`); bounded read (e.g. 64 MiB), field limits, no
    tokens/sessions/settings/audio/waveform/inference cache; import validates,
    dedupes/merges (likes union, history by id, notifications bounded) or replaces in
    one transaction, reindexes FTS, revalidates local paths/folders when present.
    Commands use native save/open dialogs (`tauri-plugin-dialog`, host-only IPC).

### 2. Collection manager: tags, incremental batched scan and queries (`collection.rs`)

- `TrackTags { title, artist, album, album_artist, genre, year, track_number,
  disc_number, duration_secs, container_format }`; `probe_audio_metadata(path)` uses
  `lofty::read_from_path` behind `catch_unwind`, reads `primary_tag`/`first_tag`
  accessors and `properties().duration()`, cleans/bounds strings, validates year
  `1000..=2999` and positive numbers, falls back to filename parsing. Do not write tags.
- `AUDIO_EXTENSIONS` updated per FR-001; scanning keeps hidden/symlink/sidecar/size
  filtering and canonical path hashing (`SHA-256("file:" + canonical_path)`, 32 hex
  chars) so source ids stay opaque/stable.
- Incremental scan algorithm:
  1. Walk folders off-lock in low-priority batches; collect `(canonical_path, size,
     mtime)` metadata first (no tag reads).
  2. Load existing track index into `HashMap<source_id, TrackRecord>` (and path map);
     compare size + mtime (seconds; tolerate filesystems with second resolution by
     also comparing nanoseconds where available or forcing re-probe when equal? Keep
     size/mtime equality rule).
  3. Process files in batches ≤250: for new/changed/missing-metadata call
     `probe_audio_metadata` (off-lock), upsert rows, update FTS, enqueue analysis jobs
     for new/changed/needing-analysis tracks; reuse tags/analysis for unchanged files.
  4. Delete tracks no longer present under the folder (respect ancestor-claim/dedupe
     rules), cancel their queued jobs, delete analyses/waveforms/jobs/inference refs
     and legacy app-data sidecars.
  5. Persist scan checkpoint `(next path/batch, phase)` per batch; on startup resume
     interrupted folder scans from checkpoint, re-walking cheaply to validate deleted
     files. Emit throttled progress/revision events (e.g. at most every 5% or 250 ms).
- Collection query API:
  - `CollectionQueryDto { query, origin, liked_only, style, artist, album, genre,
    year_from, year_to, sort, limit (default 100, max 500), offset/cursor }` returns
    `CollectionPageDto { items, total, revision }`; joins `tracks`, `likes`, `analyses`,
    waveform availability and folder names; FTS5 for text with LIKE fallback; stable
    deterministic tie-breaks; host-only.
  - Keep `get_collection` folder/summary DTO and add page query command for Sounds;
    emit `party://collection` with a revision/summary payload on changes instead of
    serializing all tracks for every progress tick.
  - `track_info`, `path_for_source`, `duration_for_source`, `analysis_active` read DB
    with in-memory job/progress cache; local playback resolution unchanged.

### 3. Low-priority analysis scheduling, power and resume

- New orchestration policy in Master `lib.rs` (pure helper functions/structs unit-tested):
  - Priority enum: `ForegroundQueue` (current/next/pending queue analysis),
    `ManualReanalysis` (explicit user reanalyze), `BackgroundDiscovery` (automatic
    collection analysis). Persistent `analysis_jobs.priority`.
  - One active analysis lane (existing `ANALYSIS_LANE_COUNT = 1`) remains; ONNX pool
    bounded by existing `inference_thread_count()` (1 Android, ≤2 desktop, leaves a
    core free). Collection background jobs only start when: runtime/party state allows,
    `!playback_active`, `!background_analysis_paused_by_power`, no foreground candidate
    is waiting, and cooldown elapsed.
  - `playback_active(state)` = audio playing/loading/preparing/seeking or transition
    active. When foreground work appears or playback starts during a background job,
    set its cancel flag; decode/inference loops check cancel between chunks; on
    `ANALYSIS_CANCELLED_ERROR` requeue the job at front with same priority/force and
    never call `finish_job`/cache write. Add a short cooldown (e.g. 500-1000 ms) after
    each completed background job and throttle progress updates.
- Power monitor (`power.rs`/native bridge):
  - `PowerState { on_battery: bool, charging: bool, low_battery: bool, power_saver: bool }`
    with `unknown` defaults false; Android native callbacks polled/cached in state
    (`PowerManager.isPowerSaveMode`, `BatteryManager` sticky battery/charging state);
    desktop best-effort (`/sys/class/power_supply` on Linux, platform APIs/optional
    pinned stable battery crate on Windows/macOS; failures => unknown).
  - Setting `pause_analysis_on_battery` (default true) in `AppSettings`; background
    jobs pause/requeue when low battery/power saver or on battery below threshold
    (e.g. ≤20% and not charging); foreground queue analysis unaffected.
  - Model warmup becomes optional: skip at startup when playback active/low power, or
    run lazily on first foreground analysis.
- Persistent job queue:
  - SQLite `analysis_jobs` mirrored by in-memory queue; `configure` resumes pending/
    analyzing rows (analyzing resets to pending) in priority order; startup scan jobs
    resume first. Backoff/retry uses existing `analysis_retry` logic; stale/missing
    files mark failed; `reanalyze` bumps priority/force and clears caches for those
    tracks.

### 4. Shared lazy ONNX, fingerprint cache and single decode

- `crates/party-analysis`:
  - `SharedModels` registry keyed by `(models_dir, models_version)` holding lazily
    loaded `BeatEngine`/PANNs `RtenModel` behind `OnceLock`/`Mutex` (or a `ModelPool`
    if BeatThis needs exclusive `&mut` streaming); `ensure_models` moves into the
    registry and validates checksums once. `AnalysisEngine` holds `Arc<SharedModels>`
    instead of private model fields; `set_models_dir` switches registry key/resets
    lazily. Single inference execution semaphore/serialization across lanes; failed
    load stored as error, not retried per track.
  - Single decode: extend `audio.rs` with a `DecodedAudio`/streaming collector that in
    one pass produces the existing bounded windows (head/tail/style 32k + 22.05k),
    energy curve, RMS/peak, measured duration and 128-bin waveform peaks. For Opus use
    the unified streaming path with cancellation; keep the existing `load_bounded_audio*`
    wrappers where tests depend on them. `analyze_file_with_options` calls this single
    decode and emits waveform result via a callback/return bundle
    (`AnalysisOutcome { data, waveform: Option<WaveformAnalysis> }` or explicit
    `analyze_with_waveform` method) so one decode feeds both.
  - Fingerprint: hash decoded normalized PCM (or a deterministic streaming digest of
    the decoded 32k mono samples) + duration + decoder/window configuration; include
    `models_version` and stage parameter hash in cache key. Cache rhythm/style stage
    outputs as serialized small blobs (`bincode`? prefer existing serde_json/binary
    bounded format; `serde_json` with version/flags) in SQLite via a cache trait/callback
    passed from Master (party-analysis does not open SQLite itself). Check cache before
    running ONNX; write only after successful stage completion; `force` bypasses full
    track sidecar but still uses inference cache unless explicitly invalidated? Decision:
    manual reanalysis bypasses track cache but reuses inference cache when fingerprint
    matches; clear analysis/inference cache invalidates.
  - Waveform BLOB codec (`waveform.rs`):
    `encode_waveform_blob(peaks: &[f32], duration_secs: f64) -> Result<Vec<u8>>` and
    `decode_waveform_blob(blob: &[u8], expected_file_size: u64) -> Option<...>`
    with format `[version=1 u8][bins u16 LE][duration_ms u32 LE][bins u8]`;
    quantize `round(clamp(0..1)*255)`; validate bins 16..=512, finite duration > 0,
    header length, not-all-zero rule; unit tests roundtrip/bounds/corrupt/truncated.
- Master waveform path (`lib.rs`):
  - `load_or_compute_waveform` first reads `waveforms` row (validate file_size/version)
    and migrates/reads legacy sidecar; on compute call unified decoder, store BLOB in
    SQLite (and keep app-managed cache sidecar cleanup); never write into local user
    folders. `cached_sidecar_duration` prefers DB analysis/waveform rows.
  - Analysis finish writes analysis row + waveform BLOB in the same transaction where
    possible; energy-curve fallback waveform is stored only when valid and marked as
    fallback if needed; stale rows cleaned on file change/cache prune.

### 5. Master persistence, history, likes, notifications and collection wiring

- Replace JSON persistence helpers with DB-backed batches while keeping in-memory
  mirrors and DTO/event contracts:
  - `history.json` load/save -> startup hydrate from SQLite (plus legacy import),
    `sync_history_state` marks dirty rows and schedules batched coalesced flush
    (immediate flush on export/shutdown/tests); `get_history` still returns hydrated
    cached flags.
  - `likes.json` -> SQLite likes table + in-memory `BTreeMap` mirror; `sync_likes_state`
    diffs and writes batched; history like counts updated in same transaction.
    Add host command `toggle_track_like(provider, source_id)` (or reuse service action
    with validation for local/cached tracks) for Sounds rows; `toggle_current_like`
    keeps working.
  - `notifications.json` -> SQLite table; `NotificationStore` syncs changes via
    coalesced batch; preferences/category extended with `Queue` (default enabled) and
    `NotificationPreferences` serde defaults; add local notification insertion helper
    for queue-empty/auto-fill messages.
  - Collection `configure(db, ...)` now builds DB-backed manager; legacy
    `collection.json` import as described; progress stays in memory; finish updates DB
    + FTS + dependent caches transactionally.
  - `AppState::new`/setup order: configure DB (app data dir), load settings, apply host
    identity, hydrate mirrors, configure collection/analysis cache callbacks, resume
    jobs/scans, start loops/guest server. Keep `AppState` fields needed by tests but
    switch paths for DB/file tests to temp DB helpers.

### 6. Auto-fill selection and party lifecycle

- `party-core/src/autofill.rs` (pure, property-tested):
  - Inputs: candidate list (`provider`, `source_id`, `title`, `artist`, `playable`,
    `analysis_confidence`, `analysis_state`), likes map (`(provider, source_id) ->
    liker count / target likes` and known artist metadata), history entries
    (`provider`, `source_id`, played_at/count), current/pending keys, `recent_window`
    const 20, `auto_fill_enabled`.
  - Output: `Option<AutoFillChoice { provider, source_id, title, artist, score_reason }>`;
    deterministic tiers per FR-028; ignore non-playable/failed/current/pending/recent
    tracks; tie-break `(provider, source_id)`. Helpers
    `is_recent_repeat`, `liked_artist_scores`, `history_scores`,
    `should_remove_before_playback(pending_auto, user_submitted, better_analysis)` to
    keep lifecycle rules pure and testable. Proptests: never recent/current/pending,
    deterministic permutation invariance, exactly-one selection, liked-artist priority,
    history fallback.
- `crates/party-node/src/service.rs`:
  - Add `auto_fill: Option<AutoFillProposal>` separate from the fair scheduler (so
    auto-fill never consumes/alters host/guest fairness turns). `AutoFillProposal`
    stores proposal id, title, provider, source_id, artist, round (current/next
    display), created_at.
  - Methods: `set_auto_fill(...)` (replaces/removes any existing pending auto-fill,
    validates ids/title, records `AuditEvent::AutoFillAdded`), `remove_auto_fill(reason)`
    (audit `AutoFillRemoved`), `has_pending_user_proposal()`, `auto_fill_pending()`;
    `submit_external_proposal*`/proposal submission paths remove pending auto-fill
    before/after successful user submit (via Master orchestration or service hook) and
    set a `suppress_auto_fill_until_activity` guard so no immediate re-add.
  - `auto_advance`: if user scheduler has a next turn, promote it and drop auto-fill if
    still pending (should already be removed); if scheduler is empty and pending
    auto-fill exists, promote it via synthesized turn (history entry with host
    identity/display name, `PlaybackState.auto_filled = true`), snapshot exposes
    `pending_proposals` with auto-fill last and `auto_filled: true`, and
    `current_playback.auto_filled`. `mark_playback_completed` skips
    `record_play_completed` when auto-filled. `remove_pending_proposal` can remove
    auto-fill id; skip vote only applies once current playback exists.
  - Snapshot DTO additions (serde defaults for compatibility): `PendingProposalView.auto_filled:
    bool`, `PlaybackView.auto_filled: bool`, `PartySnapshot.host_label: String`.
- Master orchestration (`lib.rs` controller/advance helpers):
  - Detect transition-to-empty: after `auto_advance`/complete/fail/skip/remove/start when
    snapshot has no current playback and no pending proposals; guard by
    `last_empty_generation`/idle marker so monitor ticks emit once; add audit/notification.
  - Build candidate pool from SQLite: available folder tracks (path exists), cached
    provider tracks, history entries with playable provider/cached state; join likes
    and analysis summaries; call pure selector; on choice call
    `party.set_auto_fill(...)` and publish snapshot + notification; if disabled or no
    candidate, notify queue empty only.
  - Hook removal before playback:
    - all user submit paths (guest via server→service, host `host_add_track`, and any
      other service submit) mark user activity and remove pending auto-fill (service
      hook or Master wrapper after successful submit; prefer service so guest/listener
      path is covered atomically).
    - analysis completion handler: if a pending auto-filled proposal exists and a user
      pending track's analysis updated or a different library candidate outranks it
      per selector, remove auto-fill; if still empty and no user proposal and this was
      purely a better library candidate, optionally run one replacement selection;
      otherwise set guard so no loop.
    - controller checks auto-fill validity immediately before starting playback; never
      remove once active/transition attached.
  - Notification: add `NotificationCategory::Queue` (party-core notifications enum +
    preferences serde default true + UI toggle/strings), insert master notification
    with group key/dedupe per empty transition; respect master mute for toast while
    storing history per existing rules.

### 7. Host identity

- `AppSettings` gains `host_name: String` (default `"Host"`, serde default) and
  `host_label: String` (default `"Host"`, serde default); Settings UI fields in a new
  Host section; validates trimmed non-control bounds.
- `PartyService` adds `set_host_display_name(&mut self, name)` (requires host created;
  validates length/empty fallback `"Host"`); rejects case-insensitive collision with
  pending/approved members other than host; updates lobby approved member display name,
  `display_names` and `host` identity. Add `set_host_label(&mut self, label)` (trim,
  bound 24, empty => `"Host"`), snapshot `host_label`.
- Master setup loads settings, calls `configure_host_identity(&state, host_name,
  host_label)` before starting guest server (current `ensure_host_member("Host")` in
  `AppState::new` uses default, then setup renames if configured; log/notice on invalid
  fallback). New Tauri command `set_host_identity(host_name, host_label)` validates
  both atomically, applies via service, persists settings, updates `host_participant`
  display flows, publishes snapshot/runtime and notifies guests; error messages are
  concise English.
- Guest/server/TV: `PartySnapshot.host_label` serialized to guest snapshots; replace
  hardcoded `"Host"` badge text in `guest/index.html` (participant list + host badge)
  and screen/Master presence with snapshot label (fallback `"Host"`); keep aria/title
  accessible; no behavior change to authorization (participant id stays `host`).
  Notifications/audit already use display names from service; tests confirm renamed
  name appears in actor labels and history.

### 8. Master UI: Sounds, Settings, Notifications

- `api.ts`: add `CollectionTrack` fields (`album`, `album_artist`, `genre`, `year`,
  `track_number`, `disc_number`, `liked`, `like_count`, `format`, `waveform_available`),
  `CollectionPage`, `CollectionQuery`, `StorageStats`, export/import/clear commands,
  host identity command, `toggleTrackLike`, extended `AppSettings` (host identity,
  auto-fill, pause-on-battery), notification `queue` category, snapshot `host_label`
  and `auto_filled` flags.
- Sounds (`+page.svelte`):
  - Replace client-side full-array filtering with server query command (debounced
    search, filter changes reset page; "Load more" button/sentinel; result/total
    counts; preserve playing/queued/per-row busy state).
  - Add Liked toggle + row like button, artist/album/genre/year selects (year range or
    bounded list/decade), existing origin/style/sort; active filter chips/clear-all;
    show album/year/genre/format metadata; responsive grid/controls; accessible labels
    and announcements; strings externalized English.
  - Keep analysis progress display and reanalyze/queue actions; refresh on
    `party://collection` revision events and after mutations.
- Settings:
  - Host section (name + label inputs, Save, helper text, disabled busy state).
  - Analysis section (pause on battery/low power toggle + live power status text if
    available; explain foreground priority).
  - Storage & cache section: storage breakdown rows (sizes formatted), refresh, clear
    cache scope buttons with confirmation dialog, export data button (save dialog,
    include-paths checkbox default off) and import data button (open dialog, merge/
    replace confirmation) with success/error toasts.
  - Auto-fill toggle and queue notification preference; update notification
    preferences UI/types for new `queue` category.
- Guest/TV markup updates only for host label rendering (full redesign is spec 024).

### 9. Benchmarks, docs and validation

- Add `scripts/bench-library.mjs` (or `.sh` using existing scripts style) plus
  `just bench-library` recipe: creates a temp folder with 1000 synthetic audio files
  (valid WAV generated in-script and copies of small existing fixtures for other
  formats), runs a dedicated ignored Rust benchmark harness/helper (for example an
  ignored integration test/bin built via just) measuring:
  - cold scan 1000 files (ms), unchanged incremental rescan (ms), one-file change
    detection (ms);
  - SQLite batch write throughput, DB/WAL size, FTS query p50/p95;
  - analysis time per short fixture cold, ONNX inference cache hit time, waveform BLOB
    size and encode/decode timing;
  - auto-fill selection latency; peak process RSS (from `/proc/self/status` or OS
    equivalent).
  - Writes `build/bench/library-<timestamp>.json` and a Markdown table to stdout;
    supports `--quick`; not part of default check/test recipes. Document how to run
    and baseline results in `docs/developer/` (e.g. update architecture/performance
    notes; no absolute local paths).
- Update `docs/developer/versions.md` (SQLite/rusqlite features/licence, Symphonia
  features, optional power dependency), `docs/developer/architecture.md` (storage,
  analysis priority/decode/model cache, auto-fill flow), host/user guides (library
  formats/tags/filters, storage/cache/export/import, host identity, auto-fill,
  notification category), API docs/types contract tests.
- Validation sequence (lead only, sequential with lock/nice): `just check-rust`,
  `just test-rust`, `just check-js`, `just test-js`, `just build-web`,
  `just check-docs`, `just check-versions`, `just bench-library` (optionally on
  reference machine and record numbers), then full `just check-all`/`just test-all`.
  Sub-agents implementing Wave 3 do not build/test; backend/frontend DTOs are frozen
  before parallel work, and files stay disjoint (`crates/**` + `apps/master/src-tauri/**`
  backend; `apps/master/src/**` frontend; `crates/party-server/src/guest/**` only host
  label touch-up).

## Risks and Mitigations

- **SQLite on Android/desktop**: bundled SQLite size/binary compatibility; verify
  FTS5 compile option and Android build via lead; fallback LIKE queries if FTS5
  unavailable, though build must enable it.
- **Migration data loss**: transactional import with markers, pre-migration backup,
  retained legacy files, corrupt-DB quarantine + fresh import; tests cover empty DB,
  legacy JSON, interrupted migrations and re-open idempotency.
- **Decode format coverage**: enabling Symphonia features may increase binary size and
  expose malformed-file panics; fixture tests + `catch_unwind` at metadata probe and
  existing decode error handling; formats not actually decodable are excluded from the
  extension list.
- **Analysis priority regressions**: shared models/single inference budget could block
  foreground work if background holds lock; ensure background cancels before inference/
  decode, cache callbacks never hold DB lock during decode, and add tests with fake
  pause/power state.
- **Fingerprint cost/accuracy**: hashing full PCM adds slight CPU; use streaming
  digest during the single decode pass (no second pass), version/params invalidation
  tests; cache misses fall back safely to inference.
- **Auto-fill races/loops**: service-level removal on user submit and idle guard prevent
  repeated add/remove; pure selector proptests + controller tests with simulated
  completion/submit/analysis events; auto-fill never modifies user proposals.
- **UI regressions**: server-side pagination must preserve existing queue/playing state,
  filters and mobile layout; keep existing client fallback path until contract tests
  pass; lead visual review before merge.
- **Host rename collisions**: validate before mutating service/settings; atomic apply
  of name+label; preserve `host` id and guest visibility via snapshot; startup fallback
  notice for invalid saved values.
