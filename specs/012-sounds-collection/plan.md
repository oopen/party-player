# Implementation Plan: Sounds / Collection Library

**Branch**: `feature/012-sounds-collection` | **Date**: 2026-12-28 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Master backend: `apps/master/src-tauri/src/lib.rs` (Tauri commands, playback
  resolution, analysis loop, history/cache), new `apps/master/src-tauri/src/collection.rs`.
- Analysis crate: `crates/party-analysis/src/lib.rs` gains cached-sidecar policy options
  (`force`, `write_primary_sidecar`) so app-managed collection files can be analyzed
  without writing into user folders.
- Master frontend: `apps/master/src/lib/api.ts` DTOs/commands/event subscription,
  `apps/master/src/routes/+page.svelte` new `sounds` workspace and controls,
  `TrackThumb.svelte` skip local thumbnails.
- Guest server: provider label/thumbnail handling in
  `crates/party-server/src/guest/index.html` and `screen.html`; tests confirm guests cannot
  submit `local`.
- New stable dependencies: `lofty` 0.26.0 (audio metadata reading), `tauri-plugin-dialog`
  2.9.0 (native folder picker via Rust plugin command); documented in
  `docs/developer/versions.md`.

## Design

1. **Collection index and scanner (`collection.rs`)**
   - Store `collection.json` under app data with versioned folder/track records.
   - Scan folders in a blocking worker, extract tags with `lofty` (filename fallback),
     bound file size, skip hidden/symlink/sidecar files, deduplicate paths across folders.
   - Assign opaque stable `source_id = SHA-256("file:" + canonical_path)` hex and
     `provider = "local"`. Keep filesystem paths only in the host index/DTO folder record.
   - Persist analysis summaries and state (`pending`/`analyzing`/`done`/`failed`).
     Analysis sidecars live in `<app-data>/analysis/local-<source_id>.analysis.v1`.
   - Persist/resume queued jobs on startup; expose claim/progress/finish/requeue methods.

2. **Combined library snapshot (`lib.rs`)**
   - `build_collection_snapshot` merges folder tracks with cached audio files discovered in
     the audio cache directory (YouTube `<id>.webm/.m4a`, SoundCloud
     `soundcloud-<id>.m4a/.mp3`), enriching titles/artists from history/party metadata and
     analysis summaries from records/sidecars.
   - Emit `party://collection` on mutations, analysis progress/finish and periodic cache
     changes; expose `get_collection`.

3. **Commands and folder picker**
   - Tauri commands: `get_collection`, `add_collection_folder`,
     `pick_collection_folders` (native multi-folder picker through
     `tauri-plugin-dialog` Rust API, no JS permissions needed), `rescan_collection_folder`,
     `remove_collection_folder`, `reanalyze_collection`.
   - Long scans/removals run in `spawn_blocking`; errors are returned/staged without
     blocking the UI.

4. **Local playback and analysis**
   - `cached_audio_path` resolves `local` via the collection manager; `prepare_audio_download`
     and `resolve_audio_path` return the local file and duration hint directly.
   - `fetch_and_play` accepts `local` and returns a clear error if the file disappeared.
   - `host_add_track` validates local source ids against the collection and uses canonical
     title/artist metadata (truncated to proposal limits).
   - `start_local_analysis_lane` writes only the app-data sidecar for local tracks.
   - Queue analysis preloads the shared `local-*` sidecar, applying features for Auto-DJ.
   - Collection jobs run through the existing analysis lane loop after party queue
     candidates, respecting the playback lane budget and watchdog.
   - `analyze_track_now("local", id)` queues collection reanalysis when applicable.

5. **Master Sounds UI**
   - New `sounds` workspace with `Library` nav item and full mobile support.
   - Header + actions: native multi-folder picker, expandable manual path input, reanalyze
     all.
   - Summary stats + analysis progress banner; folder cards with counts, availability,
     rescan, reanalyze and remove confirmation (user files untouched).
   - Search/origin/style/artist filter toolbar + sort select, result count, clear filters.
   - Track rows with artwork/initials, metadata, analysis badges/tags, status/progress,
     queue button with playing/queued/disabled states, per-row reanalyze.
   - Empty states for no library, no folders/no cache, and no filtered matches.
   - Subscribe to `party://collection`; load in bootstrap; handle queueing with toasts.

6. **Guest-safe local provider presentation**
   - Master `providerLabel('local')` => "Local"; guest HTML labels and artwork skip
     thumbnail requests for local tracks.
   - Add guest WebSocket test that `provider: "local"` is rejected.

## Validation

- `just check-rust`, `just test-rust`, `just check-js`, `just test-js`, `just build-web`,
  `just check-docs`, `just check-versions`.
- Hot-reload visual review in the running `just dev-native` app; verify folder add,
  analysis progress, reanalysis, filters/sort, queue/local playback, guest view.

## Risks

- Analysis engine model warmup can occupy lane 0 at startup; collection jobs wait for a
  free lane and resume automatically.
- Lofty parsing on malformed files can fail; fall back to filename metadata.
- Cached files may lack titles until played once; fallback labels identify provider/id.
- Adding Tauri dialog plugin requires a native rebuild; dev-native reloads automatically.
- No GitHub pushes/builds before maintainer visual approval.
