# Tasks: Master/Guest UX Parity, Artist Subscriptions and Party Screen Restoration

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: In progress

## Phase 1 - Scrolling and search UX parity

- [x] T001 Fix Master viewport shell scrolling (`fixed inset-0`, inner scroll, mobile padding) and Guest HomeShell scrolling.
- [x] T002 Fix Guest suggestion parsing; enhance shared SearchField dropdown height/scrolling, artist icon/badges and suggestion visuals matching Master.
- [x] T003 Implement arrow-key suggestion preview and restore-original-term behavior in shared SearchField and Master search, with tests.
- [x] T004 Ensure Guest `/api/suggest` artist suggestions flow through SearchTab/guest state and render clearly.

## Phase 2 - Shared waveform, skip and auto-fill

- [x] T005 Upgrade shared `WaveformProgress` with Master gradient/interactive/mix/fallback behavior; make Master `Waveform.svelte` wrap it; verify Guest/Master/Screen reuse.
- [x] T006 Remove Keep buttons from SkipVotePanel, Guest SkipNotice and Master skip-vote controls while preserving backend no-vote semantics.
- [x] T007 Make auto-fill disable-able in queue-empty panel and Settings, gate request buttons, keep pending removal behavior, add i18n/tests.

## Phase 3 - Artist subscriptions

- [x] T008 Add persisted followed-artist model, due-refresh logic (24h), discovery refresh, Tauri commands/event and startup background refresh in Rust with tests.
- [x] T009 Add Master API types/commands/event and UI: follow/unfollow toggles, followed artists panel, manual refresh button, status/errors and i18n.

## Phase 4 - Party screen restoration and QR fix

- [x] T010 Fix `formatQrDataUri` for XML-prefixed SVG and add tests.
- [x] T011 Restore old party screen presentation/layout (hero/lyrics/invite left, queue right; mobile stack) under strict CSP using shared components/styles; simplify header/footer (no clock/date/network/read-only), correct slogan, keep user counts and show skip-vote notifications.
- [x] T012 Validate QR LAN/tunnel display, copy/share/route controls, lyrics/queue/now-playing layouts and mobile scrolling.

## Phase 5 - Validation and convergence

- [x] T013 Update docs and spec-kit index; run `just check-all`, `just test-all`, build-web/check-web-build (local validation passed; Android APK/device validation pending).

## Convergence notes

- Local validation passed for Rust/JS checks/tests, docs checks, web build and size/CSP validation.
- Added UX polish after device feedback: simplified Party screen header/footer, corrected slogan to "Good music, fair turns", skip-vote open notification everywhere, retained user counts, merged multi-provider artist suggestions, fixed autocomplete clipping and duplicate Follow/Followed artists panel.
- Residual: Android APK build and device validation on Fossibot for Party screen QR/layout/skip notices and Guest UX.
