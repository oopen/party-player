# Feature Specification: Search and Discovery

**Feature Branch**: `feature/019-roadmap` (spec `021-search-discovery`)

**Created**: 2026-12-29

**Status**: Draft (spec, plan and tasks only; no implementation yet)

**Input**: Roadmap 021: pagination beyond 120 results with reliable automatic scroll and
manual load more across Master/Guest/TV, guest anti-double-add based on authoritative
queue/playback state, clickable artists everywhere opening artist results, cross-source
search merging/deduplication with album grouping when metadata exists, artist suggestions
with icons/logos and a removable filter chip, best-available quality/format labels with
lazy resolution and caching, shared HTTP pooling, LRU search/suggestion caches with
in-flight deduplication, cached/local badges on all new surfaces, an artist metadata cache
and i18n-ready strings.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Load more than 120 search results on demand (Priority: P1)

A host or guest scrolls through a search with hundreds of matching tracks. Results keep
loading automatically near the bottom, the list is never capped at 120, and a visible,
keyboard-accessible **Load more** control lets the user request another page manually.
Errors, empty pages, repeated cursors, provider exhaustion and stale responses never
leave the list stuck or duplicate rows. The same behavior applies to artist results on
the TV screen.

**Why this priority**: The current Master cap at 120 and fragile auto-scroll stop
discovery on broad artist/genre searches and on TV artist results.

**Independent Test**: Search a broad term, scroll past 120 loaded rows and verify
unique rows continue to append; use the manual button after an injected error/empty
page; verify no repeated cursor loop and no stale response overwrites a newer query.

### User Story 2 - Guest Queue cannot double-add a queued or playing track (Priority: P1)

A guest taps **Queue** on a search result. The button becomes disabled with a queued
state and stays that way while the track is present in the authoritative queue or is
the current playback. It changes to **Playing** when the track starts and only becomes
queueable again once the host/queue state shows it has been played or removed. Rapid
taps, page reloads, reconnects, new result pages and re-renders never re-enable the
button prematurely or submit a duplicate proposal.

**Why this priority**: The current guest button re-enables after 2.6 seconds and ignores
the real party state, allowing accidental duplicate queue entries.

**Independent Test**: Tap Queue once on a result; verify one proposal is sent, button
stays disabled after 2.6 seconds, updates to Playing when the track plays, and becomes
Queue again after playback moves on. Remove a queued track from the Master while the
guest search is open and verify the button unlocks.

### User Story 3 - Click an artist anywhere to open artist results (Priority: P1)

Clicking or tapping an artist/author name opens results for that artist. This works in
Master search results, suggestion rows, Sounds/collection tracks, queue, history and now
playing (all layouts); in guest search results, queue and now-playing bar/sheet; and on
the TV screen now playing/queue through a read-only artist results overlay. Artists are
plain text when no artist metadata is known. Removing the active artist filter chip
restores the normal query results.

**Why this priority**: Artist names are currently text-only on most surfaces, forcing
users to retype them and losing context.

**Independent Test**: Trigger an artist click from every listed surface; verify the
search workspace/overlay opens with the artist filter chip and paged artist results;
remove the chip and verify normal results; verify TV overlay never shows queue controls.

### User Story 4 - Cross-source duplicates are merged and albums grouped (Priority: P1)

Search results from YouTube and SoundCloud that represent the same track (same
normalized title and artist, compatible variant tags and matching duration) appear as
one row with the best source as primary and alternatives retained as metadata. Accents,
case, punctuation, typical video-title noise and featured-artist differences are
normalized; remixes, live/cover/acoustic/instrumental/sped-up versions and clearly
different durations are not merged. When provider or host metadata supplies an album
name, results sharing an album and primary artist are grouped under an album heading;
without album metadata no album grouping or invented album name appears.

**Why this priority**: Duplicate rows across providers clutter search and confuse queue
state; album grouping is requested only when legitimate metadata exists.

**Independent Test**: Feed fixture results containing accented/remix/featured/longer
variants and album metadata; verify canonical merge output, deterministic winner,
alternatives, non-merged variants and album grouping only when metadata is present.

### User Story 5 - Artist suggestions with icons and a removable filter chip (Priority: P1)

While typing, suggestions distinguish **artist** suggestions from plain query
suggestions. Artist suggestions show a provider logo or cached artist avatar/icon plus
a monogram fallback, and selecting one applies a visible, removable artist filter chip.
The chip is keyboard/pointer removable, persists across pagination, is included in the
search query sent to providers, and is cleared by clearing search or replaced when
another artist is chosen. Badges for cached/local suggestions remain visible.

**Why this priority**: Artist discovery needs a clear affordance and an explicit,
removable scope so users never wonder why results are filtered.

**Independent Test**: Type an artist prefix; verify icon/logo rendering with no external
image requests, select an artist suggestion, verify chip + filtered results, page
through results, remove chip with mouse and keyboard, verify unfiltered results return.

### User Story 6 - Quality/format label per result with lazy resolution and cache (Priority: P1)

Each resolved search result shows a localized best-available audio quality/format label
(for example Opus 160 kbps, AAC 128 kbps M4A, HLS AAC 160 kbps, FLAC lossless, cached
MP3). Labels appear immediately for cached/local results and for hints already present
in provider search payloads. Other rows resolve lazily only when visible/expanded, in
bounded batches with limited concurrency, and are cached across searches, surfaces and
restarts. Initial search rendering never performs one provider call per row and never
exposes signed stream URLs or raw provider errors.

**Why this priority**: Quality is a core playback differentiator, but eager per-row
resolution would be slow and rate-limit providers.

**Independent Test**: Render a page of 50 results and verify provider resolution calls
occur only for visible rows, at most the batch/concurrency limits, repeat views hit the
cache, negative results are cached briefly, and merged rows display the best known
quality without changing their primary queue source.

### User Story 7 - Cached and Local badges are available on every new surface (Priority: P2)

Cached and Local badges appear not only on existing search rows/suggestions but also on
artist results, album groups, queue rows, history rows and now-playing surfaces in
Master, Guest and TV. Badges are derived from host-verified metadata (audio cache state
and local-folder origin), are text-labelled and accessible, and cannot be spoofed by
guest submissions.

**Why this priority**: Users need to know what will play reliably/offline or comes from
the local library before adding or replaying it.

**Independent Test**: Mark tracks cached/local through host metadata and verify badges
appear on all listed surfaces for Master, Guest and TV; verify guest payloads cannot set
cached/local flags.

### User Story 8 - Shared discovery service, caches, in-flight dedupe and HTTP pooling (Priority: P1)

Master search, guest search, TV artist results, suggestions, quality resolution and
artist metadata all use one shared discovery service per Master process. Repeated
queries/prefixes hit bounded LRU caches; identical concurrent requests share one
in-flight provider call; transient errors are not cached; cache eviction or cursor
expiry recovers cleanly. Media, thumbnail, metadata, lyrics and download HTTP requests
reuse shared pooled `ureq` agents/profiles instead of creating an agent per request or
per HLS segment.

**Why this priority**: Multiple surfaces and guests searching the same terms currently
duplicate upstream calls, and per-request agent creation wastes connections and adds
latency.

**Independent Test**: Issue concurrent identical searches from Master and two guest
sessions and verify one provider call; verify LRU/TTL eviction and in-flight coalescing;
verify search pagination survives cache eviction with one clean restart; verify provider
tests use shared pooled agents and no per-segment agent construction remains.

### User Story 9 - New strings are externalized and accessible (Priority: P2)

All new labels, actions, errors, badges, quality labels, album headings, artist links
and ARIA/live messages are externalized with English as the source locale in Master and
in the embedded Guest/TV pages. Navigation works with keyboard/remote, focus is visible,
icons have accessible names, loading/error states are announced, and the TV overlay is
dismissible with Escape/Back.

**Why this priority**: Constitution II requires i18n-ready English-first UI and
accessible guest/TV surfaces; 024 will migrate catalogs to shared packages.

**Independent Test**: Audit new code for hardcoded user-facing strings, switch every new
message key lookup, navigate suggestions/chip/artist links/album headings/load more/TV
overlay with keyboard only, and verify ARIA labels/live regions.

## Requirements

### Pagination and query lifecycle

- **FR-001 Unlimited on-demand pagination**: Remove the fixed 120-result cap on Master
  and ensure no equivalent cap exists on Guest/TV. More pages are fetched only on user
  scroll/navigation or manual request until providers are exhausted. Preserve existing
  default page sizes (Master 12, Guest server 8, max 20 per provider request).
- **FR-002 Master auto-scroll and manual Load more**: Auto-load triggers from an
  IntersectionObserver on the scroll container sentinel plus a scroll/resize fallback,
  throttled and sequence-guarded, and refills short pages when the viewport is not yet
  filled (bounded empty-page budget). A visible, accessible **Load more** button is
  present whenever a next cursor exists, including while auto-load is active; it is
  disabled while loading and acts as retry after errors/pauses.
- **FR-003 Guest auto-scroll and manual Load more**: Replace the non-button sentinel with
  an accessible `<button>` that remains available whenever a next cursor exists. Auto
  load uses IntersectionObserver + scroll/resize fallback, in-flight/stale guards,
  bounded continued fetching for empty pages, exponential retry, and pauses after
  repeated no-progress pages until manual retry.
- **FR-004 TV artist-results pagination**: The read-only TV artist-results overlay
  paginates beyond 120 results with the same automatic-load behavior and a visible
  manual Load more control, disabling/hiding controls while loading or when exhausted.
- **FR-005 Cursor integrity and recovery**: Cursors are opaque, bounded, validated, and
  bound to the normalized query, artist filter and provider set. Repeated cursors and
  empty pages never loop forever. If a cursor's server-side search state expired (LRU
  eviction or restart), Master/guest receive a structured `cursor_expired` error and
  restart the query from the first page once with a localized refresh notice; a second
  failure falls back to manual retry. Provider errors return safe messages; partial
  provider failures still return available results.
- **FR-006 Backend paging across merged sources**: The backend tracks independent
  per-source cursors, requests only from sources that still have cursors, refills up to
  the requested page size with a bounded number of provider calls, deduplicates within
  and across loaded pages, and never returns a cursor that repeats the current one.

### Clickable artists and artist results

- **FR-007 Canonical artist metadata everywhere**: Use `artist` as the canonical field
  for search results, suggestions, queue proposals, current playback and history with
  backward-compatible `serde(default)` fields and an `author` deserialization alias for
  old payloads. Pending proposals, current playback and playback history in party
  snapshots expose `artist` from host metadata. Blank/control-only artists are omitted.
  Artist text remains untrusted and is rendered as text, never HTML.
- **FR-008 Clickable artist on all surfaces**: Render a focusable button/link with an
  accessible name when an artist is known on: Master search results, suggestions,
  collection/Sounds tracks, queue panel, history rows, now-playing dock (desktop and
  mobile) and expanded now-playing modal; Guest search results, suggestions, queue rows,
  now-playing bar and sheet; TV now playing and queue rows. Clicking/tapping does not
  trigger the row's add/remove/other action.
- **FR-009 Artist results action**: On Master, clicking an artist switches to the Search
  workspace, sets the query to the artist name, applies an artist filter chip and runs
  the artist search. On Guest, it switches to the Search tab (closing the now-playing
  sheet if open), prefills the query with the artist name, applies the chip and runs the
  search. On TV, it opens a read-only overlay listing tracks by that artist with
  pagination, quality labels and badges, plus close/Escape/remote back; no queue/add
  controls or mutations are exposed.
- **FR-010 Artist filter semantics**: The search API accepts an optional bounded
  `artist` filter (max 200 Unicode scalars, no control characters). Provider queries
  combine the artist name and optional user keywords; returned results are filtered to
  matching artists using normalized artist identity (case/accents, `- Topic`/`VEVO`
  channel suffixes, featured-artist splits and similarity threshold), and host local
  collection matches are included where available. Removing the chip clears the filter
  and re-runs the current query; changing the query preserves the explicit visible chip
  until removed; clearing search/opening another artist resets/replaces it.
- **FR-011 Artist results presentation**: Artist results show the artist filter chip,
  result count/loading/error states, merged rows, album groups when metadata exists,
  quality labels and Cached/Local badges. On TV the overlay is read-only, keyboard/remote
  navigable and dismissible.

### Suggestions, icons and artist metadata cache

- **FR-012 Structured suggestions**: `/api/suggest` and the Master suggestion command
  return structured suggestions (`kind: "artist" | "query"`, `text`, optional `artist`,
  `provider`, `icon_url`, `cached`, `local`) instead of only strings, with client-side
  normalization accepting legacy string entries. Artist suggestions are deduplicated by
  normalized artist identity and sourced from host collection/history/cached artist
  metadata, provider suggestion items marked as artist/channel when available, and
  cached author metadata from recent searches. Keep the existing maximum of 8
  suggestions and preserve cached/local badges.
- **FR-013 Artist suggestion icons/logos**: Every artist suggestion renders an icon:
  cached same-origin artist avatar when available, otherwise a bundled provider logo
  (YouTube/SoundCloud/Local) or monogram fallback. No external image URL is loaded
  directly by Master, Guest or TV; optional avatar URLs are host-proxied/cached
  same-origin URLs and must respect the guest CSP. Missing/failed icons fall back
  without layout breakage or blocking suggestions.
- **FR-014 Artist filter chip**: Selecting an artist suggestion applies a visible
  removable chip (artist name, icon, remove button with localized accessible label) in
  Master, Guest and TV artist results. The chip is keyboard/pointer removable, persists
  across pagination and provider filter changes, cannot be hidden while active, and is
  announced when applied/removed.
- **FR-015 Artist metadata cache**: Maintain a bounded LRU artist metadata cache
  (default 2,048 entries, 7-day TTL, persisted atomically under the app cache directory;
  corrupt/missing files are ignored safely) storing normalized key, display name,
  provider(s), aliases, cached avatar reference, and fetch timestamps. Avatar/metadata
  resolution is lazy (only displayed/clicked artists), single-flight, bounded in
  concurrency, negative-cached, and never performed per keystroke. The cache is shared
  by Master, Guest and TV through the host discovery service and never stores signed
  URLs or secrets.
- **FR-016 Artist metadata refresh**: Artist entries update when fresh provider/host
  metadata is observed; stale/negative entries expire by TTL; cache files are written
  atomically with bounded size and remain optional for operation.

### Cross-source merging, deduplication and albums

- **FR-017 Deterministic normalization**: Normalize title and artist using Unicode
  NFKD accent folding, case folding, `&`/`and` equivalence, punctuation/whitespace
  collapsing and script-safe handling. Strip common video-title noise (official
  video/audio, lyrics, visualizer, HD/HQ, etc.) and move featured-artist credits into
  the artist set. Preserve variant qualifiers (remix/rmx name, live, cover,
  instrumental, karaoke, acoustic, radio edit, extended/edit, sped-up/nightcore/slowed,
  reverb/bass boosted, mashup/medley, demo) so different versions are never merged.
  Normalize artist identity by splitting primary/featured artists and stripping common
  channel suffixes (`- Topic`, `VEVO`).
- **FR-018 Merge match rules**: Two results merge only when normalized titles match
  exactly after noise/featured stripping, or when both normalized titles have at least
  8 characters and are at least 0.92 similar (Jaro-Winkler-style threshold) with
  identical variant sets; artist identity matches (normalized primary artist equality,
  set compatibility, or >= 0.92 similarity on normalized artist); and durations are
  compatible. When both durations are known, the absolute difference must be <= 3
  seconds, or <= 5 seconds and <= 2% of the longer duration. When one/both durations are
  unknown, only exact strong title+artist+variant matches merge. Mismatched variants,
  covers by different artists, and clearly different durations remain separate.
- **FR-019 Merge output and winner**: Merged results expose the primary
  `provider`/`source_id` plus `merge_key`, `sources` (all merged source refs with
  provider/source id, cached/local state, quality when known) and merged metadata.
  Winner selection is deterministic: host-verified cached source first, then known
  quality tier/bitrate, then original interleaved provider order; the primary never
  changes after display due to late lazy quality resolution. Deduplication works within
  a page and across pages of one query; provider filter matches if any merged source
  matches the filter. Merged rows keep cached/local badges and source identity accurate.
- **FR-020 Album metadata only when available**: Add optional album metadata
  (`album`, optional album artist/track number/year/artwork when provider or host
  metadata provides it). Never infer album names from titles/channels. Populate only
  from structured provider/host metadata that actually exists; unavailable fields stay
  null.
- **FR-021 Album grouping view**: When at least two deduped visible results share the
  same normalized non-empty album name and primary artist, group them under an
  accessible album heading/card (title, artist, artwork when available, track count)
  positioned at the first matching result; single-track albums remain ordinary rows
  with optional album metadata text. Grouping never hides/drops results, preserves
  result order within groups, updates stably as pages append, and is applied on Master,
  Guest and TV artist results. No album grouping occurs without metadata.

### Guest queue state (anti-double-add)

- **FR-022 Snapshot-derived queue button state**: Guest search result rows derive a
  track state from the authoritative snapshot: `playing` when `current_playback`
  matches `provider:source_id`; `queued` when `pending_proposals` contains a matching
  `provider:source_id`; `submitting` for an in-flight submit for that key; `unavailable`
  for unsupported/local-only sources; otherwise `idle`. Buttons are disabled and
  labelled Queued/Playing/Adding… while queued, submitting or playing. Never re-enable
  on a timer after a successful submit.
- **FR-023 Reconcile on snapshots and re-renders**: Recompute states on every snapshot
  (including reconnect/resync), after append/filter/suggestion renders and when rows are
  recreated. Host removal of a queued proposal unlocks the button; when a track moves
  from queue to playback it switches Queued -> Playing; once it is neither queued nor
  current playback it returns to idle/Queue. If the host rejects or the connection fails
  or no acknowledgement/snapshot arrives within a bounded timeout, clear submitting and
  show a localized error; successful submission stays locked until authoritative state
  changes.
- **FR-024 Single-flight, no duplicate submissions**: Rapid double-taps and repeated
  Enter/click events send at most one proposal per track key per guest. Server fairness
  and one-title-per-participant-per-round rules remain unchanged; no new cross-user
  duplicate restriction is added. Master search/history/collection queue buttons use
  the same snapshot-derived semantics so queued/playing states stay consistent across
  surfaces.

### Quality and format labels

- **FR-025 Structured quality metadata**: Search results expose optional structured
  quality info (`tier`: lossless/high/medium/low/unknown; optional `codec`, `container`,
  `bitrate_kbps`, `protocol`), never signed stream URLs, host paths or raw provider
  errors. UI renders localized human labels only from structured fields (for example
  codec + bitrate, container, lossless tier, HLS protocol) and shows the best known
  quality across merged sources.
- **FR-026 Immediate hints where free**: Populate quality immediately without extra
  network calls when already available: SoundCloud transcoding metadata from the search
  payload, host-cached audio extension/sidecar metadata, and local collection
  extension/metadata (lossless formats flagged as lossless; bitrate when known, format
  only otherwise). Cached/local results show their label immediately.
- **FR-027 Lazy batched resolution with no per-row eager calls**: Do not resolve quality
  for every result during search rendering. Master, Guest and TV observer only visible or
  expanded rows, debounce requests (default ~120 ms), batch at most 20 items per call
  with bounded provider concurrency (max 2 per provider), skip cached/in-flight/
  negative-cached keys, and cancel/skip offscreen work. YouTube/SoundCloud resolution
  returns metadata summaries only (no download, no signed URL exposure). Unresolved
  rows show no fake quality; failures hide the label or show an accessible unavailable
  state per locale.
- **FR-028 Quality cache and API**: Add a bounded LRU quality cache (default 4,096
  track keys, 24-hour positive TTL, 10-minute negative TTL, persisted atomically in the
  app cache directory, shared across Master/Guest/TV). Provide a batch resolution
  command (`resolve_music_quality`) and protected guest endpoint
  `POST /api/quality` (session-authenticated, max 20 validated provider/source ids,
  provider allowlist `youtube`/`soundcloud`/`local`, body limit/rate gate) returning
  structured resolved/unavailable/unsupported statuses. TV uses the same protected
  endpoint read-only.

### Cached/Local badges, i18n and accessibility

- **FR-029 Cached/Local badges on all new surfaces**: Show accessible text badges
  (with title/ARIA, not color-only) on artist results, album group tracks/headers,
  suggestions, queue rows, history rows and now-playing surfaces across Master, Guest
  and TV, in addition to existing search surfaces. Cached means host-verified cached
  audio exists; Local means local-folder origin or `local` provider. Reuse/extend
  `SearchSourceBadges` in Master and equivalent badge rendering in Guest/TV.
- **FR-030 Host-verified badge authority**: Cached/local flags come only from host
  metadata/cache and are exposed in party snapshot views (pending proposals, current
  playback, history) with serde defaults and safe values (`origin: "cache" | "folder" |
  null`). Guest-submitted payloads must never set or override cached/local flags;
  artist text from guests remains bounded/sanitized metadata only. Missing metadata
  shows no badge.
- **FR-031 i18n-ready strings**: All new and newly touched user-facing strings in
  Master and embedded Guest/TV pages are externalized in English-source catalogs with
  typed/stable keys (`search.*`, `discovery.*`, `quality.*`, `badges.*`, album/artist
  actions/errors/aria labels). No new hardcoded literals in UI code. Backend new errors
  return machine-readable `code` fields (with safe English fallback) that clients map
  to localized strings. Invalid/missing catalog keys have a clear fallback in tests.
- **FR-032 Accessibility and responsive behavior**: New controls preserve keyboard
  navigation (suggestions, artist links, removable chip, load more, album headers, TV
  overlay), visible focus, screen-reader names/live announcements for loading/errors/
  chip/quality updates, 44px-ish touch targets where existing layout permits, reduced
  motion friendliness, and no horizontal overflow on mobile. TV overlay is dismissible
  with Escape/remote back and traps/returns focus appropriately.

### Shared service, caching, HTTP pooling and security

- **FR-033 Shared discovery service**: Instantiate one shared discovery/search service
  in the Master app state and share it between Tauri commands (search, suggestions,
  quality, artist metadata) and the guest server's `GuestSearchProvider` adapter
  (serving Guest and TV). No per-command reconstruction of clients/caches; read paths
  must not block the UI thread or playback pipeline (provider work stays on bounded
  blocking workers).
- **FR-034 LRU search/suggestion caches**: Keep bounded in-memory LRU caches with TTL:
  search query state (default 64 query states, 10-minute idle TTL, bounded merged result
  budget 2,000 results across entries) keyed by normalized query + artist filter +
  provider mask; suggestions (default 256 normalized prefixes, 5-minute TTL) keyed by
  normalized prefix + artist context. Cache successful results/pages only; do not cache
  transient provider errors; provider health and duration-filter settings still apply.
  Eviction/expiry recovers via FR-005.
- **FR-035 In-flight deduplication**: Coalesce identical concurrent requests (same
  search query/page, suggestion prefix, quality key batch items, artist metadata key)
  so only one provider operation runs and all waiters receive the same outcome; manage
  timeouts/errors without poisoning later requests; distinct queries are not serialized
  globally. Preserve per-session concurrency/rate gates in the guest server and bounded
  provider concurrency.
- **FR-036 Shared HTTP agent/pooling**: In `party-media`, introduce a shared HTTP client
  pool using the existing `ureq` dependency with a small fixed set of timeout profiles
  (control/search/metadata, download, thumbnail) that reuses pooled keep-alive
  connections. Refactor download, thumbnail, SoundCloud anon HLS/segment/control,
  SoundCloud official transport, Invidious transport and lyrics fetches to use the
  injected/shared agents; remove per-request and per-HLS-segment agent construction.
  Keep injectable test transports so offline tests remain deterministic.
- **FR-037 Validation and security**: Validate all new inputs server-side: artist
  filter length/control chars, cursor length/integrity, suggestion length, quality batch
  size/provider allowlist/source ids, album/artist strings bounded. Reject arbitrary URLs
  and never accept guest-supplied quality/stream URLs or cached/local flags. Guest
  listener exposes no host/admin operations; TV overlay uses only authenticated read-only
  search/quality calls; CSP and same-origin rules remain enforced; no queries, tokens,
  signed URLs or local paths are logged.
- **FR-038 Docs and contracts**: Update developer/user documentation affected by search
  discovery behavior (architecture, guest/host guide) and `docs/developer/versions.md` if
  stable crates are added for normalization/similarity. Document cache contracts so 022
  can migrate JSON caches to SQLite without changing DTOs.

## Key Contracts

### Search request/response

- Master command arguments: `query: string`, `cursor: string | null`, `limit?: number`
  (1..20), optional `artist?: string | null`.
- Guest `POST /api/search` body: `{ "query": string, "cursor"?: string, "artist"?: string }`.
- Page response: `{ results: SearchResult[], next_cursor: string | null,
  artist_filter: string | null, duration_filter?: { enabled, minutes } }`.
- `SearchResult`:
  `{ provider, source_id, title, artist: string | null, duration_secs: number | null,
  thumbnail_url: string | null, cached: boolean, origin?: "cache" | "folder" | null,
  local: boolean, album?: string | null, album_artist?: string | null,
  track_number?: number | null, year?: number | null, merge_key: string,
  sources: SearchSource[], quality?: QualityInfo | null }`
  where `SearchSource` repeats provider/source_id/cached/origin/quality for each merged
  candidate. Legacy `author` is accepted as a deserialization alias; updated clients read
  `artist`.

### Suggestions and quality

- Suggestion item:
  `{ kind: "artist" | "query", text: string, artist?: string, provider?: string,
  icon_url?: string | null, cached: boolean, local: boolean }`; client normalization
  also accepts legacy string entries.
- Quality info:
  `{ tier: "lossless" | "high" | "medium" | "low" | "unknown", codec?: string,
  container?: string, bitrate_kbps?: number, protocol?: string }`.
- `POST /api/quality` and Master `resolve_music_quality` input:
  `{ items: [{ provider, source_id }] }` (<= 20); output:
  `{ results: [{ provider, source_id, status: "resolved" | "unavailable" |
  "unsupported", quality?: QualityInfo }] }`.
- Structured error body adds optional `code` (`cursor_expired`, `invalid_artist`,
  `invalid_quality_batch`, etc.) while keeping safe `error` text; cursor expiry uses
  HTTP 409 for guest and a structured error for Master.

### Snapshot additions

- `PendingProposalView`, `PlaybackView` and `PlaybackHistoryEntry` gain
  `artist: Option<String>`, `cached: bool` and `origin: Option<"cache" | "folder">`,
  all `serde(default)`; values are host-verified. Existing fields and audit/skip
  semantics are unchanged.

### Cache defaults (constants, not user settings in 021)

- Search LRU: 64 states / 10 min idle / 2,000 merged results; suggestions LRU: 256
  prefixes / 5 min; quality LRU: 4,096 keys / 24h positive / 10 min negative; artist
  metadata LRU: 2,048 entries / 7 days; provider quality/artist concurrency: 2 per
  provider; quality batch max 20.

## Decisions and Assumptions

- **TV search scope**: The party screen remains a read-only display with no general
  search workspace in 021; pagination and artist discovery on TV are delivered through
  the read-only artist-results overlay plus author links in now playing/queue. The
  shared 024 UI can later add a full search workspace using the same contracts.
- **Cross-page merge state**: Merged result ordering and dedupe are maintained in a
  bounded server-side search state per query; clients also ignore repeated `merge_key`
  entries defensively. Cache eviction yields one clean restart (FR-005), never gaps or
  duplicate rows.
- **Similarity/normalization libraries**: Use stable `unicode-normalization` (NFKD
  accent folding) and `strsim` (Jaro-Winkler-style similarity) if adopted at
  implementation time, pinned and recorded in `docs/developer/versions.md`; thresholds
  are constants covered by fixture and property-based tests.
- **Quality source of truth**: Quality labels summarize best available audio-only
  format at resolution time; they do not guarantee the exact fallback format chosen
  later on a 403 download retry. Signed URLs never leave the host/backend layer.
- **Quality/artist persistence**: 021 stores bounded atomic JSON caches under the
  existing application cache directory; 022 may migrate storage to SQLite behind the
  same service interface without changing DTOs or clients.
- **Local collection in discovery**: Master merges host local/cached collection matches
  into artist/search discovery where available with Local/Cached badges. Guests/TV see
  Local badges only when the host includes host-verified local/cached metadata; guests
  still cannot queue local-only tracks.
- **No new UI settings**: Cache sizes/TTLs, batch limits and thresholds are code
  constants covered by tests; no settings screen is added in 021.
- **Existing provider/fairness rules**: Search provider fallback/health behavior,
  duration filter, fair queue scheduling, one proposal per participant per round and
  guest session/auth rules are preserved.
- **No telemetry**: Cache hit/miss and provider resolution counts are local diagnostics
  only and are not transmitted.

## Non-Goals

- Dedicated album browsing/search workspace, playlists and recommendations.
- Offline provider search; offline local collection search beyond existing behavior.
- Reading arbitrary file tags/ID3 beyond existing collection metadata (covered by 022).
- Replacing provider search APIs or adopting new media providers.
- Full shared component/i18n package migration (covered by 024) or guest visual redesign.
- Queue fairness changes, skip voting changes or new cross-user duplicate restrictions.

## Success Criteria

- A user can paginate well beyond 120 unique results on Master, Guest and TV artist
  results using auto-scroll and manual Load more, with no duplicate requests/rows and
  clean recovery from errors/empty pages/expired cursors.
- A guest Queue action is emitted at most once per track while queued/playing and stays
  disabled until authoritative state shows it was played or removed; Master matches.
- Artist names are clickable on every listed surface and open correctly scoped artist
  results with a removable filter chip; TV opens a read-only overlay.
- Duplicate YouTube/SoundCloud results merge deterministically with normalization rules;
  remixes/covers/wrong durations stay separate; albums group only with metadata.
- Artist suggestions display icon/logo/fallback and filter chips work by pointer and
  keyboard.
- Quality labels appear without eager per-row provider calls, use cached/immediate
  hints, respect batch/concurrency limits and persist across restarts.
- Cached/Local badges appear on all new surfaces from host-verified only metadata.
- Concurrent identical Master/Guest/TV requests result in one in-flight provider call;
  LRU/TTL caches behave as specified; no per-request media HTTP agent construction
  remains in scoped paths.
- All new strings are externalized, accessible, and pass the lead-run checks:
  `just check-all`, `just test-all`, `just build-web`, `just check-docs`.
