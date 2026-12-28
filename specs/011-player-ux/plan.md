# Implementation Plan: Player, Up Next and Now Playing UX Polish

**Branch**: `feature/011-player-ux` | **Date**: 2026-12-28 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Master: `apps/master/src/routes/+page.svelte`, `layout.css`, `TrackStatusBadges.svelte`,
  `Waveform.svelte`, `VolumeControl.svelte`.
- Guest: `crates/party-server/src/guest/index.html` (embedded CSS/HTML/JS),
  `crates/party-server/src/guest/screen.html`.
- Tests: `crates/party-server/tests/guest_server.rs`, Svelte/Prettier checks, Rust tests.
- Two read-only audits defined the concrete issues: cramped Master dock and one-line
  queue titles, duplicated transition/style badges, nested modal scrolling, guest bar
  progress squeezed into the title column, shifting guest queue rows, and non-sticky
  guest sheet header.

## Design

1. Add a minimal mode to `TrackStatusBadges`: deduplicate style tags, hide non-actionable
   cache/analysis pills, cap tags, and prevent pill overflow.
2. Restructure Master desktop/mobile dock and Up next rows for two-line titles, square
   artwork, metadata hierarchy, tappable mobile art, fewer rows and larger targets.
3. Rework Master expanded Now Playing into a single scrolling body with full-width
   waveform/actions below the hero row; fix focus trap, contrast, lyrics targets and
   mobile button sizes.
4. Improve shared Waveform semantics (`aria-valuetext`, stable label) and coarse-pointer
   range slider sizing.
5. Restructure guest bottom bar to a wrapped two-row layout with full-width progress and
   times; make likes interactive; add dialog ARIA and focus trap/inert sheet handling.
6. Rework guest queue row layout, deduplicate badges, add title tooltips/initials/up-next
   styling and hide the skip card when no vote exists.
7. Harden guest sheet: sticky header, safe-area padding, desktop modal, readable lyrics,
   compact like label, deduplicated skip text, progressbar roles and top-only swipe close.
8. Fix invalid party-screen artwork CSS; update tests/docs; build and verify locally via
   `just dev-native` without pushing until approved.

## Validation

- `just check-rust`, `just test-rust`, `just check-js`, `just build-web`
- `just check-docs`, `just check-scripts`
- Hot-reload visual review in the local dev window and guest page.

## Risks

- Large Svelte template edits can introduce nesting mistakes; `svelte-check` and the
  Vite build must pass.
- Guest HTML is validated by strict substring/self-contained assertions and `node --check`;
  preserve required IDs/strings.
- No GitHub builds or pushes until maintainer approval.
