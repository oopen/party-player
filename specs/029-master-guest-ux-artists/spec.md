# Feature Specification: Master/Guest UX Parity, Artist Subscriptions and Party Screen Restoration

**Feature Branch**: `feature/029-master-guest-ux-artists`

**Created**: 2026-12-30

**Status**: Draft

**Input**: User feedback after 0.2.2: make the interface scrollable on desktop/mobile; fix Guest autocomplete clipping and artist suggestions and bring Guest UX/visuals to Master parity; allow the Master to follow artists with at least daily startup refresh plus a manual refresh button; make search-arrow autocomplete preview the suggestion and restore the typed term when returning to the top; harmonize Guest and Master waveforms by reusing shared components; remove the useless Keep button from "Skip this track?"; make "Add a track automatically" disable-able; restore the previous Party screen layout and fix missing QR codes.

## User Scenarios & Testing

### User Story 1 - Scrollable interface everywhere (P1)

The Master and Guest interfaces fill the viewport and scroll their main content correctly on desktop and mobile, with the bottom content reachable above sticky playback/navigation bars. No dead empty area below the app shell.

**Independent Test**: Open Master desktop window and mobile layout, scroll through Search/Sounds/Settings; scroll Guest tabs; verify all content is reachable and the shell fills 100% of the viewport.

### User Story 2 - Guest autocomplete and Master/Guest parity (P1)

Guest search autocomplete is fully usable (not clipped by the viewport), shows artist suggestions with the same visual treatment as Master (artist badge/icon, provider/local/cached), and uses the shared search field. Guest uses the same waveform visuals/interactions as Master by reusing the shared component.

**Independent Test**: On Guest mobile, type a query matching local/history/YouTube artists; the dropdown shows artist rows and all entries are reachable. Compare Guest now-playing waveform with Master; both show gradient bars, interactive seek and linear fallback, using the same shared component.

### User Story 3 - Keyboard autocomplete preview with restore (P1)

In Master and Guest search fields, ArrowDown moves through suggestions and previews the highlighted suggestion in the input without submitting or re-fetching; ArrowUp back to the top restores the original typed term; Escape/blur/selection resets preview state. Enter selects the active suggestion.

**Independent Test**: Type a term, press ArrowDown twice (input shows second suggestion), press ArrowUp twice (input shows original term), press Enter/selection normally.

### User Story 4 - Master artist subscriptions with daily refresh (P1)

The Master can follow/unfollow an artist from artist results/chips. Followed artists are persisted, refreshed automatically once per day at startup (at least once per 24h attempt) and via a visible Refresh button. Followed artists show cached latest tracks/status and can be reopened in search.

**Independent Test**: Follow an artist, verify it appears in Followed artists; click Refresh and verify updated tracks/timestamp; restart app after >24h or clear attempt timestamp and verify startup refresh runs; unfollow removes it.

### User Story 5 - Auto-fill disable and Skip Keep cleanup (P1)

"Add a track automatically" can be disabled directly from the queue-empty panel and Settings; when disabled the automatic/manual add buttons are disabled and no auto-fill proposal is pending. The Keep button is removed from skip vote UI (no vote already means keep).

**Independent Test**: Toggle auto-fill off in empty queue panel; button disabled and status says off; existing pending auto-fill removed. Open skip vote panel/notice: no Keep button; Skip/dismiss still work.

### User Story 6 - Party screen restored and QR fixed (P1)

The TV/party screen restores the previous presentation: header brand/pills/clock/fullscreen, hero now-playing card top-left, lyrics below, invite/QR card below lyrics, queue column on the right (mobile stacks with scrolling), footer. QR codes render reliably from SVG data (including XML-prefixed SVG), LAN/tunnel routes work.

**Independent Test**: Open `/screen#token`; QR image renders; layout matches previous three-row left column + right queue; controls copy/share/route work; mobile scrolls through sections.

## Requirements

- FR-001 Master shell fills viewport using fixed/inset or robust height and its main panes scroll on desktop/mobile; Guest screens scroll content and keep bottom nav/player accessible.
- FR-002 Guest suggestion parsing uses structured response once; shared SearchField has responsive max-height (`min(60dvh,420px)`) with scroll when needed, artist suggestion icon/kind badge, provider/cached/local badges and accessible options, matching Master styling.
- FR-003 SearchField and Master search implement arrow preview: Down previews suggestions (without triggering input/search), Up past first / Escape / blur restores original term; selection uses highlighted suggestion; tests cover pure preview state helpers where practical.
- FR-004 Shared `WaveformProgress` adopts Master waveform visuals and interactions (gradient played layer, min/max bar shaping, pointer drag/keyboard seek, linear fallback, loading/size/mix markers); Master `Waveform.svelte` wraps the shared component and Guest `NowPlayingDeck` uses it everywhere.
- FR-005 `SkipVotePanel`, Guest `SkipNotice`, and Master skip-vote controls remove the explicit Keep/No button while retaining vote semantics (no vote counts as keep) and backend compatibility.
- FR-006 Auto-fill can be disabled from queue-empty panel and Settings; backend persists setting, removes pending auto-filled proposal when disabled, and UI request buttons are disabled while off. Existing `request_auto_fill`/auto-fill behavior remains for enabled state.
- FR-007 Master artist subscriptions: `AppSettings.followed_artists` (or dedicated persisted state) stores followed name/provider/timestamps/error/latest tracks; Tauri commands `get_followed_artists`, `set_followed_artist(name, provider, followed)`, `refresh_followed_artists`, event `party://followed-artists`; startup background refresh if never attempted or last attempt >=24h; manual refresh button; UI follow toggle on artist results/chip and followed artists panel; latest tracks use existing discovery search by artist filter.
- FR-008 Party screen restores old layout/presentation and fixes `formatQrDataUri` to handle SVG roots with leading XML declarations/whitespace/doctype; QR renders on LAN/tunnel route; responsive desktop/mobile layout matches old screen; tests for QR data URI conversion.
- FR-009 Docs/spec-kit updated; tests Rust/JS cover subscriptions refresh due logic, QR formatting, preview helper, waveform component behavior; validation through `just`.

## Decisions

- Reuse existing DiscoveryService search with artist filter for subscription refresh; no new provider API.
- Keep backward compatibility for settings JSON via serde defaults.
- Old party screen HTML remains reference only; restore layout in Svelte strict-CSP app rather than reintroducing inline scripts.
