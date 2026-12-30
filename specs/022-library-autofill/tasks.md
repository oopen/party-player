# Tasks: Local Library, Low-Priority Analysis, Storage and Auto-Fill

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (benchmark harness and SAF analysis pending)
## Wave 0 — Spec contract

- [x] T001 Create `specs/022-library-autofill/{spec.md,plan.md,tasks.md}` with
  backend/frontend contracts, decisions and validation plan (lead review freezes DTOs).

## Dependencies and storage foundation

- [x] T002 Add pinned direct `rusqlite` dependency with bundled SQLite/FTS5 (verify
  `ENABLE_FTS5`), extend pinned Symphonia decoder features for FR-001 formats, and
  document versions/licences/sources in `docs/developer/versions.md`; confirm no new JS
  dependencies.
- [x] T003 Implement `db.rs` SQLite layer: WAL pragmas, migrations table/schema v1,
  read/write connections, pre-migration backup, corrupt-DB quarantine + fresh import
  path, graceful shutdown flush/checkpoint; tests for fresh/open/reopen/corrupt cases.
- [x] T004 Implement transactional one-time legacy import from `collection.json`,
  `history.json`, `likes.json`, `notifications.json`, app-data analysis sidecars and
  app-managed waveform sidecars with validation, bounds, idempotency marker and retained
  backups; tests for populated legacy data, missing/corrupt files and repeated startup.
- [x] T005 Implement FTS5 virtual tables and sync helpers for collection (including tags
  and analysis style tags), history, notifications and analyses; escaped/prefix query
  builder with LIKE fallback; tests for diacritics, operators, short queries and
  insert/update/delete consistency.
- [x] T006 Implement batched writer/coalescing (≤250-row scan transactions, 250 ms/200-row
  history/likes/notification batches, progress never persisted per tick, prepared
  statements, flush API); tests for batching, ordering, crash-safe transactions and
  concurrent WAL reads.
- [x] T007 Implement storage stats, scoped cache clearing (`audio`, `thumbnails`,
  `lyrics`, `models`, `analyses`, `waveforms`, `inference_cache`, `all_derived`) and
  export/import v1 commands with native dialogs, bounded/validated JSON, merge/replace
  modes, path opt-in, FTS reindex and no secrets/audio/file deletion; unit + roundtrip
  tests.
- [x] T008 Rewire Master `lib.rs` history, likes, notifications and collection
  persistence to SQLite/in-memory mirrors with batched writes, keeping existing DTOs,
  events and caps; add temporary-DB test helpers and update persistence tests.
- [x] T009 Add host-only `toggle_track_like(provider, source_id)` command and SQLite
  liked/like-count joins for collection/history; tests for host/guest like visibility,
  unlike cleanup and history count sync.

## Collection formats, tags, scan and queries

- [x] T010 Extend `AUDIO_EXTENSIONS` and tag probing in `collection.rs` (`lofty` title,
  artist, album, album_artist, genre, year, track/disc numbers, duration, container
  format) with sanitization/bounds/filename fallback and no tag writes; add format/tag
  fixtures and tests (including malformed files).
- [x] T011 Implement mtime+size incremental scanning with persisted checkpoints,
  unchanged-track reuse, changed-file invalidation, removed-file cleanup, nested-folder
  dedupe/ancestor rules and throttled progress; tests prove unchanged rescans do not
  re-probe tags and interrupted scans resume.
- [x] T012 Implement batched/off-lock scanning and `CollectionQueryDto` paginated
  filtered/sorted query command (FTS search, origin, style, artist, album, genre, year,
  liked, pagination) plus thin collection revision/summary events; tests for filter
  combinations, bounds, deterministic ordering and no paths in guest DTOs.
- [x] T013 Populate folder scan checkpoints/resume state in DB and wire startup resume
  for scans and analysis jobs; tests for restart after partial batch and deleted/renamed
  files.

## Low-priority analysis, power and resume

- [x] T014 Implement analysis priority classes (foreground queue > manual reanalysis >
  background discovery), persistent job priority, playback-active pause/yield with
  cooperative cancel and requeue preserving priority/force, and inter-job cooldown;
  tests with fake playback/foreground toggles and cancellation persistence guards.
- [x] T015 Implement platform power-state abstraction (Android `PowerManager`/
  `BatteryManager` via native bridge, best-effort desktop signals, unknown defaults) and
  `pause_analysis_on_battery` setting; pause background jobs on low battery/power saver,
  keep foreground available, skip optional startup warmup; tests for policy matrix.
- [x] T016 Resume/failure handling: hydrate persisted jobs on startup, backoff/retry
  caps, stale/missing file failure, force reanalyze priority and cache invalidation;
  tests for startup resume, retry bounds and cancelled-job non-persistence.

## Shared ONNX, single decode, inference cache and waveform BLOBs

- [x] T017 Refactor `party-analysis` to a shared lazy model registry keyed by models dir
  + model version (single Beat This!/PANNs session set, checksum validation once,
  non-fatal errors, lazy reset, serialized inference budget); update Master engine
  configuration/warmup; tests for single load, shared reuse, reset and load failure.
- [x] T018 Implement deterministic audio fingerprint + per-stage inference cache
  (rhythm/style keys include fingerprint, model version, params hash) with SQLite cache
  callback in Master, completed-only writes, LRU size cap and clear-cache integration;
  tests for hit/miss, latency/no-inference hit, cancellation/failure no-write, version
  invalidation and eviction.
- [x] T019 Implement unified single decode in `party-analysis` (`audio.rs`) producing
  analysis windows/DSP, measured duration and 128-bin waveform peaks in one streaming
  pass for all FR-001 formats (Opus path unified), with cancellation between chunks and
  backwards-compatible wrappers; tests include format fixtures and decode-once
  assertions.
- [x] T020 Implement compact waveform BLOB codec (`<u8 version><u16 bins><u32
  duration_ms><bins u8>`, default 136 bytes, validation/quantization) in
  `party-analysis`; tests for roundtrip, bounds, determinism, truncated/corrupt/stale
  input and BLOB size.
- [x] T021 Wire Master waveform/analysis path: store analysis + waveform BLOB in SQLite,
  migrate/read legacy sidecars without writing user folders, clean stale rows on file
  change/cache prune, use unified decoder for on-demand foreground waveform; update
  existing waveform/sidecar tests.
- [x] T022 Store full `TrackAnalysisData` + summary columns in `analyses` table, join
  into collection/queue/Auto-DJ features without sidecar writes, and preserve
  migration/export compatibility; tests for roundtrip, validation and feature loading.

## Auto-fill, queue-empty notification and host identity

- [x] T023 Add pure `party-core` auto-fill selector/scoring: liked-artist tier (likes,
  likers, track likes, analysis confidence, recency), history fallback (frequency,
  recency, likes), playability/current/pending/recent-window(20) exclusions,
  deterministic tie-breaks and pre-playback removal predicate; property tests for all
  invariants and permutation determinism.
- [x] T024 Add `party-node` pending auto-fill proposal lifecycle separate from the fair
  scheduler (`set_auto_fill`, `remove_auto_fill`, user-priority promotion, audit
  add/remove, auto-filled playback history/fairness exclusion, snapshot `auto_filled`
  flags); tests for exactly-one, user submit wins/removes auto-fill, promotion after
  empty queue, no host played_count change and post-playback immutability.
- [x] T025 Wire Master queue-empty detection/notification category (`queue` preference,
  master mute respected, once per empty transition, dedupe guard) and auto-fill
  orchestrator (SQLite candidate pool, selector call, setting toggle, audit, fallback
  no-candidate message); tests for completion/skip/failure/removal transitions and no
  notification spam on monitor ticks.
- [x] T026 Wire pre-playback auto-fill removal on all user submit paths, pending user
  track analysis completion and better library-candidate analysis (single optional
  replacement only when still empty/no user proposal, suppressed after user activity);
  integration/race tests.
- [x] T027 Implement customizable host identity end to end: `AppSettings.host_name` /
  `host_label` serde defaults, `PartyService` rename/label with validation/collision,
  snapshot `host_label`, startup apply/fallback, `set_host_identity` command, persist and
  live snapshot/guest updates; service and Master tests.
- [x] T028 Update Master presence, guest player, TV screen and notification/audit
  rendering to show custom host name/label badge with accessible text; tests/assertions
  for default fallback and no guest path leakage.

## Frontend contract and UI

- [x] T029 Extend `apps/master/src/lib/api.ts` DTOs/commands/event types (collection
  tags/liked/page query, storage stats/clear/export/import, host identity, auto-fill /
  battery settings, notification `queue` category, snapshot `host_label`/`auto_filled`,
  like command, waveform availability); keep typecheck contract aligned.
- [x] T030 Rework Sounds workspace in `apps/master/src/routes/+page.svelte`: server-side
  query with debounced search/filter reset/load-more, Liked toggle + row like action,
  artist/album/genre/year controls, active filter chips/clear-all, tag display on rows,
  accessible/mobile layout, externalized English strings, existing actions/progress
  preserved; frontend tests/checks where test harness exists.
- [x] T031 Add Settings sections: Host identity (name/label save/validation), Analysis
  (pause on battery/low-power toggle + status), Storage & cache (space breakdown,
  scoped clear with confirmation, export with path opt-in, import merge/replace), and
  Auto-fill toggle + queue notification preference; concise English strings,
  accessible dialogs and busy/error handling.

## Benchmarks, docs and validation

- [ ] T032 Add deterministic benchmark harness and `scripts/bench-library.*` +
  `just bench-library` recipe measuring 1000-file cold scan, unchanged rescan, change
  detection, batch writes, DB/WAL size, FTS p50/p95, cold vs cached analysis, waveform
  BLOB size, auto-fill selection and peak RSS; output JSON + readable table; document
  usage and baseline (not in default check/test gates).
- [x] T033 Update developer/user documentation: architecture storage/analysis/auto-fill
  flow, models/decode/fingerprint, versions and licences, Sounds filters/formats,
  settings/storage/export-import/cache, host identity, notification category and
  auto-fill behavior; check links via docs check.
- [x] T034 Run lead-owned sequential validation: `just check-rust`, `just test-rust`,
  `just check-js`, `just test-js`, `just build-web`, `just check-docs`,
  `just check-versions`, `just bench-library`, then `just check-all`/`just test-all`;
  fix failures and report measurements before merge (no commits/pushes by sub-agents).
- [x] T035 Converge: verify spec/plan/tasks match implemented DTOs/schema/migrations and
  update artifacts/docs for any deviations; confirm no secrets, local paths, deleted
  user files or guest exposure were introduced.

## Convergence notes

Convergence notes: SQLite WAL/FTS5 + legacy import/export, extended formats/tags/scan, priority/power-aware analysis, shared ONNX/inference cache, single decode/waveform BLOB, auto-fill policies and host identity are implemented. The deterministic 1000-file benchmark harness (`scripts/bench-library.*` / `just bench-library`) and streaming SAF analysis remain deferred; free disk space is reported as null.
