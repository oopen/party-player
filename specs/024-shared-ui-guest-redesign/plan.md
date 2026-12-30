# Implementation Plan: Shared UI Library, Built Guest/TV Apps and Guest Redesign

**Branch**: `feature/019-roadmap` (spec 024) | **Date**: 2026-12-29 |
**Spec**: [spec.md](spec.md)

## Technical Context

Current state observed on `feature/019-roadmap`:

- **Master**: `apps/master` is a Tauri 2 + SvelteKit 3 static SPA (Svelte 5
  runes, Tailwind CSS 4, `@lucide/svelte`, `clsx`, `tailwind-merge`). Most UI lives
  in `apps/master/src/routes/+page.svelte` (~9.4k lines) plus 15 components in
  `src/lib/components/` and string/class helpers in `src/lib/ui.ts`; all strings
  are hardcoded English. `layout.css` defines tokens duplicated in the guest pages.
- **Guest/TV**: `crates/party-server/src/guest/index.html` (~5.4k lines) and
  `screen.html` (~2.6k lines) are self-contained HTML/CSS/vanilla-JS documents
  embedded with `include_str!`. `http.rs` serves them and a single CSP containing
  `script-src 'unsafe-inline'; style-src 'unsafe-inline'`. There is no asset
  pipeline, versioned URL, ETag/304, manifest or service worker.
- **Guest protocol**: `party-server` defines protocol v2 (`GuestSyncView`,
  `GuestPlaybackView`, `GuestPresence`, `GuestInviteView`, `GuestSearchItem`,
  `GuestServerMessage`) and REST endpoints (`/api/sync`, `/api/search`,
  `/api/lyrics/current`, `/api/thumbnail/...`). The guest page still fetches and
  renders lyrics inside its Now Playing sheet and has no shared components.
- **Thumbnails**: `HostThumbnails` in `apps/master/src-tauri/src/lib.rs` downloads
  JPEG/PNG/WebP/GIF into `cache_root/thumbnails/{provider}-{safe_id}-v2.img` with a
  2 MiB upstream cap but no size/entry bound, no pruning and no resized/WebP/AVIF
  variants. `crates/party-media/src/thumbnail.rs` has safe fetch/type helpers.
- **Build/CI**: `pnpm-workspace.yaml` already includes `apps/*` and `packages/*`
  but `packages/` does not exist. `just build-web` builds only Master. CI
  (`ci.yml`) builds Master in the `rust` job and again in the `js` job; the
  `tauri` job runs Tauri's `beforeBuildCommand` (`pnpm build`) a third time. The
  release workflow rebuilds the frontend in every desktop/Android matrix job.
- **Backend shell**: `apps/master/src-tauri/src/lib.rs` is ~11.6k lines containing
  state, settings, commands, guest server/tunnel wiring, playback controller,
  downloads/prefetch/cache, search, lyrics, notifications, likes/history, analysis
  and tests, alongside existing `collection.rs`, `update.rs`, `android_*` and
  `media_controls.rs` modules.
- **Tests**: no committed JS tests today; `just test-js` only runs the root
  placeholder and workspace `test` scripts. No TypeScript generation from Rust.

## Target Architecture

```text
packages/ui (@party-player/ui)
  tokens.css + Tailwind @theme + base.css
  components (Svelte 5 + Bits UI wrappers + Lucide)
        ^                         ^
        |                         |
apps/master (SvelteKit SPA)   apps/guest (Vite multi-page: guest + screen)
  routes/workspaces lazy        src/guest, src/screen, shared shell
  packages/shared               packages/shared
        ^                         |
        |                    build/guest/ (HTML, /assets/*, manifests, sw.js, icons)
        |                         |
        |                    party-server/build.rs -> OUT_DIR embedded asset table
        |                         |
        +---- packages/shared/src/generated/*.ts <--- ts-rs writes from party-core/node/server
```

### 1. Workspace and package layout

- **Root**: keep `pnpm-workspace.yaml` (`apps/*`, `packages/*`). Add workspace
  scripts (invoked only through `just`) and lock all new dependencies with stable,
  exact versions recorded in `docs/developer/versions.md`.
- **`packages/ui`** (`@party-player/ui`):
  - `src/lib/index.ts` re-exports components, utilities (`cn`, `clamp`,
    `clamp01`, `seedIndex`, `avatarGradient`, `artworkGradient`, `initials`) and
    types; package `exports`/`svelte` points at source so Vite compiles it in both
    apps.
  - `src/styles/tokens.css`: the single token source (colors, gradients, text,
    borders, accent, semantic states, provider colors, system font stack, radii,
    spacing, elevation, z-layers, motion, focus, safe-area helpers, 44px touch
    target utility). `theme.css` maps tokens into Tailwind v4 `@theme`; `base.css`
    holds reset/base layer and reduced-motion/media rules.
  - `src/lib/components/`: primitives and domain components from FR-004.
  - `src/lib/stores/toast.svelte.ts` (generic toast store) and
    `src/lib/i18n/svelte.svelte.ts` (thin rune adapter over `packages/shared/i18n`).
  - `tests/` with Vitest + `@testing-library/svelte` + jsdom + `axe-core`.
- **`packages/shared`** (`@party-player/shared`):
  - Pure TypeScript, zero Svelte/Tauri/Rust imports and no runtime dependencies.
  - `src/search/` (normalization, merge, pagination state machine, suggestions),
    `src/format/`, `src/queue/`, `src/likes/`, `src/notifications/`,
    `src/i18n/` (catalog, translator, locale store-free helpers), `src/protocol/`
    (runtime guards + `parseServerMessage`), `src/generated/` (ts-rs output).
  - `tests/` mirroring modules; deterministic fixtures.
- **`apps/guest`** (`@party-player/guest-web`):
  - Vite + Svelte 5 + TypeScript multi-page app:
    - `index.html` + `src/guest/main.ts` for `/` and `/join`.
    - `screen.html` + `src/screen/main.ts` for `/screen`.
    - `src/lib/` guest stores (connection/session/search/playback/notifications/
      likes/ui), views (Join, Search, Queue, Room, NowPlayingSheet, MiniPlayer),
      screen views (Hero, Queue, Lyrics, Invite, HUD), PWA registration.
    - `public/icons/` generated/checked-in PWA icons (192/512/maskable) and logo;
      manifests and `sw.js` generated by a small Vite build plugin from the real
      asset graph/build id, not hand-maintained lists.
    - `vite.config.ts`: inputs `{ guest: 'index.html', screen: 'screen.html' }`,
      `build.outDir` = repo root `build/guest`, `emptyOutDir`, `manifest: true`
      (or custom `asset-manifest.json`), no source maps in production,
      deterministic asset names/hashes, Tailwind plugin with
      `@source '../../../packages/ui/src'` and app sources.
  - No monolithic files remain under `crates/party-server/src/guest/` after
    migration; delete `index.html`/`screen.html` from that directory (keep the
    directory only if needed for generated build; preferred output is repo
    `build/guest`).
- **Master**: add workspace deps `@party-player/ui`, `@party-player/shared`;
  `layout.css` imports UI tokens/base + Tailwind and `@source`s UI sources; remove
  local token/helper/component duplication as views migrate.

### 2. UI design system and components

- **Bits UI evaluation (FR-002)**: At implementation start prototype a Dialog/Sheet
  and Tabs from the latest stable Bits UI release in `apps/guest` with the strict
  CSP below. Check: official docs/release/license pinned in versions.md, Svelte 5
  runes support, tree-shaken JS size, focus trap/restore/Escape, no inline
  `<style>`/`style=` that strict CSP blocks, and behavior with `prefers-reduced-
  motion`. If all pass, adopt and wrap; if CSP or stability fails, record evidence
  and implement Dialog/Sheet/Tabs primitives using native `<dialog>`/details plus
  explicit focus trap/restore, keeping the same package API.
- **Token rules**: dark-only `color-scheme: dark`; text contrast checked against
  surfaces (body ≥4.5:1, large/UI ≥3:1); no external font fetch (system stack;
  self-hosted WOFF2 only if later added with `font-src 'self'`); no
  `backdrop-filter` tokens; motion tokens only transform/opacity 120–200 ms; global
  `@media (prefers-reduced-motion: reduce)` disables animations/transitions and
  scroll-behavior.
- **Component list** (minimum):
  - Primitives: `Button`, `IconButton`, `Badge`, `Chip`, `Surface`/`Panel`,
    `Input`/`SearchField`, `Combobox`/`Suggestions`, `Tabs`, `Modal`/`Dialog`,
    `Sheet`, `ConfirmDialog`, `Tooltip`, `DropdownMenu`, `Switch`, `Slider`,
    `Progress`, `Skeleton`, `Spinner`, `EmptyState`, `Avatar`, `ToastRegion`.
  - Domain: `TrackArtwork` (`<picture>` variants + lazy/async/fallback gradient),
    `NowPlayingBackdrop` (gradient + image, no blur), `WaveformProgress` (static
    canvas/SVG peaks + transform progress, optional seek callback for Master),
    `NowPlayingDeck` (`compact`/`expanded`/`screen`; metadata, like, skip summary,
    actions snippet), `QueueList`, `MemberList`, `SkipVotePanel`, `SearchResultRow`,
    `TrackStatusBadges`, `SearchSourceBadges`, `NotificationList`, `VirtualList`,
    `AppHeader`, `BottomNav`.
- **Now Playing parity**: one component tree and token scale for Master compact
  bar/expanded overlay, Guest mini player/sheet, and Screen hero. Master passes
  host-only snippets (volume, remove, lyrics toggle, expand) only at call sites in
  `apps/master`; `packages/ui` itself never imports Tauri. Guest variant hides seek
  and host actions.
- **VirtualList**: pure `computeWindow`/`computeRange` helper in `packages/shared`
  (threshold >40, fixed/estimated row height + measurement support, overscan ~6)
  and Svelte component using spacer rows + `transform`, preserving focused row by
  key and accessible list/listitem semantics. Shared tests cover window boundaries,
  scroll jumps, prepend/append, stable keys and focus retention.

### 3. Shared TypeScript logic

- **Framework-free APIs** (examples, exact signatures finalized in code):
  - `search/normalize.ts`: `normalizeText`, `normalizeQuery`,
    `dedupeResults`, `mergeSearchResults`, `searchKey`.
  - `search/pagination.ts`: `createSearchController`/reducer handling
    `submit(query)`, `loadMore()`, `nextPage`, latest-query-wins generation token,
    in-flight cancel/ignore, cursor dedupe, error/retry/status; UI-agnostic.
  - `format/`: `formatDuration(seconds)`, `formatClockTime`, `formatRelativeTime`,
    `formatBytes`, `providerLabel`, `truncate`, `initials`, `seedIndex`,
    `avatarGradient`, `artworkGradient`.
  - `queue/`: `groupQueueByRound`, `turnStatus`, `isUpNext`, queue counts/labels.
  - `likes/`: `likeKey(provider, sourceId)`, `isLikedBy`, `likeCountLabel`,
    `optimisticLike`.
  - `notifications/`: `sortNotifications`, `filterNotifications`,
    `groupNotifications`, `categoryLabel`, `shouldShowSkipNotice(seen, playbackId)`,
    `capToasts`.
  - `i18n/`: `createTranslator(messages, locale)`, typed key map, interpolation,
    plurals, `resolveLocale`, locale persistence key, `formatDate`/`formatTime`/
    `formatNumber`/`formatRelativeTime`.
  - `protocol/`: guards for each `ServerMessage` variant and REST payloads; safely
    reject/ignore malformed values, never interpret strings as HTML.
- **Authority boundary**: all Rust-side authority remains in `party-core`/
  `party-node`/`party-server`. Shared TS only derives display state and mirrors
  normalization rules from spec 021 for presentation/fallback; tests assert
  deterministic behavior.
- **i18n catalogs**: `packages/shared/src/i18n/en.ts` namespaced
  (`common`, `a11y`, `master`, `guest`, `screen`, `errors`) with typed keys; apps
  instantiate translator from locale detection (`navigator.languages`, `localStorage`
  key `party-player.locale`, fallback `en`) and keep `<html lang>` updated. Migrate
  all strings in touched Master surfaces and all Guest/Screen UI; no catalog strings
  in JSX-like markup directly. Tests verify interpolation, plural forms, missing
  fallback and catalog key usage.

### 4. Generated types from Rust (FR-011)

- **Evaluation criteria**: serde fidelity (rename_all/tag/untagged/default/skip),
  optional/generic/recursive structs, TypeScript 7/Svelte content-mapper
  compatibility, build/runtime footprint, licence, stability, CI ergonomics.
- **Decision**: adopt `ts-rs` (stable, exact pinned in `versions.md`) over
  `specta`. Rationale: derive-based export of existing serde DTOs fits
  `party-core`/`party-node`/`party-server`/Tauri command DTOs without pulling in
  Tauri command-binding machinery; zero runtime dependency; generated files are
  plain `.ts` unions/interfaces. Revisit `specta` only if end-to-end command binding
  is later required.
- **Scope/mechanics**:
  - Add `ts-rs` derives behind a `ts` Cargo feature (or direct dependency if
    feature propagation is too invasive) on guest-safe DTOs: `GuestPlaybackView`,
    `GuestSyncView`, `GuestWaveformView`, `GuestPresence`, `GuestInviteView`,
    `GuestSearchItem`, `GuestSearchPage`, `GuestSearchDurationFilter`,
    `GuestLyrics`, `GuestLyricsLine`, server message/action wire types, and shared
    snapshot/party/notification/history/settings/collection/search DTOs used by
    Master.
  - Export target `packages/shared/src/generated/` via a deterministic `cargo test
    --features ts export_bindings` (or `just types-generate`); commit generated
    files. `just check-types` exports to a temp dir and diffs against committed
    files; wire into `check-js`/`check-all` (coordinate with lead/CI).
  - `apps/master/src/lib/api.ts` (or split domain API modules) imports generated
    types; hand-written wrappers keep Tauri `invoke`/event names. Guest protocol
    imports generated types plus runtime guards.
  - DTO changes in specs 020–023/025 are regenerated after merge; never hand-edit
    generated files. No wire-format changes in this spec.

### 5. Guest/Screen build and `party-server` embedding

- **`build/guest` contract**:
  - `index.html` (Guest), `screen.html` (Screen), `assets/<name>-<hash>.{js,css}`
    and shared chunks, `manifest.webmanifest`, `screen.webmanifest`, `sw.js`,
    `icons/*`, `asset-manifest.json` containing `{ buildId, files: [{ path, hash,
    bytes, contentType, immutable }], entries: { guest, screen } }`.
  - Build ID = deterministic hash over sorted asset content hashes (no timestamps);
    `sw.js` embeds the precache list/build ID so every frontend change invalidates
    the shell; HTML files reference only hashed assets.
  - Vite production build emits no source maps and keeps ES target compatible with
    target WebViews (Android WebView, Tauri WebKitGTK/WebView2, modern TV browsers);
    avoid top-level await/features unsupported by older TV browsers or document
    minimum versions.
- **Build-time validation** (`scripts/check-web-build.mjs`, invoked by
  `just build-web` and/or `check-js`): parse emitted HTML with a small HTML parser
  (or strict regex checks tested by fixtures) to assert: no inline `<script>`
  without external `src`/body content, no `<style>` blocks, no `style=` attributes
  whose content would be blocked (warn/fail on static style attributes; allow
  CSSOM-only runtime updates), all `src`/`href` asset paths resolve in the manifest
  and exist, no external URLs, no source maps, manifests/icons exist, SW precache
  matches manifest hashes, and size budgets pass. Delete build on failure? Keep
  output for debugging, exit non-zero.
- **`just` orchestration**:
  - `build-web` runs Master build and Guest/Screen build once (checks
    `PARTY_WEB_PREBUILT=1`: verify required files exist and are non-empty, skip
    build; otherwise run both). `clean-dist` includes `build/guest`.
  - `build-guest` builds only `apps/guest` to `build/guest`; `build-master` builds
    only Master.
  - Rust recipes that compile/test `party-server` or Tauri (`check-clippy`,
    `test-rust`, `build-tauri-debug`, release scripts) depend on `build-web` (just
    dependency or explicit guard) so fresh checkouts work; `check-rust` (fmt +
    clippy) must not fail due to missing embed. `build.rs` remains the final guard.
  - Tauri `beforeBuildCommand` switch from `pnpm build` to a small wrapper that runs
    root `build:web` unless `PARTY_WEB_PREBUILT=1` verifies existing
    `apps/master/build` + `build/guest`; relative paths resolved from `apps/master`.
    Resolve in implementation with a tiny script called through `pnpm`/`just`; no
    duplicate frontend build in CI prebuilt mode.
- **`crates/party-server/build.rs`**:
  - Read `../../build/guest/asset-manifest.json` from `CARGO_MANIFEST_DIR`; if
    missing/empty, panic with a clear instruction (`run just build-web`).
  - Generate `$OUT_DIR/guest_assets.rs` containing static byte slices for each file
    (`include_bytes!` with absolute/relative path generated into OUT_DIR or a
    generated Rust array/table), a sorted lookup table keyed by normalized route
    (`/assets/...`, `/manifest.webmanifest`, `/icons/...`, `/sw.js`, HTML
    entrypoints), content types, ETag (hash), cache class (`Immutable`, `NoCache`,
    `ShortCache`) and build ID. Reject any manifest path with `..`, absolute paths
    or duplicates at build script time.
  - Emit `cargo:rerun-if-changed=../../build/guest/asset-manifest.json` and all
    listed files so incremental builds refresh embedded bytes.
  - No new runtime crate dependency needed; binary size increase remains bounded by
    budgets (roughly ≤300 KB gzipped assets total target; track in docs).
- **`http.rs` routing and headers**:
  - Keep existing API/session/thumbnail/WS routes and middleware; add static routes
    before/alongside protected routes: `GET /`, `GET /join` -> guest HTML;
    `GET /screen` -> screen HTML; `GET /assets/{*path}` -> embedded hashed asset
    (only exact generated keys, 404 otherwise); `GET /manifest.webmanifest`,
    `GET /screen.webmanifest`, `GET /sw.js`, `GET /icons/{*path}`. Unknown static
    paths 404 (no fallback to guest HTML except `/`/`/join`/`/screen`).
  - Content-Type map: html, js, css, svg, png, webp, avif, json, webmanifest
    (`application/manifest+json`), woff2. Add `charset=utf-8` for text types.
  - Cache policy classes: `Immutable` (hashed `/assets/*`):
    `Cache-Control: public, max-age=31536000, immutable`, strong ETag from embedded
    hash; `NoCache` (HTML, manifests, `sw.js`): `Cache-Control: no-cache`, strong
    ETag, support `If-None-Match` -> `304`; `NoStore` (API/WS) unchanged;
    thumbnails `public, max-age=...` + ETag/304; icons public max-age; never
    `immutable` for HTML/SW.
  - HEAD requests: axum GET route can serve headers/empty body or add explicit HEAD
    handling; conditional `If-None-Match` checked for all ETag-bearing routes; no
    request path logging of tokens; no filesystem access.
  - Replace `CONTENT_SECURITY_POLICY` with strict policy from FR-017; apply to all
    responses (pages/API/errors/thumbnails); keep `Cross-Origin-Resource-Policy:
    cross-origin` only for `/api/thumbnail/*`, `same-origin` elsewhere. Confirm
    `connect-src 'self'` works for same-origin WebSocket in target browsers (test
    in Chromium/Android WebView/Tauri); if a target requires explicit `ws:` scheme,
    document and add scoped scheme without broadening hosts.
  - Rust tests: routes return expected HTML/manifest/SW/asset; 404 unknown/traversal;
    headers/CSP exact string (assert no `unsafe-inline`/`unsafe-eval`); ETag/304;
    cache-control classes; build id matches manifest; old guest tests updated from
    inline page assertions to built-file/route assertions.

### 6. PWA and service worker design

- Manifests: Guest `{ name: 'Party Player', short_name: 'Party Player', start_url:
  '/', scope: '/', display: 'standalone', background_color: '#07060c',
  theme_color: '#07060c', icons: [192, 512, maskable] }`; Screen uses
  `screen.webmanifest` with `start_url: '/screen'`, `display: 'fullscreen'` (or
  `standalone` if browser support demands), same theme/icons.
- `sw.js` generated by Vite plugin (no dynamic `importScripts` remote):
  - Version `party-player-guest-<buildId>`; install precaches `asset-manifest`
    immutable assets, icons, `/`, `/screen`, manifests (network fetch with cache
    `addAll`; tolerate opaque? all same-origin). `skipWaiting()` only after user
    accepts update prompt or on next clean activation; expose `SKIP_WAITING`
    message and `controllerchange` listener.
  - Fetch handler: ignore non-GET, `/api/*`, `/ws`, range requests, cross-origin;
    navigations network-first (short timeout fallback to cached matching shell:
    `/screen*` -> screen shell, `/` or `/join` -> guest shell); hashed assets
    cache-first; other static cache-first with revalidate. Runtime image cache for
    `/api/thumbnail/*` capped (default 64 entries/~12 MiB LRU) if size API used
    carefully; HTTP cache remains primary. Never cache server JSON or auth data.
  - Cache cleanup: activate deletes caches not matching current build ID;
    `clients.claim()` controlled.
  - Registration: only if `'serviceWorker' in navigator` and
    `window.isSecureContext`; on `updatefound`/`waiting` show localized non-blocking
    update toast with "Refresh" (reload after `postMessage({type:'SKIP_WAITING'})`)
    and "Later"; no auto-reload during party. Registration failure is silent with
    optional debug log only on loopback.
  - Secure-context caveat documented in architecture/user guide: plain LAN HTTP
    disables SW/PWA install; hashed assets still cached via HTTP immutable headers;
    HTTPS tunnel/loopback enables PWA.
  - Tests: Node unit test for SW generation (precache list == manifest immutable
    assets, version changes, no API patterns), build validation, manual HTTPS
    verification checklist.

### 7. Thumbnail pipeline (host + clients)

- **Rust**:
  - Move thumbnail module out of `lib.rs` into `thumbnails.rs` (FR-028) with
    `ThumbnailStore` (cache dir, bounded metadata/usage, in-flight `HashMap` of
    `Arc<Mutex<...>>`/notify to dedupe concurrent downloads, LRU eviction by
    mtime/last-access, size and entry caps: 256 MiB / 4096 files, `.part` cleanup
    on startup/periodic housekeeping). Use atomic writes as today.
  - Decoding/encoding: add stable image crate feature(s) for decode + WebP encode
    (exact version pinned in `versions.md`; verify licence/Android/Windows build
    support and `unsafe_code = "forbid"` compatibility in workspace dependencies).
    Produce fixed square variants `sm` 96, `md` 192, `lg` 384, `xl` 640 at quality
    ~75–80, preserving aspect ratio (center-crop or letterbox background; choose
    cover-crop for artwork) and a JPEG fallback original/derived. Use WebP primary.
  - AVIF evaluation/implementation task: benchmark a stable encoder on target CPU
    for 192/384 variants (encoding time, memory, size reduction, Android build
    complexity, decode support in WebView/TV browsers). Adopt only if clearly
    beneficial; encode lazily/on-demand with bounded concurrency or precompute at
    cache-fill time behind a size/CPU gate; otherwise document why WebP+JPEG only
    and keep `<picture>` extensible.
  - Endpoint: keep `GET /api/thumbnail/{provider}/{source_id}` compatible; add
    validated variant selection (`?size=sm|md|lg|xl&format=webp|avif|jpeg`, default
    original/JPEG or content-negotiated format based on `Accept`) returning 400 on
    invalid values, 404 unavailable, 502 provider failure; strong ETag from variant
    content hash and `Cache-Control: public, max-age=604800` (+ `Vary: Accept` when
    negotiated); cross-origin CORP only here. Validate source id/provider exactly as
    today; no traversal.
  - Provider cap remains 2 MiB upstream; derived variants must stay under a smaller
    cap (e.g. 512 KiB each) and fallback to original on decode/encode failure.
  - Cache key includes provider, source id, size and format; eviction touches LRU;
    prune triggered on size/entry overflow and startup; cleanup `.part` on exit.
  - Tests (party-media/party-server/app): decode/encode fixtures, variant
    dimensions/size caps, LRU eviction, in-flight dedupe, ETag/304, invalid
    queries, allowlist preservation, JPEG/WebP fallback.
- **Clients (`TrackArtwork`)**:
  - Render `<picture>`: AVIF source only when generated/marked available (or rely
    on server 406/fallback? `<picture>` does not fall back on decode errors across
    sources reliably; build sources for webp/jpeg always and include avif only when
    plan enables it), `img` with `loading`, `decoding="async"`, explicit dimensions
    (`width`/`height` or aspect container), `fetchpriority="high"` only for current
    track hero/cover. Gradient placeholder behind image; `onerror` hides broken
    image; `alt=""` for decorative/art with adjacent title or localized accessible
    title when standalone.
  - Bound in-memory client cache (`Map` LRU ≤256 entries) for loaded URLs/state;
    avoid regenerating URLs per tick (derive from provider/source id only).

### 8. Guest and TV UX composition

- **Guest state model** (`apps/guest/src/lib/state/`):
  - `session.svelte.ts`: invite fragment exchange (`POST /api/session`), identity
    recovery (`/api/me`, local nickname), join/pending/member status,
    leave/terminal close handling.
  - `connection.svelte.ts`: WebSocket lifecycle (protocol v2), exponential backoff
    with jitter, native heartbeat expectations, visibility/online handlers, REST
    fallback polling only while WS unavailable, status states (`connecting`,
    `live`, `reconnecting`, `offline`, `ended`), serialized command queue.
  - `party.svelte.ts`: snapshot/playback/waveform/presence/invite stores updated
    from `parseServerMessage`; playback extrapolation anchor (`playback_id`,
    position, playing/paused/preparing) updated on sync/playback frames and 30 s
    resync; derived UI selectors; no mutation authority.
  - `search.svelte.ts`: uses `packages/shared/search` controller, suggestions
    debounce, provider chips, query cancellation, pagination dedupe/retry, queue
    submission state.
  - `ui.svelte.ts`: tabs, sheet open/close, leave dialog, back-button integration
    (history state/popstate; closes top dialog/sheet before app exit; coordinate
    with spec 020), skip-notice seen set, update prompt.
- **Guest views**:
  - Join/Setup: invite check spinner, party name, display name form (maxlength 40,
    autocomplete off, enter hint, validation, error/retry), join button, TV screen
    link, pending approval card, terminal/ended states.
  - Shell: `AppHeader` (brand, party name, connection pill with aria-live status),
    skip notice banner (Skip/Keep/dismiss with accessible labels), main tab panel,
    `MiniPlayer` dock above `BottomNav` (Search/Queue/Room with queue badge).
  - Search: `SearchField` + combobox suggestions (keyboard up/down/Enter/Escape,
    aria-activedescendant), provider chips (`All`, `YouTube`, `SoundCloud`,
    aria-pressed), status/hint/error, virtualized `SearchResultRow` list with
    artwork/title/author/duration/Cached+Local badges and explicit Add/Queue state
    (queued/pending/disabled, anti-double feedback), infinite-scroll sentinel +
    "Load more" fallback button, empty/loading/error states.
  - Queue: turn card (round, "you're in the mix"/queue a song), skip vote panel
    (meter `<progress>`/bar, counts, threshold hint, Skip/Keep buttons with
    pressed/disabled/busy, outcome), queue empty state + virtualized round-grouped
    listener rows.
  - Room: online count, member rows (avatar/initials, display name, host badge,
    online dot), TV screen link, connection info, leave card + accessible confirm
    dialog; after leave show ended view/rejoin guidance.
  - Now Playing: `MiniPlayer` (art, title/meta, like count, skip button, progress
    line); sheet uses `NowPlayingDeck` expanded variant: backdrop/art, title/meta,
    state pill, like row, read-only waveform/progress + elapsed/duration, skip vote
    panel, close button; no lyrics section/fetch; swipe-down close optional
    (CSSOM/pointer events, no inline styles), focus trap, Escape/back, focus
    restore, safe-area padding.
- **TV Screen** (`apps/guest/src/screen/`):
  - `screen.svelte.ts` reuses protocol parsing/playback anchor from shared/guest
    state logic where framework-free (connection helpers in shared) with its own
    read-only store; no guest actions submitted.
  - Layout: header brand/party name, network/route pills, clock (1 Hz), fullscreen
    button; hero (`NowPlayingDeck screen` + waveform + status/skip/likes + queue
    preview/current turn); lyrics panel (read-only, auto-hide/empty state, no
    animation blur); invite panel with QR (`<img src="data:image/svg+xml,...">` or
    `/api/qr` data URL, not `{@html}`), LAN/tunnel route selector, copy/share
    actions; Up next queue grouped by round and virtualized/capped; footer status
    read-only/reconnecting. Idle cursor hide; keyboard `F`/button fullscreen;
    preserve HUD labels/ARIA from spec 018; responsive grids at 720p/1080p/4K and
    narrow portrait fallback.
- **Guest/TV accessibility implementation**:
  - Shared focus-trap composable/primitive used by Sheet/Dialog/ConfirmDialog; set
    `inert`/`aria-hidden` on background; restore trigger focus; handle Escape and
    Android back via history/popstate; scroll lock with body class; `aria-modal`.
  - Roving tabindex for BottomNav/Tabs; combobox/listbox pattern for suggestions;
    live regions (`role=status` polite for connection/track/skip outcome; `alert`
    only for errors; throttled progress uses `aria-valuetext` and not live).
  - Safe areas: top/bottom dock padding; sheet/dialog max-height `100dvh` minus
    safe insets; touch targets ≥44px; focus-visible rings 2px + offset; reduced
    motion media query disables swipe/transform animations; `prefers-contrast`
    optional enhancement, not required.
  - Manual audit checklist added to docs/developer/testing.md or new
    `docs/developer/ui-accessibility.md`: keyboard-only (Tab/Shift+Tab/Enter/
    Space/Arrows/Escape), screen reader pass (NVDA/TalkBack/VoiceOver for key
    flows), 200% zoom/reflow, grayscale/contrast, reduced motion, 320px/390px/
    1024px/1440px/1920px/4K, safe-area cutout, TV remote/fullscreen; record
    sign-off in tasks.md.

### 9. Master migration and performance

- **View split** (FR-006/FR-023): decompose `+page.svelte` into:
  - `lib/state/` or route modules for session/IPC stores (party, playback,
    search, sounds/collection, history, share/tunnel/QR, salon/room, settings,
    notifications, lyrics, update).
  - Workspace components `lib/views/SearchWorkspace.svelte`,
    `SoundsWorkspace.svelte`, `HistoryWorkspace.svelte`, `ShareWorkspace.svelte`,
    `SalonWorkspace.svelte`, plus `NowPlayingBar.svelte`,
    `ExpandedNowPlaying.svelte`, `SettingsPanel.svelte`,
    `NotificationCenter` drawer, `TransitionSheet`, `UpdateBanner` loaded via
    dynamic `import()` with accessible loading fallback and hover/idle prefetch.
  - Keep SvelteKit single route `/` (no URL change required) and existing Tauri
    invocation names/events. Split `api.ts` into typed domain modules importing
    generated types; keep backwards-compatible barrel exports during migration.
  - Preserve spec 018/020/021/023 UI behaviors: QR sizes/responsive, Runtime in
    Settings, Android back closes sheet, volume live during drag, top toasts,
    accordions, collapsible lyrics and cleaned lyrics button, GitHub link/dev
    branch, SAF UI, search pagination/badges/artist links, notification settings.
  - Replace local Toast store/Toasts markup with `packages/ui` Toast, ConfirmDialog,
    Button/Badge/Input/Sheet primitives; adopt tokens from `packages/ui`.
- **Performance**:
  - Remove duplicated CSS vars and `backdrop-blur-*`/large `blur` classes in
    Master; allow at most one small blur on desktop wide screens if budget/CPU
    allows, none on mobile; replace with opaque/translucent panels.
  - Add `svelte:window` visibility handling so playback progress timer updates at
    most 4 Hz while visible and stops when hidden; waveform canvas redraw only on
    track/resize; list rows keyed by stable ids and virtualized above threshold.
  - Enforce budgets via build validator (FR-027); measure with local Vite
    build output and record before/after table in tasks/docs.
- **Master i18n**: extract strings module by module as components migrate to
  `packages/ui`/views (catalog keys stable); dynamic strings (errors from IPC)
  pass through interpolation/fallback; tests verify no missing keys in catalog.

### 10. `lib.rs` modularization plan (FR-028)

Do this after backend specs 020–023 land (or coordinate exact file split with the
lead) as a **mechanical, behavior-preserving** change; no logic edits in the move
commit. Keep existing modules (`collection.rs`, `update.rs`, `android_media.rs`,
`android_update.rs`, `media_controls.rs`).

| Module | Responsibility moved from `lib.rs` |
| --- | --- |
| `lib.rs` | app builder, plugins, managed state registration, `generate_handler!`, run loop, module declarations, re-exports (target ≤600 lines) |
| `state.rs` | `AppState`, slot/state structs, cache/app-dir initialization, `cleanup_on_exit`, host participant |
| `settings.rs` | `AppSettings`, notification preferences, load/save, settings commands |
| `commands/` | Tauri command functions grouped by domain (`party.rs`, `playback.rs`, `library.rs`, `search.rs`, `settings.rs`, `system.rs`); command names/signatures unchanged; thin delegation to services |
| `runtime.rs` | guest server start/stop/config, `GuestServerHandle` wiring, tunnel/mDNS, runtime state, invite rotation, QR/info, host guest-provider adapters (search, lyrics, waveform, thumbnails) |
| `controller.rs` | playback controller/monitor, turn resolution/auto-advance, fades/transitions/planned mixes/transition overrides, seeks, session seen playbacks |
| `media.rs` | downloads/prefetch jobs/cancel flags, progressive/growing file streaming, audio cache pruning/cache paths, waveform state/generation |
| `thumbnails.rs` | `ThumbnailStore`/`HostThumbnails`, bounded cache, variants, prune/dedupe (new FR-019 behavior) |
| `search.rs` | Master search/suggestions/duration filter/provider health/circuit breaker |
| `lyrics.rs` | `LyricsClient`, lyrics cache/request state, lyrics DTO helpers |
| `notifications.rs` | notification store, persistence, coalescing/prefs, event bus→notification mapping, emit commands |
| `library_data.rs` | likes/history maps/paths, persistence, DTO helpers, history commands |
| `analysis.rs` | analysis lanes/records/meta/retries/progress maps, scheduling, collection analysis coordination |
| tests | unit tests colocated in owning modules; large integration-style tests moved to module test files or `src-tauri/tests/` where possible without behavior change |

Acceptance: `wc -l` target for `lib.rs` ≤600; command registration list identical
(sorted names compared before/after), IPC payloads/event names unchanged, platform
`#[cfg]` gates preserved, `cargo fmt/clippy/test` pass (lead executes).

### 11. Testing strategy

- **Vitest workspace**:
  - Root/dev dependency setup or per-package configs (shared node env; ui jsdom
    with Svelte plugin; guest app jsdom). Use stable pinned `vitest`,
    `@testing-library/svelte`, `@testing-library/user-event`,
    `@testing-library/jest-dom`, `jsdom`, `axe-core`. Add `test` scripts to
    `packages/shared`, `packages/ui`, `apps/guest`; root `pnpm test` runs all via
    pnpm recursive or root config; `just test-js` remains entry point.
  - Shared tests: normalization/merge edge cases (accents, remix suffixes,
    punctuation, case, missing artist/duration), pagination racing/latest wins,
    formatting, queue grouping, likes, notifications/skip notice dedupe, i18n
    interpolation/plurals/fallback, protocol guards malformed input.
  - UI tests: render/ARIA/keyboard for Button, Tabs, Combobox, Dialog/Sheet/Confirm
    (focus trap/restore/Escape), Slider/Switch, NowPlayingDeck states (idle,
    loading/preparing, playing, paused, vote open), SkipVotePanel, VirtualList
    windowing/focus, TrackArtwork picture/fallback, Toast live region; axe-core
    assertions on representative snapshots.
  - Guest reducer tests: connection reconnect/backoff/offline, sync/snapshot/
    playback/waveform/presence/invite parsing, play/pause extrapolation, search
    queue actions, optimistic like rollback, skip notice one-shot across reconnect,
    back closes top sheet, update prompt behavior.
- **Rust tests**: build embedding routes/CSP/ETag/cache headers/404/traversal; SW/
  manifest generation is JS but served bytes tested; thumbnails variants/bounds/
  dedupe/ETag; existing guest server actions tests updated for new static serving;
  ts-rs export/drift test.
- **Build checks**: `scripts/check-web-build.mjs` (HTML CSP/no-inline, asset refs,
  manifests/icons/SW, budgets); optional `scripts/check-i18n.mjs` key coverage if
  feasible (TypeScript typed keys provide compile-time coverage; script can scan
  catalog parity when more locales are added).
- **Manual audit** (documented, not a committed Playwright CI suite): guest on
  phone browser over LAN HTTP and HTTPS tunnel/loopback (SW), TV 1080p/4K,
  keyboard-only, reduced motion, screen reader smoke, safe areas; record device/
  browser results before merge/release. Lead runs full sequential validation.

### 12. CI build-once and release integration (coordinate spec 019)

- Add `web` job in `.github/workflows/ci.yml`: checkout, setup just/pnpm/node,
  `just env-js` (implicit), `just build-web`, upload artifacts:
  `web-master` from `apps/master/build/**` and `web-guest` from `build/guest/**`
  (retention short). `rust` job downloads both into the same paths before
  `just check-rust`/`just test-rust` and sets `PARTY_WEB_PREBUILT=1`; `js` job
  downloads guest build only if `check-js`/bundle check needs it (prefer running
  build validation inside `web` job and upload report artifact); `tauri` job
  downloads both, sets `PARTY_WEB_PREBUILT=1`, runs `just build-tauri-debug`
  with wrapper skipping build. No duplicate `just build-web` or Tauri
  `beforeBuildCommand` rebuild.
- `.github/workflows/release.yml`: add `web` job producing artifacts; desktop
  matrix and Android matrix jobs `needs: web` (plus existing deps), download
  artifacts into repo paths, set `PARTY_WEB_PREBUILT=1`; release scripts verify
  prebuilt artifacts exist (fail fast) and do not invoke frontend builds; keep
  `pnpm install --frozen-lockfile` minimal (needed for Tauri CLI) but avoid
  `vite build`.
- `scripts/release-build-desktop.sh`, `scripts/build-android-apk.sh`,
  `scripts/dev-native.sh` and root `package.json`/`justfile` honor the flag;
  local mode without flag builds all frontends. Coordinate with spec 019's CI
  refactors (actions composites/caches, dedup push+PR) to avoid conflicts; if 019
  restructures workflows first, implement artifact flow into its structure and
  keep recipe names (`build-web`) consistent.

### 13. Documentation and rollout

- Update `docs/developer/architecture.md` (packages, built guest app, embedding,
  CSP/caching/PWA, thumbnail pipeline, module map), `docs/developer/build.md`
  (`build-web`, `build/guest`, `PARTY_WEB_PREBUILT`, clean), `docs/developer/
  testing.md` (Vitest commands, build validation, a11y audit, CI), `docs/developer/
  versions.md` (new pinned stable deps/tool decisions), `docs/users/guest-guide.md`
  (PWA/offline on HTTPS, redesign flows) and `docs/developer/spec-kit.md` existing
  specs table if maintained. Record AVIF decision and Bits UI evaluation in
  versions/plan/ADR note. Keep `docs/website/` untouched.
- Rollout order: (4A) packages + app scaffold + embedding + build/CI types; then
  4B in parallel on disjoint files: Master migration vs Guest/TV implementation;
  then thumbnails/lib.rs split/CI/docs/convergence. No code is written under this
  spec phase (specs only).

### 14. Risks and mitigations

| Risk | Mitigation |
| --- | --- |
| Bits UI strict CSP inline-style conflict | Prototype early under real CSP header; test with Playwright/manual devtools; wrapper fallback to native `<dialog>` primitives |
| `party-server` build.rs breaks fresh `cargo test` | Clear error message, `just` prerequisites, CI artifact order, document `just build-web` first |
| Svelte 5 version mismatch between SvelteKit app and Vite guest app | Pin one workspace Svelte 5/Tailwind 4/Vite version set; test both builds in web job; update versions.md |
| Service worker unavailable on LAN HTTP | Explicit secure-context gate; HTTP immutable caching remains; test SW only via HTTPS tunnel/loopback |
| Bundle budgets too tight with Bits UI/Svelte | Measure prototype early; lazy-load tables/sheets; adjust budget only with documented decision and record measured numbers |
| Virtualization breaks keyboard/focus/screen reader | Preserve keyed focus, `aria-setsize`/`aria-posinset` if needed, tests + manual keyboard audit; threshold >40 keeps short lists simple |
| Thumbnail encoding CPU/memory on Android/TV | Fixed variant matrix, bounded concurrency, WebP default, AVIF benchmark gate, fallback to original, LRU caps |
| `lib.rs` split conflicts with backend/funding specs | Do mechanical split after backend waves; coordinate module map with spec 025; command names/signatures freeze test |
| Type generation churn with specs 020–023 DTOs | Regenerate after merges; drift check in CI; generated files reviewed only for intended changes |
| CI workflow conflicts with spec 019 | Lead sequences workflow edits; share artifact job structure; keep recipe contracts (`build-web`, `PARTY_WEB_PREBUILT`) |

## Validation

Executed by the lead only, sequentially with the roadmap lock and niceness
settings (subagents do not run builds/tests):

1. `just env-js` (frozen lockfile) then `just build-web` on a clean tree; verify
   `build/guest` manifest, SW, HTML CSP scan and budgets.
2. `just check-rust`, `just test-rust` (with embedded guest build present);
   `cargo test -p party-server` route/CSP/cache/embed tests; `just check-types`
   drift; `just check-js` (Prettier/Svelte check/i18n), `just test-js` (Vitest
   shared/UI/app).
3. `just build-tauri-debug` (prebuilt mode tested in CI and non-prebuilt locally).
4. `just check-docs`, `just check-versions`, `just check-scripts`; `just check-all`
   and `just test-all`; final CI green and manual audit sign-off.
