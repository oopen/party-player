# Feature Specification: Player, Up Next and Now Playing UX Polish

**Feature Branch**: `feature/011-player-ux`

**Created**: 2026-12-28

**Status**: Implemented

**Input**: Optimize the Master bottom player, the track titles in Up next, and the Now
Playing view; apply the same player, queue and now-playing polish to the guest web app.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Read full track identity in every player surface (Priority: P1)

A host or guest can read the current track title, owner, provider and round without
immediate one-line truncation in the bottom dock, and can expand or long-press to see
full metadata.

**Why this priority**: Track identity is the primary content of the player.

### User Story 2 - Scan Up next efficiently (Priority: P1)

Up next rows give more horizontal and vertical space to titles (two-line clamp),
deduplicate technical badges, keep the "up next" marker near the title, and surface
the next transition mix concisely.

**Why this priority**: Guests and hosts use the queue continuously during a party.

### User Story 3 - Control playback comfortably on mobile and desktop (Priority: P1)

The player reaches 44 px touch targets, keeps volume/progress/lyrics reachable,
uses a single scroll region in the Master Now Playing dialog, and mirrors the layout
improvements in the guest bar and sheet.

**Why this priority**: The player is used on phones, docks and TVs; cramped or hidden
controls hurt the core experience.

### User Story 4 - Keep guest Now Playing usable while scrolled (Priority: P2)

The guest Now Playing sheet keeps its header/Close action visible, displays a full
progress row with elapsed/duration, traps keyboard focus, and shows readable lyrics and
non-duplicated skip-vote copy.

**Why this priority**: The guest sheet is where mobile users read lyrics and vote.

## Requirements

- **FR-001 Master dock**: square artwork, full-width title with clean truncation/tooltip,
  provider/round moved into the metadata line, minimal status badges, no duplicate
  transition badge, upward volume popover, compact waveform height, 44 px mobile track
  controls, tappable mobile artwork and no advanced chip row in the compact mobile dock.
- **FR-002 Up next**: two-line titles with tooltips, index folded into metadata, minimal
  deduplicated badges, "up next" marker near the title, concise transition chip label,
  larger remove hit area and top-aligned card layout.
- **FR-003 Master Now Playing**: single scrollable dialog body, full-width waveform and
  actions below the artwork/title row, 3-line mobile title clamp, secondary skip-vote
  button, 44 px mobile actions, improved lyrics contrast/tap rows, robust focus trap and
  focus restoration.
- **FR-004 Master accessibility**: Waveform exposes `aria-valuetext` and a stable seek
  label; coarse-pointer range inputs have a taller hit area; volume percentage contrast
  is raised.
- **FR-005 Guest bottom bar**: full-width progress row with waveform/fallback and
  elapsed/duration, two-line title, accessible like button, dialog attributes on the
  player opener, and consistent loading state color.
- **FR-006 Guest queue**: `up next` marker moved out of the title row, deduplicated style
  badges, compact rank, two-line titles with tooltips, initials fallback, top-aligned
  cards and no duplicate skip card when no vote exists.
- **FR-007 Guest Now Playing sheet**: sticky safe-area header, centered desktop modal at
  >=720 px, 3-line title clamp/tooltips, sticky/accessible progress, focus trap/inert
  background, swipe-close limited to the sheet top, improved lyric contrast/active row,
  compact Like/Liked visible label with full accessible name, and non-duplicated skip
  vote copy.
- **FR-008 Party screen**: fix the invalid `ring` CSS property on the hero artwork.
- **FR-009 Validation**: `just check-all`, `just test-all`, and local hot-reload visual
  review before any push.

## Success Criteria

- Master and guest builds/tests/checks pass locally.
- Long titles remain readable over two lines in docks/queue and up to three lines in the
  guest/expanded Now Playing views.
- No duplicated transition badge or duplicated style tag appears in the dock/queue.
- Mobile primary player controls meet the 44 px target.
- Guest sheet header stays visible while scrolling lyrics/skip vote; background is inert
  while open.
- Local dev session reflects changes through HMR/Rust rebuild and is reviewed by the
  maintainer before pushing.

## Out of Scope

- Reworking search results/suggestions or party-screen layout beyond the CSS defect fix.
- Adding a committed Playwright test suite.
- Pushing branches, CI runs or releases before local maintainer approval.
