# Implementation Plan: Master/Guest UX Parity, Artist Subscriptions and Party Screen Restoration

**Branch**: `feature/029-master-guest-ux-artists` | **Date**: 2026-12-30 | **Spec**: [spec.md](spec.md)

## Technical Context

- Master Svelte app: `apps/master/src/routes/+page.svelte`, `apps/master/src/lib/{api.ts,i18n.ts,library.ts}`, components including `Waveform.svelte`, `ArtistLink.svelte`, `SearchArtistChip.svelte`. Root shell currently `height: 100vh/dvh; overflow:hidden` with inner `main overflow-y-auto`; desktop screenshot shows unused area below shell, so use fixed inset viewport shell and ensure scrollable content.
- Guest Svelte app: `apps/guest/src/guest/*`, shared UI `packages/ui/src/lib/components/{SearchField,SearchWorkspace,WaveformProgress,SkipVotePanel,NowPlayingDeck}.svelte`, shared protocol/i18n. Guest state has double `parseSuggestions` in `fetchSuggestions`; SearchField max-h-72 clips 7-8 suggestions; artist rows lack icon/kind visual parity.
- Waveform: Master local `Waveform.svelte` has gradient layering, drag/keyboard seek, mix markers, fallback; shared `WaveformProgress.svelte` is simpler. Move Master behavior into shared component and wrap from Master.
- Skip UI: `SkipVotePanel.svelte` shows Keep by default; Guest `SkipNotice.svelte` and Master dock have extra Keep buttons. Remove explicit Keep UI; backend vote API stays.
- Auto-fill: `AppSettings.auto_fill_enabled`, command `set_auto_fill_enabled` and existing queue-empty/settings buttons; empty panel button not gated by setting; add inline toggle/disable and gate request buttons.
- Artist subscriptions: `AppSettings` persisted JSON (`settings.json`) in Master backend (`lib.rs`), `DiscoveryService` provides sync `search_page_dto(query, cursor, limit, artist)` and suggestions/cache; use `spawn_blocking` for refresh; settings persistence `persist_settings`. Add commands/events and UI.
- Party screen: `apps/guest/src/screen/*` Svelte app embedded in party-server; old layout in git parent of d49446c (`crates/party-server/src/guest/screen.html`) as visual reference: grid `"hero queue" "lyrics queue" "invite queue"`, QR/invite card bottom-left, queue right. QR bug likely `formatQrDataUri` rejects SVG with XML preamble; fix and test.

## Design

### 1. Layout/scroll
- Master root shell change from inline `height:100vh/100dvh; overflow:hidden` to `fixed inset-0 flex flex-col overflow-hidden` (safe-area padding retained); adjust child layout so main content/queue/sidebar scroll; add bottom padding where sticky dock overlays content; ensure mobile same. Guest HomeShell uses fixed inset/height 100dvh flex with `main` scroll; ensure NowPlayingSheet/SearchWorkspace suggestions not clipped (portal/fixed or adequate z/overflow).
- Shared base CSS html/body height 100% to avoid gaps.

### 2. Search autocomplete parity + preview
- Fix Guest `fetchSuggestions` to use `raw` directly (already parsed) and reset preview.
- Enhance shared `SearchField.svelte`:
  - Dropdown `max-h-[min(60dvh,420px)] overflow-y-auto z-50`, styling matching Master; artist suggestions render icon (`UserRound`/Avatar) + `ARTIST` badge + provider/local/cached badges; query rows with search icon.
  - Preview state: `previewBase` string|null; on `handleInput` reset; ArrowDown (from -1 or index) sets active and sets bound `value` to suggestion label without calling `onInput`; ArrowUp from index 0 restores `previewBase` and activeIndex=-1; from >0 moves up previewing; Escape/blur/clear/select reset/preview restore; Enter selects active suggestion using original suggestion list independent of preview value.
  - Keep `onInput` only on actual typing; add ARIA live maybe.
- Master custom search field: apply same preview logic with `searchPreviewBase`; ArrowDown/Up update `query` preview without `applyQueryValue`/suggest fetching; restore base at top/Escape/blur/clear/select; Enter picks active suggestion. Extract pure helper in `apps/master/src/lib/library.ts` (e.g. `searchPreviewSelection`) and tests if useful.
- Backend Guest suggestions: ensure `/api/suggest` returns artists from same DiscoveryService (already does); fix guest state double parse; Guest SearchTab maps suggestions including artist icon/provider; maybe include recent/local artists even when query >=2; tests for parseSuggestions structured artist.

### 3. Shared waveform harmonization
- Replace `packages/ui/src/lib/components/WaveformProgress.svelte` implementation with upgraded version based on Master `Waveform.svelte`: props compatible with existing Guest usage (`peaks`, `progress` fraction 0..1, `label`, `valueText`, `interactive`, `onSeek`, `maxBars`, `class`) plus `disabled`, `loading`, `title`, `size`, `onUnavailable`, `mixMarkers`, `durationSecs`; gradient SVG layers via clip-path, bars min/max, pointer drag/keyboard, fallback linear with knob, optional mix overlay; accessible slider/progressbar roles.
- Master `apps/master/src/lib/components/Waveform.svelte`: thin wrapper importing `WaveformProgress` from `@party-player/ui`, converting progress 0..100 → fraction and `onseek`/`onUnavailable` props; remove duplicated SVG logic.
- Guest NowPlayingDeck/NowPlayingSheet/Screen hero automatically get upgraded waveform via shared component; ensure `maxBars` appropriate.

### 4. Skip Keep removal + auto-fill toggle
- Remove Keep button blocks from shared `SkipVotePanel` (or default false and remove prop), Guest `SkipNotice`, Master dock/mobile/expanded skip Keep buttons; keep Skip yes button/panel and result counts. Clean unused handlers/imports/i18n only if safe.
- Auto-fill: in Master queue-empty panel add accessible switch/toggle bound to `autoFillEnabled` using `toggleAutoFillEnabledAction`; disable "Add a track automatically" when `!autoFillEnabled`/busy/current; update status text/labels; Settings `addNow` disabled when `!autoFillEnabled`; add i18n keys; backend tests for disabling clearing pending auto-fill remain.

### 5. Artist subscriptions
- Backend (`lib.rs`):
  - Add serde structs `FollowedArtist { name, provider, followed_at_secs, last_refreshed_secs, last_attempt_secs, last_error, tracks: Vec<MusicSearchItemDto> }`, `FollowedArtistSubscriptionState` maybe; add `#[serde(default)] followed_artists: Vec<FollowedArtist>` to AppSettings + Default.
  - Helpers: `now_unix_secs`, `artist_refresh_due(last_attempt_secs, now, interval=86400)`, normalize/sanitize artist/provider, find/update; commands:
    - `get_followed_artists(state) -> Vec<FollowedArtist>`.
    - `set_followed_artist(state, name, provider, followed) -> Result<Vec<FollowedArtist>, String>` async: add/remove, persist; if followed add and schedule immediate refresh in background or refresh before return? Contract for UI: return updated list immediately; spawn background refresh task calling same refresh function and emit event. To ensure tests/UI see tracks quickly, maybe follow command awaits refresh for the single artist using spawn_blocking; returns refreshed list. Simpler deterministic. If network fails, keep entry with last_error and return list (not Err) so subscription persists.
    - `refresh_followed_artists(state) -> Result<Vec<FollowedArtist>, String>` async refresh all regardless due, persist, emit event, return list.
  - `refresh_followed_artists_inner(state, only_due: bool)`: iterate snapshot of followed; for each due/selected, call `discovery.search_page_dto(artist.name, None, 12, Some(artist.name))` inside `spawn_blocking`; on success store results (cap 12), last_refreshed=last_attempt=now, error None; on failure last_attempt=now, error message, keep old tracks; persist; emit `party://followed-artists`; return list. Borrowing AppState clone.
  - Startup: after bootstrap/analysis setup spawn async `refresh_followed_artists_due(state.clone())` (only entries due by 24h); notify frontend via event; never block startup. If due refresh succeeds persist. Also emit on state configure? Frontend loads `getFollowedArtists` on mount.
  - Event `party://followed-artists` add to api.ts `PARTY_EVENT` (`followedArtists`) and subscribePartyEvents `onFollowedArtists`.
  - Register commands in invoke_handler; API client `getFollowedArtists`, `setFollowedArtist`, `refreshFollowedArtists`; TS types matching DTO; i18n keys.
  - Tests: pure due logic (never attempted, <24h, >=24h, clock rollback), add/remove/sanitize maybe using helper functions; existing settings persistence tests update/serde default.
- Master UI (delegated): state `followedArtists`, loading/refreshing/error; load on bootstrap + event subscription; follow toggle button in `SearchArtistChip`/artist filter header and artist results header (and followed artists panel cards); followed artists section in Search workspace with Refresh button, last refreshed/error, unfollow button, click to open artist; optional show latest tracks count/titles; i18n strings; API functions/types in api.ts.

### 6. Party screen restoration + QR
- Fix `formatQrDataUri`: trim, strip XML declaration/doctype/comments before checking `<svg`; encode robustly (maybe prefix `data:image/svg+xml;charset=utf-8,`); add shared/unit test in guest tests or root? Guest currently has vitest 1 test; add test maybe `apps/guest/src/lib/screen-state.test.ts` or pure function exported from shared? Keep in guest-state test config included `src/**/*.test.ts`; check config. Also `ScreenInvite` uses `formatQrDataUri`; ensure if `svg` starts with XML works.
- Restore old screen presentation in `ScreenApp.svelte` + child components:
  - Shell `pp-dvh-screen overflow-hidden grid grid-rows-[auto_minmax(0,1fr)_auto] gap/padding` desktop; main grid `grid-template-columns: minmax(0,1.68fr) minmax(330px,1fr); grid-template-rows:auto minmax(0,1fr) auto; areas "hero queue" "lyrics queue" "invite queue"`; mobile single column scroll (`overflow-y-auto`, areas hero/lyrics/invite/queue) with panels rounded; header brand mark/logo? use app logo or Disc3 brand icon; pills live/network/clock/fullscreen; footer.
  - `NowPlayingDeck variant="screen"` in hero area (keep shared component) with backdrop etc; old hero style similar.
  - `ScreenLyrics` and `ScreenInvite` layout matched old (invite QR left ~clamp size, copy/route/copy/share right; surface styling).
  - `ScreenQueue` right column full height.
  - Ensure QR visible via fixed formatter, no `overflow-hidden` clipping; `screen.invite` strings maybe reuse old labels ("Scan to join", "Search YouTube or SoundCloud from your phone and queue a song — no app needed" maybe add i18n key). Restore old footer text.
- Tests: QR formatter tests; existing guest/UI tests updated if WaveformProgress/SkipVotePanel changes; build checks.

### 7. Docs/validation
- Update docs/users/host-guide/guest-guide/faq/architecture and spec-kit index for spec 029. Run `just check-all`/`test-all`, web build/check, Android compile/APK (scratch NDK if available), no docs/website changes.

## Risks

- Large `+page.svelte` changes; delegate Master UI to subagent with strict file ownership; lead handles shared/backend/guest screen and validates.
- Preview logic must not trigger suggestion fetches on arrow; keep original term tracked and restore on all exits.
- Artist refresh uses existing search providers; failure keeps cached tracks and shows error; startup refresh runs in background and never blocks.
- Party screen layout responsive desktop/mobile; keep strict CSP (no inline styles/scripts beyond existing Svelte classes).
