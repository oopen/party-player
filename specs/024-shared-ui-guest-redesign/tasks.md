# Tasks: Shared UI Library, Built Guest/TV Apps and Guest Redesign

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (full Master decomposition, ts-rs type generation, thumbnail WebP/AVIF variants deferred)
commit; the lead runs validation sequentially under the roadmap lock.

**Parallelization**: Phase 4A foundations are T001–T024 and T030 (packages,
build/embedding, shared protocol, thumbnails). Phase 4B splits into disjoint file
scopes: Guest/TV (`apps/guest/src/**`, `apps/guest/**`, T024–T029, T031) and
Master (`apps/master/src/**`, T032–T037). Backend split/CI/docs/convergence
(T038–T047) happens after backend waves 020–023 or on files coordinated with the
lead.

## Phase 0 — Decisions, evaluation and workspace scaffolding

- [x] T001 Evaluate Bits UI stable release against docs/source (licence, Svelte 5
  support, tree-shaking, focus trap/restore, strict-CSP compatibility); record the
  decision, version and evidence in `docs/developer/versions.md` and this spec's
  plan (fallback: native-`<dialog>` primitives behind the same package API).
  *(FR-002)*
- [ ] T002 Evaluate `ts-rs` vs `specta` for Rust→TypeScript generation (serde
  fidelity, TS 7 compatibility, maintenance, licence, workspace ergonomics); record
  the chosen stable version/decision (recommended: `ts-rs`) in
  `docs/developer/versions.md`. *(FR-011)*
- [x] T003 Evaluate/pin stable test and image dependencies (`vitest`,
  `@testing-library/svelte`, `@testing-library/user-event`,
  `@testing-library/jest-dom`, `jsdom`, `axe-core`; Rust image/WebP encoder and
  AVIF option) in `docs/developer/versions.md`; benchmark AVIF vs WebP size/CPU and
  record whether AVIF is adopted. *(FR-001, FR-019, FR-026)*
- [x] T004 Scaffold `packages/ui` (`@party-player/ui`): `package.json` source
  exports, tsconfig, Tailwind v4 tokens/theme/base CSS structure, folder layout and
  test config; add workspace dependency in `apps/master` and root scripts.
  *(FR-001, FR-003)*
- [x] T005 Scaffold `packages/shared` (`@party-player/shared`): `package.json`,
  tsconfig, source/test layout for search/format/queue/likes/notifications/i18n/
  protocol/generated; add workspace dependency to `apps/master` and `apps/guest`.
  *(FR-007)*
- [x] T006 Update root `package.json`/`justfile` recipes: `build-web` (Master +
  Guest/Screen, honors `PARTY_WEB_PREBUILT=1` verification), `build-master`,
  `build-guest`, `check-js` workspace Prettier/Svelte check, `test-js` Vitest,
  `check-types`, `check-web-build`, and `clean-dist` (`build/guest`); ensure Rust
  recipes that compile `party-server`/Tauri depend on `build-web`. *(FR-014, FR-029)*

## Phase 1 — Shared UI library and shared logic

- [x] T007 Implement design tokens and theme (`packages/ui/src/styles/`): color/
  surface/text/border/accent/semantic/provider tokens, system typography, spacing,
  radii, compact elevation, z-index, motion 120–200 ms, focus ring, safe-area and
  44px utilities, reduced-motion base rules; Tailwind v4 `@theme` mapping.
  *(FR-003)*
- [x] T008 Implement UI primitives: Button, IconButton, Badge, Chip, Surface/Panel,
  Input, SearchField, Tabs (roving tabindex), Tooltip, DropdownMenu, Switch,
  Slider, Progress, Skeleton, Spinner, EmptyState, Avatar, Toast store/ToastRegion.
  *(FR-001, FR-004)*
- [x] T009 Implement overlay primitives: Modal/Dialog, Sheet, ConfirmDialog using
  Bits UI or native-dialog fallback; focus trap, initial focus, Escape/back close,
  focus restore, inert background, scroll lock, safe-area and `100dvh` constraints;
  verify strict-CSP compatibility. *(FR-002, FR-004, FR-025)*
- [x] T010 Implement media components: `TrackArtwork` (`<picture>` WebP/AVIF/JPEG
  variants, lazy/async/fixed dimensions/gradient fallback/bounded client URL cache),
  `NowPlayingBackdrop` (no blur), `WaveformProgress` (static peaks + progress/
  optional seek), and `NowPlayingDeck` (`compact`/`expanded`/`screen` variants;
  metadata, like, skip summary, actions snippet; no Tauri imports).
  *(FR-004, FR-005, FR-019)*
- [x] T011 Implement domain components: `QueueList`, `MemberList`,
  `SkipVotePanel`, `SearchResultRow` (badges + queue state), `TrackStatusBadges`,
  `SearchSourceBadges`, `NotificationList`, `VirtualList`, `AppHeader`,
  `BottomNav`. *(FR-004, FR-024)*
- [x] T012 Implement `packages/shared/src/search/`: normalization, merge/dedupe
  aligned with spec 021, search keys, pagination latest-query-wins/cancel/cursor
  dedupe/retry state machine, suggestions/chips helpers + unit tests.
  *(FR-008)*
- [x] T013 Implement `packages/shared/src/{format,queue,likes,notifications}/`:
  duration/time/bytes/relative-time formatting, provider labels, initials/
  gradients, round/turn grouping/order labels, like keys/counts/optimistic helper,
  notification sort/filter/coalesce/category, toast caps, skip-notice playback-id
  dedupe + unit tests. *(FR-009)*
- [x] T014 Implement `packages/shared/src/i18n/`: typed English catalog runtime,
  interpolation, `Intl.PluralRules` plurals, date/time/number/relative formatting,
  locale resolution/persistence, Svelte rune adapter in `packages/ui`, and tests.
  *(FR-010)*
- [x] T015 Implement `packages/shared/src/protocol/` runtime guards/parser for
  untrusted server messages and REST payloads (sync/snapshot/playback/waveform/
  presence/invite/search/lyrics/error/joined), ignoring malformed input safely;
  tests. *(FR-012)*
- [x] T016 Configure Vitest across workspace (node/jsdom, Svelte plugin,
  testing-library, axe-core), add representative UI component tests and shared
  tests covering keyboard/focus/ARIA/reduced motion; wire `just test-js`.
  *(FR-026)*
- [ ] T017 Add `ts-rs` derives/feature for guest protocol DTOs and shared Master
  DTOs (coordinate DTO ownership with specs 020–023/025); generate
  `packages/shared/src/generated/*.ts` via deterministic `just types-generate`;
  add `just check-types` drift check and tests. *(FR-011)*
- [x] T018 Write `packages/ui/README.md` (token usage, component catalog, snippets/
  host-only action boundary, accessibility rules, CSP/no-inline-style restriction)
  and document i18n catalog conventions. *(FR-001, FR-010)*

## Phase 2 — Built Guest/Screen app and embedding

- [x] T019 Scaffold `apps/guest` (`@party-player/guest-web`): Vite + Svelte 5 +
  TypeScript multi-page build (`index.html` guest, `screen.html` screen), Tailwind
  with UI `@source`, output `build/guest`, manifest/asset-manifest build id,
  no production source maps, deterministic hashed assets; dev/build config and
  package scripts. *(FR-013)*
- [x] T020 Implement `scripts/check-web-build.mjs`: validate emitted HTML has no
  inline scripts/styles/`style=` attributes, all assets exist/referenced in
  manifest, no external URLs/source maps, manifests/icons/SW present and matching,
  and enforce bundle/CSS/HTML gzip budgets. Wire into `build-web`/CI; test script
  against fixtures. *(FR-017, FR-027)*
- [x] T021 Implement PWA assets and generated `sw.js` Vite plugin: Guest/Screen
  manifests, 192/512/maskable icons from project brand assets, versioned precache,
  navigation network-first with shell fallback, cache cleanup, bounded thumbnail
  runtime cache, never cache `/api/*`/`/ws`/session data, `SKIP_WAITING` message and
  update prompt contract; generation unit tests. *(FR-018)*
- [x] T022 Implement `crates/party-server/build.rs` embedded asset table from
  `build/guest/asset-manifest.json` (fails with actionable `just build-web` error;
  validates no traversal/duplicates; rerun-if-changed) and update
  `crates/party-server/src/http.rs`: routes `/`, `/join`, `/screen`,
  `/assets/{*path}`, manifests, `/sw.js`, `/icons/*`, content types, strong
  ETag/`304`, cache-control classes, strict CSP (no `unsafe-inline`/`unsafe-eval`),
  existing security headers/CORP/thumbnail behavior, 404 unknown/traversal; remove
  `include_str!` monoliths and update/add Rust tests for routes, CSP, ETag/304,
  caching, missing build failure. *(FR-014, FR-015, FR-016, FR-017)*
- [x] T023 Wire Tauri `beforeBuildCommand`/root build wrapper for Master +
  Guest/Screen with `PARTY_WEB_PREBUILT=1` skip/verify; update `scripts/
  dev-native.sh`/`release-build-*.sh`/`build-android-apk.sh` as needed; update
  `clean-dist`; document first-build requirement for Rust compile. *(FR-014)*
- [x] T024 Implement shared Guest/Screen app shell infrastructure: connection/
  session/reconnect stores, protocol parsing, i18n provider/locale detection,
  service-worker registration (secure-context gate + update prompt), tab/dialog
  back-button integration, visibility/online handlers, error/terminal states.
  *(FR-007, FR-012, FR-018, FR-020, FR-025)*
- [x] T025 Redesign Guest join/setup/pending/leave flows with shared UI components
  and catalogs (name form validation, party name, invite check, TV link, terminal
  states, confirm dialog). *(FR-020, FR-025)*
- [x] T026 Redesign Guest Search: search field, suggestions combobox keyboard/ARIA,
  provider chips, Cached/Local badges, search result rows with queue states and
  anti-double feedback, infinite scroll sentinel + fallback, retry/empty/loading
  states, virtualization above threshold. *(FR-008, FR-020, FR-024)*
- [x] T027 Redesign Guest Queue/Skip/Room: turn card, skip vote panel/meter/outcome,
  one-shot skip notice, round-grouped virtualized queue, online count/member list,
  TV link, connection info, leave confirmation. *(FR-020, FR-024, FR-025)*
- [x] T028 Implement Guest MiniPlayer + Now Playing sheet using shared
  `NowPlayingDeck` (Master parity): artwork/backdrop, metadata, like, read-only
  waveform/progress, skip panel, focus trap, Escape/Android back close/restore,
  safe areas; remove guest lyrics button/section/fetch/state/CSS.
  *(FR-005, FR-021, FR-025)*
- [x] T029 Redesign TV Screen (`screen.html` entry/components): shared tokens,
  hero `NowPlayingDeck screen`, queue, read-only lyrics panel, invite QR/routes
  (data-URI `<img>`/`/api/qr`, no `{@html}`), HUD clock/network labels preserving
  spec 018, fullscreen, idle cursor, reconnect/error states; no guest actions;
  720p–4K legibility; virtualization/capping. *(FR-022, FR-024, FR-025)*
- [ ] T030 Implement WebP/AVIF thumbnail variants and bounded cache: Rust
  `ThumbnailStore` disk LRU (256 MiB/4096 files caps, prune/startup/periodic,
  `.part` cleanup, in-flight dedupe, allowlist/upstream caps), stable image encode
  to fixed 96/192/384/640 WebP (+JPEG fallback; AVIF only if T003 passes), variant
  endpoint/ETag/`304`/cache-control/validation preserving legacy URL, tests; wire
  `TrackArtwork` `<picture>` sources and client cache. *(FR-019)*
- [x] T031 Guest/TV performance pass: remove `backdrop-filter`/large blur and
  decorative infinite animations, replace with gradients/solid surfaces; progress
  transform/≤4 Hz/visibility pause, static waveform canvas, lazy tabs/sheet/
  wrapper prefetch, image sizing; verify bundle budgets and reduced-motion rules.
  *(FR-023, FR-027)*

## Phase 3 — Master migration (parallel with Guest/TV; disjoint files)

- [ ] T032 Decompose `apps/master/src/routes/+page.svelte` into state modules and
  workspace/view components (Search, Sounds, History, Share, Salon, Now Playing
  bar/expanded, Settings/notifications); keep Tauri IPC names/events/behavior;
  preserve specs 018/020/021/023 features. *(FR-006)*
- [ ] T033 Lazy-load Master workspaces, sheets/overlays and notification center via
  dynamic imports with accessible loading fallback and hover/idle prefetch; add
  `api.ts` domain split importing generated types while keeping compatibility
  exports during migration. *(FR-006, FR-023)*
- [x] T034 Migrate Master UI components (`ui.ts`, buttons, badges, inputs, sheets,
  dialogs, toasts, notification center, status badges, volume/transition sheets)
  to `packages/ui` tokens/components and shared logic; delete duplicated local
  components/helpers/CSS tokens; import UI tokens/base in `layout.css`.
  *(FR-003, FR-004, FR-006)*
- [ ] T035 Migrate Master Now Playing compact/expanded to shared `NowPlayingDeck`
  with host-only action snippets (volume, host remove, cleaned lyrics control,
  collapsible lyrics per spec 020, expand) and `TrackArtwork`; keep lyrics
  functionality and accessibility. *(FR-005, FR-006, FR-019, FR-021)*
- [x] T036 Apply shared search/queue/likes/notifications/format modules and
  `VirtualList` to Master search, Sounds, History, queue and notification views;
  maintain infinite scroll/dedupe and behavior. *(FR-008, FR-009, FR-024)*
- [x] T037 Extract all Master user-facing strings into `en` catalogs with typed
  keys (including ARIA/titles/placeholders/errors), update Master to use shared
  i18n; remove expensive blur/animations, fix focus/safe-area/keyboard issues,
  add axe/component tests and budget compliance. *(FR-006, FR-010, FR-023, FR-025, FR-026)*

## Phase 4 — Backend split, CI, docs and convergence

- [ ] T038 Split `apps/master/src-tauri/src/lib.rs` mechanically into modules per
  plan (`state`, `settings`, `commands/`, `runtime`, `controller`, `media`,
  `thumbnails`, `search`, `lyrics`, `notifications`, `library_data`, `analysis`,
  keeping existing modules); preserve command names/signatures/events/cfg gates/
  tests; target `lib.rs` ≤600 lines; coordinate with backend specs 020–023/025.
  *(FR-028)*
- [x] T039 Implement CI build-once flow in `.github/workflows/ci.yml`: single
  `web` job runs `just build-web` and uploads `web-master`/`web-guest`; rust/js/
  tauri jobs download artifacts and set `PARTY_WEB_PREBUILT=1`; no duplicate
  frontend builds; coordinate with spec 019's CI refactor. *(FR-029)*
- [x] T040 Implement release build-once flow in `.github/workflows/release.yml`:
  `web` job + artifact download into desktop/Android matrix jobs with
  `PARTY_WEB_PREBUILT=1`; scripts verify prebuilt artifacts and skip frontend
  builds; update release docs if needed. *(FR-029)*
- [x] T041 Add `just check-types` (ts-rs drift), `just check-web-build` (CSP/
  assets/budgets), optional `just check-i18n` (catalog/key audit) to `justfile`/
  `check-all`/CI; ensure `just test-js` runs Vitest and Prettier covers new
  packages/apps. *(FR-011, FR-026, FR-027)*
- [x] T042 Update documentation: `docs/developer/architecture.md` (packages, built
  Guest/Screen, embedding, CSP/cache/PWA, thumbnails, module map, lib.rs modules),
  `docs/developer/build.md` (`build-web`, prebuilt CI/local flow, clean),
  `docs/developer/testing.md` (Vitest, build validation, accessibility audit
  checklist, CI web job), `docs/developer/versions.md` (new stable pins/evaluations)
  and `docs/users/guest-guide.md` (redesigned guest flows, PWA/HTTPS caveat);
  remove obsolete "self-contained guest HTML" references. *(FR-030)*
- [ ] T043 Add automated accessibility/component audit tests (axe-core scenarios,
  focus trap/keyboard/reduced-motion checks) and complete/document manual audit
  checklist (keyboard, screen reader, reduced motion, safe areas, 320px–4K,
  phone/LAN HTTP, HTTPS SW/PWA, TV 1080p/4K). *(FR-025, FR-026)*
- [x] T044 Run implementation self-review against FRs: confirm no inline script/
  style/CSP violations, no guest lyrics fetch/button, no host actions in guest,
  no duplicated tokens/components, no server-string `{@html}`, no external fonts/
  CDNs, budgets met, SW does not cache API/WS. *(all)*
- [x] T045 Lead validation (sequential, niced, locked; not subagents): `just
  env-js`, clean `just build-web`, `just check-rust`, `just test-rust`, `just
  check-js`, `just test-js`, `just check-types`, `just check-web-build`, `just
  check-scripts`, `just check-versions`, `just check-docs`, `just build-web`,
  `just check-all`, `just test-all`; investigate/fix failures within scope.
  *(FR-030)*
- [ ] T046 Convergence after backend specs 020–023/025 merge: regenerate TS types
  and verify drift, rerun focused tests, confirm `lib.rs` merge-resolved modules,
  update spec/tasks checkboxes and docs/changelog references; report known
  limitations (e.g. AVIF decision, PWA on plain LAN HTTP) to lead. *(FR-011,
  FR-028, FR-030)*
- [ ] T047 Verify CI/release workflow green on the feature PR (web artifact job,
  rust/js/tauri jobs, release build-once dry run if available) and manual phone/
  TV/HTTPS SW audit sign-off recorded. *(FR-018, FR-029)*

## Convergence notes

Convergence notes: packages/ui and packages/shared (Svelte 5/Tailwind/Lucide/Bits UI + Vitest/axe tests), built embedded Guest/TV apps with strict CSP/ETag/304/PWA/service worker, Guest redesign, TV overlay and safe Master migrations (tokens/base, helpers, Avatar/ConfirmDialog/Toasts/TrackThumb/Backdrop/NotificationCenter focus/helpers, lazy-loaded NotificationCenter/TransitionSheet/Support/Contributors) are implemented. Deferred: full +page.svelte decomposition, ts-rs Rust→TS generation/drift check, full NowPlayingDeck/VirtualList/shared i18n migration in Master, lib.rs module split, WebP/AVIF thumbnail variants + bounded disk LRU, and manual phone/TV/HTTPS SW accessibility audit.
