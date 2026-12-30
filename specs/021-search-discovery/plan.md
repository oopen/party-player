# Implementation Plan: Search and Discovery

**Branch**: `feature/019-roadmap` (spec `021-search-discovery`) | **Date**: 2026-12-29 |
**Spec**: [spec.md](spec.md)

## Technical Context

- **Master backend**: `apps/master/src-tauri/src/lib.rs` (`CompositeGuestSearch`,
  search/suggestion commands, quality/artist metadata, history, snapshot commands and
  guest server wiring), plus `crates/party-node/src/service.rs` for snapshot metadata
  views (shared contract spine, see Coordination).
- **Guest/TV server**: `crates/party-server/src/{search.rs,http.rs,actions.rs,state.rs}`
  and embedded `crates/party-server/src/guest/{index.html,screen.html}`; integration
  tests in `crates/party-server/tests/guest_server.rs`.
- **Media providers**: `crates/party-media/src/{provider.rs,innertube.rs,soundcloud_anon.rs,soundcloud.rs,download.rs,thumbnail.rs,lyrics.rs,invidious.rs}` plus new
  pure discovery and HTTP-pool modules. Existing workspace dependency `ureq 3.6.1`;
  configured provider crates remain exact-pinned.
- **Master frontend**: `apps/master/src/routes/+page.svelte`,
  `apps/master/src/lib/api.ts`, components under `apps/master/src/lib/components/`,
  plus new search/i18n helpers.
- **Constraints**: no new external runtime services; no telemetry; guest listener
  exposes no host/admin operations and does not trust forwarding headers; user-facing
  strings externalized with English source locale; stable dependency versions only,
  recorded in `docs/developer/versions.md`; subagents write code/tests but do not run
  builds, tests or clippy (lead validates).
- **Static analysis/testing available**: Rust unit/proptest tests and
  `crates/party-server/tests/guest_server.rs`; `svelte-check`/Vite build for Master;
  no JS test runner exists until 024 (do not introduce one here).

## Architecture and Design

### 1. Shared discovery service and cache topology

Replace per-command `CompositeGuestSearch` construction in `apps/master/src-tauri/src/lib.rs`
with one `Arc<DiscoveryService>` owned by `AppState` (initialized after cache paths are
resolved) and shared by:

- Tauri commands `search_music_page`, `search_music_suggestions`,
  `resolve_music_quality` and any artist-metadata command;
- the guest server via `Arc<dyn GuestSearchProvider>`, so Master, Guest and TV share
  provider slots, caches, in-flight maps and concurrency limits;
- collection/local metadata lookups and snapshot badge enrichment.

Internal modules in the Tauri crate (or `party-media` where pure):

- `DiscoveryService`: provider slots (`InnertubeSlot`, `SoundCloudSlot`), provider health,
  settings, cache dirs, collection handle, shared quality/artist caches, provider
  concurrency semaphores.
- `SearchStateCache`: bounded LRU of per-query states (`SearchQueryState`), keyed by
  normalized query + normalized artist filter + provider mask. Each state owns:
  - `sid` random 128-bit id, fingerprint hash, `revision`;
  - merged `Vec<SearchResult>` and seen normalized/merge identities;
  - per-provider cursors (`yt`, `sc`), `exhausted` flags, provider page counters;
  - last-access timestamp and result budget accounting.
- `SuggestionCache`: bounded LRU keyed by normalized query prefix + artist context,
  storing structured suggestions.
- `InFlight`: keyed single-flight map (one `Arc` result/waiter per key) for search page
  additions, suggestion generation, quality keys and artist metadata lookups. Waiters
  time out with the shared outcome; failures are removed so later retries proceed.
- `MetadataCaches`: persisted bounded JSON LRU caches for artist metadata and quality
  info under the app cache directory (`discovery/artist-cache.json`,
  `discovery/quality-cache.json`), loaded defensively and written atomically via temp
  file + rename. Corrupt/future-schema files are ignored; write failures are non-fatal.
- Concurrency: provider calls stay synchronous on bounded blocking workers (never on the
  UI/audio runtime); provider semaphores cap quality/artist lookups at 2 concurrent calls
  per provider. Guest per-session `SearchGate` remains and is extended/kept for quality
  batch protection, with body/rate validation.

Cache constants (module constants, tested): search 64 states / 10-minute idle TTL /
2,000 merged results; suggestions 256 entries / 5-minute TTL; quality 4,096 keys / 24h
positive / 10-minute negative TTL; artist metadata 2,048 entries / 7-day TTL;
quality batch max 20. TTLs use injectable clock/timestamps in tests.

### 2. Pagination, cursors and refill

- Master command `search_music_page(query, cursor?, limit?, artist?)` and guest
  `POST /api/search` accept optional artist filter. Validate/normalize query and artist
  before fingerprinting; reject control characters, >200-scalar queries/artists and
  invalid/oversized cursors.
- Flow:
  1. First request (no cursor): create or reuse `SearchQueryState` for the query key;
     fetch provider pages lazily in interleaved order (existing alternating provider
     request pattern), merge candidates into state, return first slice, emit cursor with
     `offset`, `revision`, `sid`, fingerprint.
  2. Cursor request: decode/validate token (base64url JSON `{v,sid,fp,offset,rev}`,
     length bounded), look up state by `sid`; verify fingerprint/version and that the
     state is not evicted. If missing/mismatched/expired return structured
     `cursor_expired` (guest HTTP 409 `{ok:false,code:"cursor_expired",error:...}`;
     Master command error type carrying `code`).
  3. Ensure merged results cover `offset + limit` by fetching further provider pages
     from sources with remaining cursors, bounded refill budget (e.g. max 4 upstream
     page requests per response, 1 page per provider per round). Skip exhausted
     providers; keep partial results when one provider fails and record degraded
     provider names for optional UI notice.
  4. Slice `[offset .. offset + limit]` from merged state; `next_cursor` exists only if
     more loaded results remain or providers still have cursors with progress; include
     updated `revision` so a genuinely advancing cursor token differs even when a page
     yields zero visible rows after filtering.
  5. Repeated/looping provider cursors are detected and mark that provider exhausted.
- Remove `MAX_SEARCH_RESULTS = 120` and capped footer in Master; remove guest slice
  hardcoded per-page limits (`results.slice(0, 8)` should use page response length) and
  any stop-forever behavior on empty pages. Both clients keep sequence guards, throttle
  auto-load, allow bounded empty-page continuation (Master existing page budget retained;
  guest adds a small bounded auto-continuation), pause after repeated no-progress pages
  and expose a real manual button. Cursor expiry triggers one automatic reset/restart of
  the query with a localized "Results refreshed" notice; second failure shows retry.
- TV overlay reuses `/api/search` with cursor/artist filter and `/api/quality`; its
  auto-scroll uses overlay scroll container IO + fallback and a manual button.

### 3. Pure discovery module (normalization, merge, albums, artist matching)

Add `crates/party-media/src/discovery.rs` (re-exported from `party-media`) with pure,
deterministic, network-free types and functions reused by Master backend and guest
tests:

- `NormalizedTrack { title_key, artist_keys, variant_keys, feat_artists }` via
  `normalize_track(title, artist)`.
  - NFKD accent folding using stable `unicode-normalization` and similarity using
    stable `strsim` (pin/record versions in `docs/developer/versions.md`; if either
    stable crate is unavailable at implementation, implement equivalent in-crate with
    full Unicode/accent fixtures and record the decision). Keep non-Latin scripts
    intact; case-fold, collapse punctuation/whitespace, map `&` to `and`.
  - Strip video-title noise tokens in brackets/parentheses/trailing forms (official
    video/audio, lyrics/lyric video, visualizer, HD/HQ/4K, music video, audio-only).
  - Extract feat./ft./featuring credits into artist keys; strip `- Topic` and `VEVO`
    suffixes from channel/artist names; split artist lists on `,`, `&`, `and`, `x`,
    `with`, `feat.` variants carefully.
  - Preserve variant qualifier tokens (remix/rmx + remix name, live, cover,
    instrumental, karaoke, acoustic, radio edit, extended/edit, sped up, nightcore,
    slowed, reverb, bass boosted, mashup, medley, demo). Remaster/remastered is noise,
    not a variant.
- `tracks_match(a, b)` implementing FR-018 thresholds (const `TITLE_SIMILARITY_MIN =
  0.92`, `ARTIST_SIMILARITY_MIN = 0.92`, duration rules <=3s or <=5s && <=2% longer,
  short-title exact-only rule, variant set equality, missing metadata constraints).
- `merge_candidate(existing, incoming)` / `build_merged_result(candidates)`:
  deterministic primary selection (cached > known quality tier/bitrate > stable source
  order), `sources` accumulation, best-known quality aggregation, stable `merge_key`
  (hash/canonical signature of normalized title+artist+variant, not duration-sensitive
  for same-version fuzzy duplicates), metadata fill from richer candidate. Album/quality
  winner data is deterministic. Merging is associative/order-stable for fixtures.
- `artist_matches(filter, artist)` using normalized identity and similarity for artist
  filter results; `normalize_artist_key`.
- `group_albums(results)` / `album_group_key` for presentation: group only non-empty
  album + primary artist when >=2 entries; preserve first-occurrence order; return
  groups plus ungrouped items; no metadata -> no grouping.
- `QualityInfo`/`QualityTier` and pure classification helpers
  (`bitrate_tier`, `mime_to_codec_container`, `best_quality`), plus `AlbumMetadata`.
- Unit and proptest coverage: accents/case/feat/noise, remix/live/cover separation,
  wrong durations, missing metadata, symmetry/idempotence where applicable, winner
  determinism, album metadata gating, artist filter.

### 4. Provider metadata, artist metadata and quality resolution

- Extend `party_media::SearchResult` with optional structured metadata:
  `artist` (keep `author` compatibility at DTO mapping), `album`, `album_artist`,
  `track_number`, `year`, `quality_hint`. Populate only from fields already present in
  provider search responses; never add a network call per search row.
  - `innertube.rs`: inspect `innertube-rs` 0.15 search result models at implementation;
    map any available song/channel/album/channel avatar fields without extra requests.
  - `soundcloud_anon.rs` / `soundcloud.rs`: map artist (`user.username`), album from
    publisher/playlist metadata when exposed by `rsoundcloud`, and quality hint from
    `media.transcodings` via existing `ordered_transcodings` (no extra track fetch).
- Add provider quality summary methods returning metadata only:
  - `InnertubeProvider::audio_quality_summary(source_id)` derives codec/container/
    bitrate/tier from `resolve_format`/player format metadata (no media URL returned, no
    download; default client only, failures map to unavailable).
  - `SoundCloudAnonProvider::audio_quality_summary(source_id)` uses track transcodings
    (`hls_aac_160` -> AAC/HLS/160 high, `hls_mp3_128` -> MP3/HLS/128 medium, etc.) and
    existing ordered transcoding rules; official provider maps its documented
    candidates if enabled.
- Artist metadata resolution:
  - Define `ArtistMetadata { key, display_name, providers, aliases, avatar_ref,
    fetched_at_secs }` and cache in the shared `DiscoveryService`.
  - Provider channel/user lookups are lazy: only resolve avatar for displayed artist
    suggestions or opened artist headers; reuse existing provider/clients with bounded
    timeout and concurrency; failure negative-cached. Prefer payload fields when search
    results already include channel/user artwork; otherwise lookup by channel/user id
    when a stable id is known; never hotlink upstream images. Avatar bytes use existing
    thumbnail cache/download infrastructure with allowlisted hosts and same-origin guest
    route (or omit `icon_url` and rely on bundled provider logo/monogram).
  - Suggestion classification: local collection/history/cached artist matches + provider
    suggestion items classified as artist when upstream indicates it (or matching
    cached artist metadata) + authors from cached recent results; dedupe normalized;
    cap 8; preserve cached/local flags.
- Local/cached quality hints: derive from cached audio extension/sidecar (`webm`/`m4a`/
  `mp3`), local collection file extension (`flac`/`wav` lossless, `m4a` AAC, `mp3`,
  `ogg`/`opus`; bitrate only when metadata already known; 022 adds tag bitrate) and
  expose via shared resolver.
- Batch resolver (`resolve_quality_batch`): validates provider allowlist/source ids,
  checks persistent/in-memory cache, coalesces identical keys in-flight, resolves uncached
  keys via provider methods with semaphore concurrency 2, writes positive/negative TTL
  entries, returns structured statuses. Never returns signed URLs or raw provider errors.
  Cache key `provider:source_id`; local/cached keyed same way. Persist changes
  atomically, throttled/debounced so batch requests do not rewrite file per key.

### 5. Shared HTTP agent/pooling

Add `crates/party-media/src/http.rs` exposing a process-wide pooled client set (lazy
`OnceLock` or injectable `SharedHttpClients`) with fixed profiles:

- `control` (~10s timeout) for search/metadata/artist lookups;
- `manifest`/control reuse or ~15s for HLS manifest fetches;
- `thumbnail` (~20s);
- `download` (~300s).

Each profile is one `ureq::Agent` configured once with connection pooling/keep-alive
and bounded timeouts. `ureq::Agent` cloning/borrowing follows the ureq 3.6.1 API verified
at implementation; tests injectable/mockable where existing transport traits exist.

Refactor scoped code to accept/use the shared agent instead of constructing one:

- `download.rs::stream_to_temp`/`download_to_file` accept shared download agent.
- `thumbnail.rs::download_thumbnail_to_file` uses thumbnail profile (or injected agent).
- `soundcloud_anon.rs`: replace `build_http_agent()` per manifest/transfer with provider-
  held/shared agent passed through `fetch_manifest_and_parse`, HLS segment and
  progressive downloads; no per-segment agent construction.
- `soundcloud.rs`: `UreqSoundCloudHttp::new` uses shared control agent (tests keep fake
  transport); keep OAuth header behavior.
- `invidious.rs::UreqHttpGet`, `lyrics.rs::LyricsClient` and
  `fetch_youtube_track_metadata` use shared profiles; download/thumbnail tests remain
  offline.
- `apps/master/src-tauri` media paths use the same pool where they call party-media.

No behavior/validation/allowlist changes: pooled calls keep URL validation, size caps,
timeouts and offline error mapping. Add unit tests proving injected/shared agents are
reused (e.g., transport accepts an agent reference; no construction in request loops)
and existing offline tests pass.

### 6. Contracts and backend integration

- **Master DTOs/commands** (`apps/master/src-tauri/src/lib.rs`):
  - `MusicSearchItemDto` gains canonical `artist` (serialize; deserialize alias
    `author`), `origin`, `local`, `album*`, `merge_key`, `sources`, `quality`.
  - New `MusicSuggestionDto`, `QualityInfoDto`, `QualityResolutionDto`; update
    `search_music_suggestions` to return structured suggestions and add
    `resolve_music_quality(items)` command (validate <=20 items; return per-item
    statuses) and optional artist argument on `search_music_page`. Keep existing
    argument names backward-compatible for other commands.
  - Update history DTO (`origin`/local origin where known; artist/cached already exist)
    and any snapshot metadata updates via party-node.
  - Keep `CompositeGuestSearch` as the `GuestSearchProvider` adapter name or replace with
    `DiscoveryService` implementing the trait; either way one Arc instance shared.
- **Guest server DTOs/trait** (`crates/party-server/src/search.rs`):
  - Extend `GuestSearchItem` with optional/default fields (`artist` + `author` alias,
    `origin`, `local`, `album*`, `merge_key`, `sources`, `quality`).
  - Add `GuestSuggestion`, `GuestQualityInfo`, `GuestQualityRequest/Result` and
    `GuestTrackBadges { cached, origin }`.
  - Extend `GuestSearchProvider` with default methods so existing mock/test providers
    keep compiling: `suggest_structured(query, limit)` (default maps string
    `suggestions()`), `quality_batch(items)` (default unsupported), and
    `track_badges(provider, source_id)` (default `None`). Existing `search_page`,
    `suggestions`, `duration_filter` remain. `search_page` returns merged items; the
    composite implementation performs merge/refill/artist filtering server-side.
  - Add `validate_artist_filter`, cursor max length validation, quality batch
    validation, and structured `code` support in `ErrorResponse`.
- **Guest HTTP** (`crates/party-server/src/http.rs`):
  - `SearchRequest` adds optional `artist`; `SearchResponse` adds `artist_filter`
    (echo normalized or requested filter) and keeps `duration_filter`.
  - `/api/suggest` returns `{ suggestions: GuestSuggestion[] }` (clients still accept
    legacy strings); `/api/quality` protected POST validates session/body/items and
    calls `quality_batch`; cursor mismatch/expiry returns 409 with `code:
    "cursor_expired"`; validation errors use 400 with codes.
  - `/api/state`, `/api/sync` and WebSocket snapshots include enriched metadata fields
    from party-node store; no guest payload writes cached/local.
- **Party metadata store and snapshot views** (`crates/party-node/src/service.rs`):
  - Add fields `artist: Option<String>`, `cached: bool`, `origin: Option<String>` to
    `PendingProposalView`, `PlaybackView`, `PlaybackHistoryEntry` (all `serde(default)`
    for persisted/old state compatibility).
  - Generalize existing `track_artists` storage into bounded track metadata records and
    add `set_track_availability`/`set_track_metadata`; populate views from the store at
    snapshot time. Existing `set_track_artist`/`track_artist`/`track_artists_snapshot`
    APIs keep working.
  - Master Tauri updates metadata on queue add (`hostAddTrack` path), cache completion,
    playback/current resolution and collection sync; guest `actions.rs` verifies
    provider/source ids, stores bounded artist from guest payload (existing path) and
    fills cached/origin from the host `GuestSearchProvider::track_badges` hook before
    broadcasting snapshots. Host metadata overrides untrusted guest badge input.
- **TV/read-only**: screen uses its authenticated session against `/api/search` and
  `/api/quality`; no proposal/action messages are added; existing screen WebSocket
  remains read-only.

### 7. Master frontend

Files: `apps/master/src/lib/api.ts`, new `apps/master/src/lib/discovery.ts`,
new `apps/master/src/lib/i18n.ts`, new components (`ArtistLink.svelte`,
`SearchArtistChip.svelte`, `SearchQualityBadge.svelte`, `SearchAlbumHeading.svelte` or
equivalent), existing `SearchSourceBadges.svelte` and `+page.svelte`.

- `api.ts`: update types (`MusicSearchResult` with artist/album/origin/local/merge_key/
  sources/quality, `SearchSuggestion`, `QualityInfo`, `QualityResolution`), add
  `resolveMusicQuality(items)` invoke wrapper, update `searchMusicSuggestions` return
  type, update `searchMusicPage` artist argument, update snapshot/history types with
  artist/cached/origin fields and `historyFromSnapshot` mapping.
- `discovery.ts`: pure UI helpers for track keys, snapshot-derived queue state
  (`idle/submitting/queued/playing/unavailable`), artist filter state, album grouping
  from results, quality label formatting keys, suggestion normalization, merge-key
  dedupe for defensive client merging.
- `i18n.ts`: minimal typed dictionary + `t(key, params)` with English source locale,
  stable keys for all new strings; UI components call `t`; no new hardcoded literals.
- `+page.svelte`:
  - Remove `MAX_SEARCH_RESULTS` cap/`searchResultsCapped`; keep sequence guards,
    auto-fill effects, IO/scroll fallback, short-page refill; always render accessible
    manual Load more button when `nextCursor` exists (disabled while loading; retry on
    error/pause); handle structured cursor expiry restart once.
  - Search state adds `artistFilter`, structured `suggestions`, suggestion icons,
    `openArtist(name)`, `clearArtistFilter`, artist chip rendering; suggestions dropdown
    handles artist vs query and collection entries with keyboard nav; artist links use
    shared `ArtistLink` (`type=button`, stopPropagation, accessible name) in search
    results, queue panel, history rows, collection/Sounds tracks, now-playing dock
    (desktop/mobile), expanded now-playing modal and suggestions.
  - Album grouping derived from merged results (metadata only), rendered with
    accessible headings/cards and stable updates on pagination; quality labels resolved
    lazily with IntersectionObserver/visibility for rendered result rows (debounced
    batch queue, max 20, skip cached/in-flight/resolved) and shown as badges; display
    Cached/Local badges on artist/results/albums/queue/history/now playing and existing
    search surfaces; queue buttons use snapshot-derived state (plus submitting key),
    disable/enable correctly on queue/playback/snapshot updates and remove stale
    `addedKeys` timeout semantics; artist results header/chip and loading/empty states.
  - Keep provider/duration filters applying after merge (provider filter matches any
    merged source), and all strings via `t`.
- No changes to 020-owned behaviors (back sheet, volume drag, notifications, etc.);
  touch `+page.svelte` carefully around overlapping regions.

### 8. Guest and TV frontend

Files: `crates/party-server/src/guest/index.html` and
`crates/party-server/src/guest/screen.html` (must stay self-contained, CSP-compatible,
no external assets/scripts; existing embedded-page tests updated).

- Shared message catalog inside each page (`MESSAGES` en dictionary + `t()` helper)
  for all new strings; preserve existing DOM ids where tests/clients depend on them.
- `index.html`:
  - Search request carries `artist`; state holds `artistFilter`, structured suggestions
    with icons (inline provider SVG/monogram or same-origin `icon_url` loaded lazily with
    fallback), suggestion selection applies chip and runs `/api/search`.
  - Render removable artist chip above results; add artist result header and
    Cached/Local badges on suggestions, results, album headings, queue rows and now
    playing bar/sheet; clickable artist buttons in result meta, queue item, now-playing
    bar/sheet open artist results (`switchTab('search')`, close sheet, set query/chip,
    run search).
  - Replace sentinel div with accessible `<button>` **Load more**; support pagination
    beyond 120 (use page length, no fixed cap), empty-page bounded continuation,
    cursor_expired restart once, loading/retry states.
  - Queue state: maintain `submittingKeys`, derive queued/playing from current
    snapshot `pending_proposals`/`current_playback`; update all rendered `.queue-btn`
    states on every snapshot and on render/new pages; remove 2.6s reset; reconcile
    errors/timeouts; local/unsupported disabled; no duplicate submits.
  - Quality labels: observer for visible search/artist/album rows; batch `/api/quality`
    requests (max 20, debounce, sequential/concurrency-limited client-side, cached map,
    skip resolved/in-flight); render localized label badge; show immediate hints from
    response.
  - Album grouping derived from rendered result metadata (group header/card) with
    accessible structure; keep result order and pagination stable; local/guest queue
    rules unchanged.
- `screen.html`:
  - Add clickable artist buttons in now-playing hero/meta and queue rows; opening one
    shows a read-only artist results overlay (title/artist/chip, close button, Escape
    and remote back handling, focus return) that queries `/api/search` with artist
    filter and paginates auto + manual beyond 120, fetching quality labels via
    `/api/quality`; overlay rows are non-actionable (no queue/add buttons), show
    Cached/Local badges, album grouping when metadata exists, and localized strings.
  - Keep existing read-only/auth bootstrap and queue rendering; no new WebSocket actions;
    overlay uses screen session only; ensure overlay does not break hero/queue updates on
    snapshots and closes cleanly on session expiry.

### 9. i18n and accessibility

- Master: `i18n.ts` typed keys; all new props/labels/titles/aria-live use `t`. Guest/TV:
  in-page catalog `t()`; server new error codes mapped to localized messages on client.
- Keys documented in plan/spec (prefix groups) and covered by a simple test/check that
  referenced keys exist in the English catalog (Rust test for guest HTML key-set
  consistency; TypeScript typing/exhaustive check for Master).
- A11y: semantic buttons, `aria-pressed`/`aria-expanded` for chips/albums, live regions
  for loading/errors/quality/chip changes, focus-visible styles consistent with existing
  UI, keyboard handling for suggestions (arrows/Enter/Escape), Load more, overlay;
  reduced-motion friendly transitions; no nested interactive elements.

### 10. Security and validation

- Guest search/quality/suggest: existing session auth middleware; body limit remains;
  validate artist/cursor/quality batch/provider allowlist/source id using existing
  `validate_query`/`validate_source_id` helpers plus new checks; reject control chars
  and arbitrary URLs; never accept cached/local/quality claims from guests; sanitize
  provider errors with existing `sanitize_provider_error`; new errors use safe codes and
  bounded text.
- Snapshot metadata: only host-verified cached/local flags stored; guest artist text
  bounded and non-authoritative when host metadata exists.
- Guest/TV images only bundled inline SVG or same-origin cached avatar URLs; no external
  hosts; CSP unchanged (no `unsafe-inline` added).
- No logs of search queries, artist names (where avoidable), tokens, signed URLs or local
  paths; cache files contain only bounded metadata and no stream URLs/secrets.

## Shared-File Coordination and Sequencing

Roadmap wave 2 assigns disjoint files:

- **Search Backend**: `apps/master/src-tauri/src/lib.rs`, `crates/party-media/**`.
- **Search Master UI**: `apps/master/src/**`.
- **Guest Search/TV**: `crates/party-server/src/{search.rs,http.rs,guest/index.html,screen.html}`.

Two small shared contract spines are required and must be sequenced by the lead before
or with the wave (they are not in the wave-2 file lists):

1. **`crates/party-node/src/service.rs`**: snapshot view fields (`artist`, `cached`,
   `origin`) and host metadata setters. This is pure contract/data plumbing (no
   scheduling changes) and can land as a small pre-step commit or be assigned to one
   wave-2 agent explicitly. Without it, Guest/TV queue/now-playing artist links and
   badges cannot be authoritative.
2. **`crates/party-server/src/actions.rs`** (one hook calling
   `GuestSearchProvider::track_badges` after guest proposal submit) and
   **`crates/party-server/src/state.rs`** only if snapshot enrichment is needed there.
   If the lead wants Guest Search/TV ownership strictly limited to the listed files, the
   lead applies this hook in the Wave 1 Party/Guest or a tiny follow-up commit; the
   trait default keeps old mocks/tests compiling.
3. **Contract freeze**: DTO field names, error codes, cache constants and trait default
   signatures in [spec.md](spec.md) are frozen in Wave 0; backend and all three frontend
   agents implement against them without ad-hoc renaming.

## File Impact Map

| Area | Files |
| --- | --- |
| Discovery pure logic + quality types | `crates/party-media/src/discovery.rs` (new), `crates/party-media/src/lib.rs` |
| Shared HTTP pool | `crates/party-media/src/http.rs` (new), `download.rs`, `thumbnail.rs`, `soundcloud_anon.rs`, `soundcloud.rs`, `invidious.rs`, `lyrics.rs` |
| Provider metadata/quality | `crates/party-media/src/{provider.rs,innertube.rs,soundcloud_anon.rs,soundcloud.rs}` |
| Guest server search/HTTP | `crates/party-server/src/{search.rs,http.rs}`, `actions.rs` (small hook, coordinated) |
| Guest/TV pages | `crates/party-server/src/guest/{index.html,screen.html}` |
| Guest tests | `crates/party-server/tests/guest_server.rs` |
| Party snapshot contract | `crates/party-node/src/service.rs` (coordinated pre-step) |
| Master backend | `apps/master/src-tauri/src/lib.rs` (+ new discovery module if extracted), `Cargo.toml`/lockfile for stable crates (built by lead) |
| Master frontend | `apps/master/src/lib/api.ts`, `lib/discovery.ts`, `lib/i18n.ts`, new components, `routes/+page.svelte`, `SearchSourceBadges.svelte` |
| Docs | `docs/developer/{architecture.md,versions.md}` if crates added, `docs/users/{host-guide.md,guest-guide.md}` search notes |
| Specs | `specs/021-search-discovery/{spec.md,plan.md,tasks.md}` |

## Testing Strategy

- **party-media unit/property tests** (`cargo test -p party-media` via lead):
  normalization accents/case/feat/noise/non-Latin, variant separation (remix/live/cover/
  acoustic/instrumental/sped-up), duration boundary rules, similarity thresholds,
  missing metadata, merge symmetry/determinism/proptest, album grouping metadata gating,
  artist filtering, quality classification and best-quality selection; HTTP pool uses
  injected/shared agent without per-call construction and existing offline transport
  tests keep passing.
- **Master backend tests** (in `apps/master/src-tauri/src/lib.rs` or extracted module):
  pagination beyond 120/refill/exhaustion/repeated cursor/fingerprint mismatch/
  `cursor_expired`; LRU/TTL with injectable clock; in-flight dedupe with counting fake
  provider; structured suggestions + artist metadata cache/negative cache; quality
  resolver validation/batch/cache/negative/concurrency; snapshot metadata fields and
  guest spoof rejection; shared `DiscoveryService` between commands and
  `GuestSearchProvider`; no signed URLs in DTOs.
- **party-server integration tests** (`guest_server.rs`): search artist param validation/
  forwarding; structured suggestions response and legacy compatibility; `/api/quality`
  auth/body/validation/unsupported statuses; 409 `cursor_expired`; snapshot metadata
  fields from host provider; guest cached/local spoof ignored; embedded guest/screen
  pages self-contained/CSP-safe/new hooks present and screen search overlay read-only
  (no queue/proposal actions).
- **Frontend checks** (lead): `just check-js`, `just build-web` for `svelte-check` and
  bundle; manual acceptance on desktop/mobile viewport and TV screen for scroll,
  keyboard/remote, sheet/back behavior, icons, chips, quality labels, badges and queue
  state. 024 will move shared helpers into typed packages with Vitest.
- **Documentation checks**: `just check-docs`; update docs/versions for any new stable
  crate; ensure no local paths/secrets.

## Validation and Delivery

- Subagents implement code and tests only; they do not run cargo/pnpm/build/test/clippy.
- Lead validates wave 2 sequentially with the roadmap lock/nice settings:
  `just check-rust`, `just test-rust`, `just check-js`, `just build-web`,
  `just check-docs`, then full `just check-all` / `just test-all` at the milestone.
- If new crates are added, lead updates `Cargo.lock` via the normal `just` flow and
  records pinned stable versions in `docs/developer/versions.md`.
- Review diffs against the frozen contracts; ensure `docs/website/` untouched and no
  secrets/local paths introduced; no commits/tags/branches by agents unless requested.

## Risks and Mitigations

- **Provider rate limits / latency from caching & lazy quality**: bound concurrency,
  single-flight, refill budgets, negative caching, visible-only quality batches;
  preserve provider health backoff/banner and partial-result behavior.
- **False merges (remix/cover/live/wrong song)**: conservative variant equality +
  duration + artist constraints, exact strong rule when duration/artist missing,
  extensive negative fixtures and proptest invariants; expose `sources` for transparency.
- **Cursor/cache eviction confusion**: opaque cursor with fingerprint/version, 409
  `cursor_expired` and one clean client restart with notice; tests for eviction/timeout.
- **Guest UI regression**: inline guest/TV pages remain self-contained/CSP-safe; update
  existing embedded-page assertions; preserve DOM ids expected by tests where possible;
  avoid touching 020 overlap areas; manually verify TV overlay read-only/security.
- **Snapshot contract spread**: centralize metadata in party-node store + trait hook;
  serde defaults keep old persisted snapshots loadable; coordinate small shared-file
  changes with lead as described above.
- **Cache file corruption/read-only environments**: atomic writes, defensive load,
  ignore failures; caches are optional acceleration.
- **Large result lists / DOM cost**: no cap, but pagination remains on-demand; keep
  existing incremental DOM updates in guest/TV; Master rendering/quality observer only
  attaches to rendered rows; virtualization/refactor deferred to 024. Album grouping is
  derived with memoization on result list identity.
- **New dependency policy**: only stable crates recorded in versions docs; if
  `unicode-normalization`/`strsim` cannot be adopted cleanly, fall back to vetted
  in-crate implementations with the same fixture/property tests.

## Out of Scope

- Full search/album browsing workspace on TV or shared 024 UI redesign.
- Library scanning/tag metadata (`lofty`), SQLite/FTS storage and local analysis (022).
- Auto-fill, DSP/Auto-DJ, mobile/session/notification fixes (020/022/023/024/025).
- Provider API changes, new providers, recommendation feeds or telemetry.
