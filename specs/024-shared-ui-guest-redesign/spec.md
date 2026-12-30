# Feature Specification: Shared UI Library, Built Guest/TV Apps and Guest Redesign

**Feature Branch**: `feature/019-roadmap` (spec 024)

**Created**: 2026-12-29

**Status**: Specified (not implemented)

**Input**: Roadmap item `024-shared-ui-guest-redesign` in the 019–025 roadmap
plan. Build a shared Svelte 5 component
library (`packages/ui`) and shared TypeScript logic (`packages/shared`), migrate the
Master console to them, replace the monolithic inline guest/TV HTML with built Vite
apps embedded in `party-server`, fully redesign the Guest and TV experiences with a
Master-parity Now Playing deck, tighten Guest/TV delivery (strict CSP, versioned
caching, PWA shell caching, bounded WebP/AVIF thumbnails, reduced effects,
code-splitting, virtualization), externalize strings, add Vitest coverage, evaluate
Rust-generated TypeScript types, split the giant Tauri `lib.rs`, and build frontends
once per CI run.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - One accessible UI foundation for Master, Guest and TV (Priority: P1)

A contributor changes a button, dialog, playlist row or Now Playing surface once in
`packages/ui`; Master, the guest web app and the TV screen pick up the same tokens,
behavior and accessibility contract. Shared search, formatting, queue, likes,
notifications and i18n logic live in framework-free `packages/shared` modules with
Vitest coverage.

**Independent test criteria**

- `packages/ui` and `packages/shared` are pnpm workspace packages consumed by
  `apps/master` and `apps/guest`; no duplicated button/dialog/track components remain
  in Master or the guest app.
- Tokens define color, typography, spacing, radius, motion, z-index and safe-area
  variables once; Master, Guest and Screen compile the same Tailwind theme and CSS
  variables.
- Every shared component has component tests (render, keyboard, ARIA, focus where
  applicable) and key surfaces pass automated `axe-core` assertions in jsdom.
- Shared logic modules are pure TypeScript with no Svelte/Tauri/Rust authority and
  have deterministic offline Vitest suites.

### User Story 2 - Guest/TV are built, embedded, cached and strictly secured (Priority: P1)

Guests and TVs load a built multi-entry Vite app served by `party-server`. HTML is
short-cached/revalidated, hashed assets are immutable, missing assets return 404, and
the guest/TV CSP contains no `unsafe-inline` or `unsafe-eval`. When served over a
secure context (HTTPS tunnel or loopback), a service worker precaches the app shell
for resilient reconnects and offers a non-disruptive update prompt.

**Independent test criteria**

- `just build-web` builds Master and Guest/Screen once; `party-server` embeds the
  generated assets at compile time and fails with an actionable message when the build
  is missing.
- `GET /`, `/join` and `/screen` serve built shells referencing only hashed
  `/assets/*` files; no inline `<script>` or `<style>` exists in emitted HTML.
- `/assets/*` responses are immutable and versioned; HTML, manifests and `/sw.js`
  are `no-cache` with `ETag`/`304`; `/api/*` stays `no-store`; thumbnails remain
  cacheable and cross-origin embeddable only for the Master.
- Response headers carry the strict self-only CSP without `unsafe-inline`; tests
  assert the exact policy and route/cache behavior.
- The service worker only caches versioned static shell assets, never `/api/*`,
  `/ws`, session data or invite URLs; registration degrades to a no-op on plain LAN
  HTTP where browsers forbid service workers.

### User Story 3 - Complete Guest and TV redesign with Master-parity Now Playing (Priority: P1)

Guests join by QR, search and queue with clear feedback, vote/like, see who is
online, and open a polished Now Playing sheet whose deck matches the Master's
expanded Now Playing design. The TV screen is redesigned for big displays. The
redundant guest lyrics control/section is gone; Master lyrics stay collapsible per
spec 020 and TV keeps its read-only lyrics panel.

**Independent test criteria**

- Guest flows work end to end: invite token exchange, name join, pending approval,
  Search (suggestions, provider chips, Cached/Local badges, pagination, duplicate
  queue prevention), Queue/skip vote/notice, Room/members/TV link/leave confirmation,
  reconnect/offline states, and Android back closing sheets/dialogs.
- Guest Now Playing sheet and mini player render the shared `NowPlayingDeck` with the
  same artwork backdrop, typography, waveform/progress, like and skip presentation
  as Master; guests never receive seek or host controls.
- No lyrics button, lyrics section or `/api/lyrics/current` request remains in the
  guest app; TV lyrics panel remains read-only and auto-hides when unavailable.
- TV shows hero, queue, lyrics, invite/QR/routes, clock/network HUD and fullscreen
  using shared tokens/components, readable from 720p to 4K with no guest actions.

### User Story 4 - Fast, bounded and low-cost on TV and mobile (Priority: P2)

Initial payloads are small because workspaces/tabs/sheets are lazily loaded. Long
lists are virtualized. Thumbnails are served as bounded WebP (and AVIF where proven
beneficial) variants from a bounded disk/memory cache. Guest/TV remove expensive
blur and decorative motion, throttle progress rendering and pause work when hidden.

**Independent test criteria**

- Initial route JS/CSS gzip budgets, lazy chunk limits and HTML size pass an
  automated build check for Guest, Screen and Master.
- Long Master/Guest/TV lists render bounded DOM rows while preserving scroll,
  keyboard focus, ARIA semantics and infinite-scroll loading.
- Thumbnail endpoint returns fixed-size variants with strong `ETag`/`304`, supports
  `<picture>` format negotiation, evicts LRU entries at documented caps and cleans
  `.part` files; no unbounded variant matrix exists.
- Guest/TV CSS contains no `backdrop-filter`/large `filter: blur`, no infinite
  decorative animation loops; motion respects `prefers-reduced-motion`; progress
  updates are throttled and paused while hidden; waveform canvas is static per track.

### User Story 5 - Accessible, localized and keyboard/screen-reader usable (Priority: P1)

Keyboard, screen-reader, reduced-motion and safe-area users can complete every guest
and host workflow. All user-facing strings are externalized with English as the
source locale and ready for additional catalogs.

**Independent Test Criteria**

- Focus is trapped in dialogs/sheets, restored on close, Escape and Android back
  close them, tabs use roving tabindex/arrow keys, search suggestions use combobox
  semantics, and status changes announce via polite live regions without flooding.
- Text/UI contrast meets WCAG 2.2 AA, touch targets are at least 44x44 CSS px on
  Guest, layouts work from 320px to 4K without horizontal overflow, and fixed
  surfaces respect `env(safe-area-inset-*)` and `100dvh`.
- No hardcoded user-facing strings remain in `packages/ui`, redesigned Guest/TV or
  migrated Master surfaces; catalogs, interpolation, plurals, Intl date/time/number
  formatting and locale fallback are covered by tests.

### User Story 6 - Durable engineering foundation (Priority: P2)

Cross-language DTOs can be generated from Rust with drift detection, the 11k-line
Tauri `lib.rs` is split into maintainable modules without behavior changes, and CI
builds all frontends once and shares artifacts with Rust/Tauri/release jobs.

**Independent test criteria**

- The chosen Rust-to-TypeScript generator produces committed types consumed by
  `packages/shared` and apps; a drift check fails when generated files are stale.
- `apps/master/src-tauri/src/lib.rs` is reduced to app wiring/command registration
  with domain modules; command names, IPC payloads and behavior are unchanged.
- CI has one `web` build job whose Master and Guest/Screen artifacts are downloaded
  by downstream Rust/Tauri jobs and every release matrix entry; no matrix job
  rebuilds frontends locally.

## Requirements

### Shared UI and design system

- **FR-001 Workspace UI package**: Add `packages/ui` (`@party-player/ui`) built on
  Svelte 5 runes, Tailwind CSS v4, `@lucide/svelte` and accessible headless
  primitives. It exports design tokens, base styles, typed Svelte components and
  utility helpers, uses source exports consumed by app Vite builds, has no runtime
  CDN/external asset fetches, and pins exact stable dependency versions in
  `docs/developer/versions.md`.
- **FR-002 Headless primitives (Bits UI evaluation)**: Evaluate Bits UI against
  official docs/source for stable release, licence, Svelte 5 support, tree-shaking,
  focus management and strict-CSP compatibility (no blocked inline styles/scripts).
  Adopt it for dialogs/sheets, tabs, tooltip, dropdown/menu, switch, slider,
  progress and accordion behind `packages/ui` wrappers when it passes; if strict CSP
  fails, use documented native-`<dialog>`-based primitives with equivalent focus
  trap/restore behavior and record the decision and evidence.
- **FR-003 Design tokens**: Establish a single token source in
  `packages/ui/src/styles/tokens.css` mapped into Tailwind v4 `@theme`: dark ink
  surfaces, text/muted/faint, border, accent gradient, semantic emerald/amber/rose/
  sky/fuchsia, provider colors, system-font stack (no external fonts unless
  self-hosted and CSP-safe), spacing, radii, compact elevation, z-index layers,
  motion durations/easings, focus ring, touch-target and safe-area utilities.
  Remove duplicated token blocks from Master `layout.css`, Guest and Screen pages.
- **FR-004 Component library**: Provide at least Button/IconButton, Badge/Chip,
  Surface/Card/Panel, Input/SearchField, Combobox/Suggestions, Tabs, Modal/Dialog/
  Sheet/ConfirmDialog, Tooltip, DropdownMenu, Switch, Slider, Progress, Toast/
  ToastRegion, EmptyState/Skeleton/Spinner, Avatar, TrackArtwork, NowPlayingBackdrop,
  WaveformProgress, NowPlayingDeck, QueueList, MemberList, SkipVotePanel,
  SearchResultRow, TrackStatusBadges/SearchSourceBadges, NotificationList,
  VirtualList, AppHeader and BottomNav. Components use snippets/slots for
  app-specific actions and never import Tauri APIs.
- **FR-005 Unified Now Playing deck**: `NowPlayingDeck` exposes `compact`,
  `expanded` and `screen` variants sharing artwork/backdrop, metadata (title,
  proposer/artist, provider, round, state), waveform/progress, like and skip-vote
  presentation. Guest renders read-only progress and like/skip controls; Screen
  renders display-only; Master passes host-only actions (volume, remove, lyrics
  toggle, expand) through snippets that are absent from the guest bundle.
- **FR-006 Master migration**: Migrate all Master components and views to
  `packages/ui` tokens/components and `packages/shared` logic. Remove legacy
  `apps/master/src/lib/ui.ts` helpers and duplicated component markup where covered
  by the library. Split `+page.svelte` into workspace/view modules (Search, Sounds,
  History, Share, Salon, Now Playing/expanded, Settings/notifications) without
  changing Tauri IPC names or behavior from specs 018/020/021/023.

### Shared TypeScript logic, i18n and contracts

- **FR-007 Shared logic package**: Add framework-free `packages/shared`
  (`@party-player/shared`) with TypeScript modules for search, formatting, queue,
  likes, notifications, i18n and protocol guards. It must not resolve media, mutate
  party state, schedule turns or duplicate Master authority; it powers client-side
  presentation/derived state only.
- **FR-008 Search merge and pagination logic**: Implement display-side query
  normalization, dedupe and merge by provider/source id and normalized
  title+artist+duration (accent/case/punctuation/remix normalization aligned with
  spec 021's backend merge), suggestions, provider filter chips, latest-query-wins
  cancellation/sequencing, page cursor dedupe and retry helpers. Backend merge
  remains authoritative when it already returns merged results.
- **FR-009 Queue, likes, notifications and formatting**: Implement duration/time/
  bytes/relative-time formatting, initials/gradient seeding, provider labels, round
  and turn grouping/order labels, like keys (`provider:source_id`), liked/count
  helpers, notification ordering/filtering/coalescing/category labels, toast caps/
  timeouts and one-shot skip-vote notice dedupe keyed by playback id. All are pure
  and tested.
- **FR-010 i18n externalization**: Add a typed catalog runtime with English (`en`)
  as source locale, `{placeholder}` interpolation, plural handling via
  `Intl.PluralRules`, locale-aware date/time/number formatting via `Intl`,
  locale detection/persistence and English fallback. All user-facing strings,
  labels, ARIA labels, titles, placeholders and error messages in `packages/ui`,
  the redesigned Guest/TV apps and migrated Master surfaces must come from catalogs;
  no runtime translation network calls.
- **FR-011 Generated TypeScript from Rust**: Evaluate `ts-rs` and `specta` for
  fidelity to serde output, enum/tag representation, generics/optional fields,
  TypeScript 7 compatibility, maintenance, licence and workspace/CI ergonomics.
  Adopt the selected stable generator for guest protocol/DTOs and shared Master
  DTOs (recommended: `ts-rs`), commit output under `packages/shared/src/generated/`
  and add a drift check. Generated types must not change wire semantics; churn with
  specs 020–023 DTO changes is coordinated and regenerated before merge.
- **FR-012 Runtime message guards**: `packages/shared/src/protocol/` provides
  defensive parsing/guards for untrusted guest WebSocket/REST payloads (server
  messages, sync/playback/presence/invite/search/lyrics shapes), ignoring malformed
  frames safely and never trusting metadata fields as HTML.

### Guest/TV apps, embedding and delivery

- **FR-013 Built multi-entry Guest/Screen app**: Add `apps/guest`
  (`@party-player/guest-web`) as a Vite + Svelte 5 + TypeScript multi-page app with
  entries for Guest (`/` and `/join`) and Screen (`/screen`). It uses
  `packages/ui`/`packages/shared` and outputs `build/guest` with HTML, hashed
  `/assets/*`, manifests, service worker, icons and an asset manifest/build id.
  Remove `crates/party-server/src/guest/index.html` and `screen.html` monoliths.
- **FR-014 Frontend build orchestration**: `just build-web` builds Master and
  Guest/Screen (one command for local/CI); `just clean-dist` removes `build/guest`
  and Master output. Compiling `party-server` requires the guest build; `build.rs`
  generates the embedded asset table from the manifest and fails with a clear
  "run `just build-web`" message when missing. Tauri `beforeBuildCommand` builds all
  frontends unless `PARTY_WEB_PREBUILT=1` verifies prebuilt artifacts.
- **FR-015 Embedded static serving**: `party-server` serves only embedded assets
  (no filesystem path access): `/`, `/join`, `/screen`, `/assets/{*path}`,
  `/manifest.webmanifest`, `/screen.webmanifest`, `/sw.js` and `/icons/*`; unknown
  paths return 404 (no SPA catch-all). It sets correct MIME types, omits source maps
  from release output, rejects traversal/unknown paths and keeps `HEAD`/conditional
  request support.
- **FR-016 Versioning and browser caching**: Hashed `/assets/*` are
  content-addressed and served `Cache-Control: public, max-age=31536000, immutable`
  with strong `ETag`; HTML, manifests and `/sw.js` are `Cache-Control: no-cache`
  with strong `ETag` and `304 Not Modified`; `/api/*` and `/ws` remain `no-store`;
  thumbnails remain cacheable with `ETag`/`304`; existing security headers
  (`X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`,
  `Cross-Origin-Resource-Policy` with cross-origin only for thumbnails) stay in
  force.
- **FR-017 Strict CSP without inline allowances**: Serve a self-only CSP:
  `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:;
  font-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self';
  object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`.
  Emitted Guest/Screen HTML must contain no inline script/style, no `eval`/
  `new Function`, no server-string `{@html}` rendering (QR SVGs render through
  `<img src="data:image/svg+xml,...">` or same-origin `/api/qr`), and dynamic
  progress/positioning must use CSSOM/SVG attributes/`<progress>` verified under the
  strict policy. Build validation and Rust tests enforce this.
- **FR-018 PWA and service worker shell**: Generate Guest and Screen Web App
  Manifests (names, theme/background colors, standalone/fullscreen display, start
  URLs `/` and `/screen`, 192/512/maskable icons from project assets). Generate a
  versioned service worker that precaches the built shell assets, serves navigation
  network-first with cached shell fallback, deletes old caches on activation and
  never caches `/api/*`, `/ws`, invite tokens or session responses. Register only
  when the browser exposes a secure context (HTTPS tunnel or loopback); on plain LAN
  HTTP registration failure is a silent no-op. Show a non-blocking localized
  "new version available" refresh prompt; never auto-reload mid-party.
- **FR-019 Thumbnail WebP/AVIF bounded cache**: Extend host thumbnail handling (and
  shared `TrackArtwork`) to produce bounded fixed-size square variants (96/192/384/
  640) in WebP via a stable Rust image encoder, with JPEG fallback and optional AVIF
  only if a stable encoder benchmark shows meaningful byte savings within mobile/TV
  CPU budget and is documented. Support variant URLs/`<picture>` (or validated
  `format`/size query) and `Accept` negotiation, dedupe in-flight downloads, enforce
  the existing host allowlist/2 MiB upstream cap, hash-ETag/`304`, bounded disk LRU
  (defaults: 256 MiB or 4096 files, whichever first; prune at startup/periodically,
  clean `.part`) and bounded memory cache (defaults: 256 entries/32 MiB). Keep the
  legacy `/api/thumbnail/{provider}/{source_id}` URL valid. Limit client memory/SW
  thumbnail caches (e.g. 64 entries/12 MiB SW runtime cache) and use lazy/async
  `<img>` with fixed dimensions and no layout shift.

### Redesign and UX

- **FR-020 Complete Guest UI/UX redesign**: Rebuild the guest app with:
  join/invite/name/pending/error states; authenticated shell with brand header, party
  name, connection status and bottom navigation (Search, Queue, Room); persistent
  mini player; Search with combobox suggestions, provider chips, Cached/Local
  badges, queued/adding states and infinite scroll with manual fallback; Queue with
  current turn card, skip-vote panel/notice and round-grouped queue; Room with online
  count, members, TV link, connection info and leave confirmation; improved
  reconnect/offline/terminal session states. Preserve all existing guest capabilities
  and protocol v2 semantics (token fragment exchange, session cookie behavior,
  heartbeat/reconnect/backoff, REST fallback polling, presence, skip vote, likes,
  leave, anti-double-queue, skip notice).
- **FR-021 Guest Now Playing parity and lyrics cleanup**: Guest mini player and Now
  Playing sheet use the shared `NowPlayingDeck` matching Master's compact/expanded
  presentation, including artwork backdrop, title/meta, waveform/progress, like and
  skip panel, with focus trap, Escape/Android back close, focus restore and safe
  areas. Remove the redundant lyrics button/control and lyrics section from Guest;
  stop fetching `/api/lyrics/current` in the guest app and delete dead guest lyrics
  CSS/JS/cache. The TV screen retains its read-only lyrics panel; Master keeps
  collapsible lyrics and cleaned-up Now Playing lyrics control as defined by spec
  020.
- **FR-022 TV/Screen redesign**: Redesign `/screen` as a read-only TV display using
  shared tokens/components: hero Now Playing with artwork/progress/likes/skip
  status, Up next queue, lyrics panel, invite QR/routes/copy-share, clock and
  unambiguous network HUD labels (preserving spec 018 wording/accessibility),
  fullscreen control, idle cursor hiding and reconnect/error states. It must not
  expose guest actions, must remain legible from 720p to 4K and must not continuously
  animate decorative elements.
- **FR-023 Performance discipline**: Lazy-load Master workspaces/sheets/overlays and
  Guest tabs/Now Playing sheet/waveform with intent/idle prefetch and accessible
  loading fallbacks. Remove `backdrop-filter` and large `filter: blur` on Guest/TV,
  and limit them sharply on Master; replace with solid/translucent surfaces and
  gradients. Animate only transform/opacity for short durations (≈120–200 ms), no
  infinite decorative loops on Guest/TV/mobile, render waveform once per track and
  update progress via transform/SVG/native `<progress>` at ≤4 Hz while visible and
  paused while hidden. Enforce bundle budgets and bounded DOM rows via build tests.
- **FR-024 Virtualized lists**: Provide a shared virtual list/window utility with
  stable keys, overscan, scroll restoration, keyboard focus preservation and correct
  ARIA list semantics. Apply it above a documented threshold (e.g. >40 items) to
  Master search/sounds/history/queue, Guest search/queue/members and TV queue while
  keeping infinite-scroll loading intact and bounding rendered rows (target ≤50
  visible + overscan).

### Accessibility, tests and engineering foundation

- **FR-025 Accessibility (WCAG 2.2 AA)**: Implement semantic landmarks/headings,
  text contrast ≥4.5:1 and UI contrast ≥3:1, visible focus rings, full keyboard
  operation (roving tabs, combobox suggestions, sliders/switches, dialog/sheet focus
  trap + restore, Escape/Android back), screen-reader announcements for connection,
  track change, skip vote/outcome and errors without progress spam (`aria-valuetext`
  where needed), skip-to-content where applicable, 44x44 CSS px touch targets on
  Guest, no horizontal overflow from 320px to 4K, safe areas and `100dvh`, and
  `prefers-reduced-motion` disabling transitions/animations. Add component `axe-core`
  tests plus a documented manual audit checklist (keyboard-only, screen reader,
  reduced motion, mobile safe areas, TV viewing) with recorded sign-off.
- **FR-026 Vitest component and shared tests**: Add pinned stable Vitest,
  `@testing-library/svelte`, `@testing-library/user-event`/jest-dom, jsdom and
  `axe-core` support configured for the workspace. Cover `packages/shared` logic
  (search merge/format/queue/likes/notifications/i18n/protocol guards), `packages/ui`
  components (render, keyboard, focus, ARIA, reduced motion), and guest app state/
  reducer behavior (reconnect, latest-query-wins search, optimistic likes, skip
  notice dedupe, i18n rendering). `just test-js`/`pnpm test` runs them offline and
  deterministically; tests pass under `just test-all`.
- **FR-027 Bundle and asset validation**: Add automated checks in `just build-web`/
  `just check-js` (or dedicated `just check-web-build`) that fail on inline
  scripts/styles in emitted HTML, missing hashed assets/imports, source maps in
  release output, manifest/SW mismatch, missing icons, or budget violations.
  Initial budgets: Guest route JS ≤110 KB gzip and CSS ≤35 KB gzip; Screen JS ≤90 KB
  gzip and CSS ≤35 KB gzip; Master initial (shell + search workspace) JS ≤260 KB
  gzip and CSS ≤50 KB gzip; each lazy chunk ≤160 KB gzip; HTML ≤10 KB gzip.
  Budget changes require a documented reason.
- **FR-028 Tauri `lib.rs` modularization**: Split
  `apps/master/src-tauri/src/lib.rs` (≈11.6k lines) into cohesive modules without
  behavior change: `state`, `settings`, domain `commands/`, `runtime` (guest
  server/tunnel/mDNS/invite/providers), `controller` (playback/auto-advance/seeks/
  transitions), `media` (downloads/prefetch/cache/streaming/waveform), `thumbnails`,
  `search`, `lyrics`, `notifications`, `library_data` (likes/history) and `analysis`,
  keeping existing `collection.rs`, `update.rs`, `android_media.rs`,
  `android_update.rs`, `media_controls.rs`. `lib.rs` keeps app builder/plugin/command
  registration only (target ≤600 lines). Command names/signatures, event names,
  `#[cfg]` platform gates and tests remain intact. Coordinate ordering with backend
  specs 020–023 and 025.
- **FR-029 Build frontends once in CI**: CI gains one `web` job that runs
  `just build-web` once and uploads Master and Guest/Screen build artifacts;
  Rust/Tauri/JS jobs and all release matrix jobs download those artifacts and skip
  frontend rebuilds (`PARTY_WEB_PREBUILT=1`), while local `just build-web` still
  builds everything. `scripts/release-build-desktop.sh`,
  `scripts/build-android-apk.sh`, Tauri `beforeBuildCommand` and just recipes honor
  the prebuilt contract. Coordinate workflow changes with spec 019 to avoid duplicate
  or conflicting CI edits.
- **FR-030 Documentation and validation**: Update
  `docs/developer/{architecture,build,testing,versions}.md` and relevant user docs
  to describe built Guest/Screen apps, package layout, CSP/caching/PWA behavior,
  budgets, tests, generated types and refactored Master modules; remove obsolete
  "self-contained guest HTML" statements. Documentation passes `just check-docs`;
  final validation runs `just check-all`, `just test-all`, `just build-web` and
  related checks sequentially under the lead's single-validator lock.

## Decisions and Assumptions

- **Master remains the sole authority.** Shared TS logic is presentation/derived
  client logic only; it never resolves media, schedules turns, executes admin
  actions or replaces Rust validation. Guest/Screen receive only guest-safe views
  and commands.
- **`packages/ui` is consumed as workspace source.** Apps compile `.svelte`/Tailwind
  sources through Vite; Tailwind v4 `@source` scans the UI package. No separate UI
  package publish step is required. Master keeps its SvelteKit SPA shell; Guest and
  Screen share one Vite multi-page app.
- **Bits UI adoption is gated by strict-CSP verification.** Its stable release,
  licence and behavior are evaluated first; wrappers in `packages/ui` isolate the
  dependency so a native-dialog fallback is possible without touching app code.
- **`ts-rs` is the proposed generator.** `specta` remains evaluated and documented,
  but is expected to add Tauri command-binding coupling not needed here. Guest
  protocol DTOs and shared Master DTOs are generated first; app-specific IPC wrappers
  stay thin.
- **Service workers require a secure context.** Plain LAN HTTP (`http://192.168.x.x`)
  cannot register service workers or install PWAs in standard browsers; the app
  still benefits from hashed immutable HTTP caching there, while PWA/SW shell
  caching activates on the HTTPS tunnel or loopback. No insecure workaround is
  attempted.
- **Guest lyrics are removed; TV lyrics stay.** The TV screen keeps a read-only
  lyrics panel useful on a shared display; Guest drops dead lyrics UI, button, fetch
  and state. Master lyrics behavior is owned by spec 020.
- **WebP is the required optimized format.** AVIF is optional and only adopted if a
  stable encoder benchmark on target hardware justifies the CPU cost; JPEG remains
  the fallback. Thumbnail variants use a fixed small matrix to avoid cache bloat.
- **Virtualization is implemented in-house** (pure window math in `packages/shared`
  + Svelte list in `packages/ui`) to avoid another UI dependency and keep CSP/size
  controlled.
- **Existing guest URLs and protocol stay compatible.** `/`, `/join`, `/screen`,
  `/api/*`, `/ws` and WebSocket message shapes remain unchanged except where
  additive fields are coordinated with specs 020–023; `/api/lyrics/current` remains
  available for TV/Master clients even though the guest app stops using it.
- **Build-then-compile contract.** `party-server` embeds built assets at Rust compile
  time, so `just build-web` (or prebuilt artifacts) must exist before compiling or
  testing Rust crates that include `party-server`. CI and just recipes enforce this
  ordering; no build output is committed.

## Out of Scope

- New media providers, search backends, audio/DSP changes or backend protocol
  semantics owned by specs 020–023.
- Adding new locales beyond English; only the externalized catalog architecture and
  English source locale are required.
- Light theme, native guest app, Apple builds, a committed Playwright E2E suite, or
  changing the Tauri Master CSP (strict CSP applies to the guest listener pages).
- Replacing the release signing, updater or funding flows (specs 009/025).

## Dependencies, Risks and Mitigations

- **Specs 019/020/021/022/023/025 touch overlapping build, DTO, `lib.rs` and Master
  files.** Sequence: shared foundations (4A) first; Master/Guest UI migration (4B)
  after backend wave merges or on disjoint files; `lib.rs` split as a mechanical
  post-backend-wave change; regenerate TS after DTO changes; coordinate CI workflow
  edits with spec 019.
- **Bits UI/Svelte 5/Tailwind v4 under strict CSP or TypeScript 7** may block
  adoption. Mitigation: early prototype and CSP test before component rollout;
  wrapper isolation and native-dialog fallback.
- **Embedding build output can break `cargo test` on fresh checkout.** Mitigation:
  actionable `build.rs` error, just prerequisites, CI artifact order, docs update.
- **Deleting monolithic HTML risks regressing guest behavior.** Mitigation: port
  every flow from current pages, add shared state/reducer tests and manual
  phone/TV/TV-remote audit checklist; keep server APIs unchanged.
- **Strict budgets and virtualization can hurt accessibility.** Mitigation:
  automated budget tests plus axe/keyboard tests, focus-preserving windowing,
  documented thresholds and overflow checks at 320px/390px/1024px/1440px/1920px.
- **AVIF encoding may be too expensive on mobile/Android.** Mitigation: benchmark
  gate, default to WebP+JPEG, and document decision in `versions.md`/plan.
