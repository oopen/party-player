# Feature Specification: Responsive Master Console (Desktop + Mobile)

**Feature Branch**: `feature/004-responsive-ui`

**Created**: 2026-12-26

**Status**: Implemented

**Input**: "L'UI n'est pas responsive. l'appli sera aussi bien desktop+mobile."

## Requirements

- **FR-001 Desktop layout (>= 1024 px)**: preserve the 3-column Master console (left navigation +
  sticky-bottom Invite card, center workspace + sticky-bottom Now Playing, right full-height
  Up next / History tabs).
- **FR-002 Mobile/tablet layout (< 1024 px)**: no fixed minimum width or horizontal scroll; top
  bar wraps with brand/status and full-width search; workspaces switch to a single column with a
  bottom workspace navigation bar; no horizontal overflow down to 320 px.
- **FR-003 Mobile Now Playing**: stays sticky at the bottom above the bottom nav; artwork remains
  full-height, controls wrap cleanly, waveform height adapts, title/time remain readable.
- **FR-004 Mobile queue/history**: Up next and History are reachable through a header trigger
  with pending-count badge; they open as a slide-over with backdrop, close button, Escape key,
  focus on open, and inert background. Tabs/scrolling work inside the slide-over.
- **FR-005 Mobile Invite**: the Invite QR / Share-Copy / Public-LAN controls remain reachable
  from the Share workspace on mobile; the desktop sidebar Invite card stays sticky-bottom with
  a borderless large QR and no displayed URL.
- **FR-006 Mobile window & safe areas**: Tauri window minimum is 360×480; `viewport-fit=cover`
  and safe-area insets apply; body overscroll is disabled; toasts are offset above the mobile
  bottom bar.
- **FR-007 Modals & controls**: Now Playing expanded modal, confirm dialogs, search results,
  TV link cards and Room policy controls adapt to narrow widths without clipping or overflow.

## Verification

- `pnpm --dir apps/master check` (0 errors / 0 warnings) and `pnpm --dir apps/master build`.
- Headless Chromium screenshots/measurements at 320, 390, 1024 and 1440 px: all workspaces,
  mobile slide-over queue/history, no horizontal overflow (`scrollWidth == innerWidth`).
