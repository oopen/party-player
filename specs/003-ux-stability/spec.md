# Feature Specification: UX Stability, Master Player Layout & Guest Fixes

**Feature Branch**: `feature/003-ux-stability`

**Created**: 2026-12-26

**Status**: Draft

**Input**: Bug reports after `feature/ux-refactor` (guest join, thumbnails, waveform, seek freeze) + validated Master layout mockup (single Search workspace, compact sticky Now Playing with artwork backdrop, expanded Now Playing, full-height Up next, left sidebar Invite/QR) + UX quick wins

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Guest joins and acts reliably (Priority: P1)

A guest opens an invite link (LAN or OpenTunnel), enters a display name and joins the
party immediately or asks for approval, then can search, queue and vote after a refresh,
a new tab, a WebSocket reconnect or an expired broadcast snapshot.

**Why this priority**: If joining or identity recovery fails, the entire democratic flow is
unusable.

**Independent Test**: Server integration tests cover open lobby, approval-required lobby,
rejection and re-join, refresh/new tab identity reuse via `/api/me`, and a browser-level
test (Playwright-style or scripted fetch/WS) proves join succeeds even when submitted
before the WebSocket OPEN event.

**Acceptance Scenarios**:

1. **Given** an open lobby and a fresh session, **When** the guest submits the join form
   before the WebSocket is open, **Then** the join action is queued, sent on OPEN, and the
   guest reaches the home screen without a "Not connected" error.
2. **Given** an approval-required lobby, **When** the guest joins, **Then** the pending
   screen is shown immediately, and the home screen appears on approval.
3. **Given** a joined guest, **When** they refresh or open a second tab, **Then** their
   participant identity is restored from `/api/me` without depending on display-name
   matching.
4. **Given** a server acknowledgement, **When** the join action succeeds, **Then** the
   server sends a direct `joined` acknowledgement with the participant id and role in
   addition to broadcasting the snapshot.

### User Story 2 - Thumbnails display everywhere (Priority: P1)

Every track surface (Master search, queue, Now Playing compact/expanded, kiosk, guest
search/queue/now playing, TV screen) displays provider artwork with a clean fallback.

**Why this priority**: Missing artwork was a visible regression across every surface.

**Independent Test**: HTTP header test asserts `/api/thumbnail/...` is cross-origin
embeddable while other routes keep same-origin CORP; component/CSS checks and a release
smoke test confirm images load in the Tauri WebView and guest/TV pages.

**Acceptance Scenarios**:

1. **Given** a Tauri Master WebView at `tauri://localhost`, **When** a thumbnail is loaded
   from `http://127.0.0.1:<port>/api/thumbnail/...`, **Then** the image loads and is
   rendered instead of being blocked by CORP.
2. **Given** a thumbnail URL changes, **When** the new image loads, **Then** the loaded
   state is keyed by `src` and is never reset by an effect after the load event.
3. **Given** the guest or TV page, **When** an image has `hidden` before loading, **Then**
   CSS never overrides `hidden` and the fallback is displayed until load succeeds.

### User Story 3 - Waveform always displays reliably (Priority: P1)

The single SoundCloud-style waveform renders for all supported providers, including long
live YouTube/WebM tracks with an unknown container duration, with explicit loading and
unavailable states and readable unplayed bars.

**Why this priority**: The waveform is the only progress/seek control; a blank waveform
breaks both orientation and seeking.

**Independent Test**: Unit tests cover waveform analysis returning a positive decoded
duration for duration-less sources and v3 sidecar validation/regeneration; live probe for
"YouTube Ondubground meets Crête & Moustache - No Logo Live Session" yields non-empty
peaks and a positive duration; UI tests confirm no fake single-bar render.

**Acceptance Scenarios**:

1. **Given** a track whose container has no duration, **When** waveform analysis
   completes, **Then** decoded duration and peaks are returned and used as duration
   fallback across Master, kiosk, guest and TV.
2. **Given** waveform peaks are being computed, **When** the Now Playing block is shown,
   **Then** a discrete "Analyzing waveform…" placeholder is displayed, not a single fake
   bar.
3. **Given** waveform computation fails, **When** the UI updates, **Then** the
   unavailable/error state falls back to one seekable linear progress bar (when duration is
   known) and retries automatically on the next track/load.
4. **Given** a stale or invalid `/api/thumbnail`-adjacent waveform cache (wrong length,
   empty, all-zero, size mismatch), **When** loaded, **Then** it is rejected and
   recomputed as `.waveform.v3` metadata sidecar.

### User Story 4 - Seeking never freezes the app (Priority: P1)

Clicking or dragging the waveform seeks without blocking status polling, pause, stop or
other controls; incomplete streaming tracks report non-seekable until fully downloaded.

**Why this priority**: The freeze made the app unusable during seek.

**Independent Test**: Concurrency test with a slow/blocking reader proves `status()`,
`stop_immediate()` and a subsequent seek stay responsive while a seek is preparing; a
streaming source reports `seekable = false` until `relink_stream_path` completes.

**Acceptance Scenarios**:

1. **Given** a complete local file, **When** the user seeks, **Then** source preparation and
   prebuffering happen outside the active mutex, stale seeks are discarded through a
   generation token, and old playback stays untouched if preparation fails.
2. **Given** a streaming track still downloading, **When** status is read, **Then**
   `seekable` is false and the UI disables seek with an explanatory tooltip.
3. **Given** a seek is in progress, **When** status/stop/pause is called, **Then** it returns
   promptly (< 100 ms in the test) and the obsolete seek cannot replace newer state.

### User Story 5 - Master uses the validated player layout (Priority: P1)

The Master console has four themes (Search, Share, Room, Settings), no separate Play page,
a sticky-bottom Now Playing dock below the scrollable center content (search results) with
full-height artwork and expanded-size waveform, a full-height right column with Up next /
History tabs, and a compact sticky-bottom Invite QR/copy card inside the left sidebar.

**Why this priority**: The owner validated this layout as the target UX.

**Independent Test**: `svelte-check` passes, the rendered Master shows 4 nav items, one
search input, one Now Playing block (+ expand), one Up next column and the Invite QR inside
the sidebar; no legacy Play workspace or duplicate invite QR remains.

**Acceptance Scenarios**:

1. **Given** the Master at desktop width, **When** Search results scroll, **Then** the
   Now Playing dock stays sticky at the bottom with artwork backdrop, full-height larger
   artwork, expanded-size waveform, times, transport, **Skip** only (no Master Vote button),
   volume and expand button; search results remain visible above it.
2. **Given** the user clicks expand or the artwork, **When** the Now Playing panel opens,
   **Then** a modal shows large artwork, large waveform, transport, Skip and volume, and
   closes via Escape/backdrop/button without reflowing results.
3. **Given** the left sidebar, **When** the party runtime is active, **Then** the Invite card
   is sticky at the bottom and shows a large borderless QR, Share/Copy link button and
   Public/LAN toggle when OpenTunnel is active, with no raw URL displayed.
4. **Given** the Share workspace, **When** opened, **Then** it shows TV screen links/QR,
   runtime controls and kiosk button, without duplicating the guest invite QR.
5. **Given** queued tracks or past playback, **When** the host uses the right column,
   **Then** Up next has a per-track remove button for moderation and History lists started
   tracks newest-first with a Replay action that re-adds the track using its cached audio when
   available. Pending additions are unlimited and re-rank on every addition.
6. **Given** a search result longer than the server limit, **When** added by Master or guest,
   **Then** the client sanitizes/truncates the title to 120 characters before queueing.

### User Story 6 - Guest/TV/kiosk polish and UX quick wins (Priority: P2)

Guests get a reconnect/offline banner, safe-area padding, remembered nickname, tap/swipe
sheet dismissal and richer feedback; TV/kiosk gain fullscreen controls and auto-hidden
cursor; Master gains keyboard shortcuts, aria-live announcements, local search history,
add-to-queue feedback/dedupe indication, Stop/Restart confirmations, queue total duration
with fairness tooltip and unified loading/empty/error states.

**Why this priority**: These improve daily usability without blocking the stability fixes.

**Independent Test**: `svelte-check`, server HTML/CSS regression tests, and manual smoke
checks verify shortcuts, toasts, confirmations, queue header, TV fullscreen and guest
reconnect banner.

**Acceptance Scenarios**:

1. **Given** the Master, **When** the user presses Space, S, Ctrl/Cmd+K, `/`, Escape or M,
   **Then** the documented action runs (ignored while typing in inputs).
2. **Given** a queued track, **When** added, **Then** the button shows Added/Queued and a
   toast names the track; duplicates are indicated.
3. **Given** Stop/Restart party, **When** clicked, **Then** a confirmation dialog is shown.
4. **Given** the guest on mobile, **When** the keyboard or sheet opens, **Then** safe-area
   insets apply and the sheet closes via swipe down or backdrop tap.
5. **Given** the TV screen, **When** idle, **Then** the cursor hides automatically; a
   fullscreen button (kiosk/TV where allowed) is available.

### User Story 7 - Non-regression and release (Priority: P1)

Existing search autocomplete continues to work in Master and guest; all tests, clippy,
svelte-check and Linux arm64 release build pass and docs/hashes are updated.

**Why this priority**: The fix batch must not regress working features and must be
releasable.

**Independent Test**: `cargo test --workspace`, rodio tests, clippy, `svelte-check`,
frontend build, release smoke, MPRIS smoke and docs hash verification.

**Acceptance Scenarios**:

1. **Given** the Master top search, **When** typing two or more characters, **Then**
   suggestions still appear after debounce and keyboard navigation works.
2. **Given** the guest search, **When** typing, **Then** `/api/suggest` suggestions still
   appear, and a regression test prevents accidental removal.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-000 Embedded page syntax safety**: Both embedded guest/TV scripts MUST parse as valid
  JavaScript in every build (no unescaped apostrophes in single-quoted strings); integration
  tests validate both scripts with `node --check` when Node is available.
- **FR-001 Guest join**: The guest client MUST queue outgoing actions until the WebSocket is
  OPEN (or retry safely), disable/show "Connecting…" while connecting, and never lose a
  submitted join. The server MUST send a direct acknowledgement containing participant id
  and membership role in addition to broadcasting; identity MUST come from `/api/me` /
  session mapping, never display-name matching.
- **FR-002 Thumbnails**: `/api/thumbnail/{provider}/{source_id}` responses MUST carry
  `Cross-Origin-Resource-Policy: cross-origin` (or omit CORP) while other routes keep
  `same-origin`; `TrackThumb` MUST key load failure/success by `src` without an `$effect`
  reset race; guest/TV image `hidden` states MUST not be overridden by CSS; thumbnails
  MUST be usable as Now Playing backgrounds.
- **FR-003 Waveform**: Analysis MUST return both peaks and decoded duration; waveform
  duration MUST serve as fallback for missing container duration in playback status; sidecar
  cache MUST be `.waveform.v3` JSON metadata (`version`, `file_size`, `duration_secs`,
  `peaks`) validated and regenerated when invalid/stale; UI MUST expose
  loading/ready/unavailable states, never render a single fake bar, keep unplayed bars
  readable, and fall back to one linear seekable bar when unavailable.
- **FR-004 Seek**: `AudioPlayer::seek` MUST NOT hold the active mutex while opening, seeking
  or prebuffering; a generation token MUST cancel stale seeks and be invalidated by
  play/stop/seek mutations; `PlaybackStatus` MUST include `seekable` (false for streaming
  incomplete tracks and transitions); UI MUST disable seek until complete with a tooltip;
  status/pause/stop MUST remain responsive during a slow seek.
- **FR-005 Master IA**: Remove the Play workspace; Search is the default home. Center:
  scrollable search results with filters, thumbnails, add buttons and infinite scroll, plus a
  sticky-bottom Now Playing dock with current artwork background + dark overlay, full-height
  larger artwork, expanded-size waveform + times, Play/Pause, **Skip** only (no Master Vote
  control), volume and expand. Right: full-height independent-scroll Up next / History tabs;
  Up next has host moderation remove buttons, History lists started tracks newest-first with a
  Replay action reusing cached audio. Left: Search/Share/Room/Settings nav + sticky-bottom
  compact Invite card (large borderless QR, no URL, Share/Copy link, Public/LAN toggle when
  tunnel active). Pending queue has no 3-track cap and re-ranks on every addition.
- **FR-006 Expanded Now Playing**: An accessible modal/panel opens from expand/artwork with
  thumbnail background, large artwork, large waveform, transport, Skip and volume; closes with
  Escape, backdrop or close button. Master Skip-vote UI is removed; guest skip voting remains.
- **FR-007 Share/Room/Settings**: Share keeps TV screen LAN + OpenTunnel links with QR/copy,
  runtime start/restart/stop and kiosk action; no duplicate guest invite QR. Room keeps join
  policy, pending approvals, moderation and presence/ping. Settings keeps diagnostics/volume.
- **FR-008 Guest/TV/kiosk polish**: Guest reconnect/offline banner, safe-area CSS, remembered
  nickname (not identity), swipe-down/tap close sheet, optional haptics on Skip/Queue; TV and
  kiosk get fullscreen control where supported and auto-hidden cursor; TV remains read-only.
- **FR-009 UX quick wins**: Master keyboard shortcuts (Space, S, Ctrl/Cmd+K, `/`, Escape, M),
  aria-live announcements, local search history, suggestion keyboard navigation, add
  feedback with duplicate indication, Stop/Restart confirmations, queue total duration and
  fairness tooltip, unified loading/empty/error states.
- **FR-010 Non-regression & delivery**: Autocomplete in Master and guest MUST keep working
  with a regression check; all tests/clippy/svelte-check pass; docs/README/handoff updated;
  Linux arm64 release artifacts rebuilt and hashes recorded; no Chromecast/DLNA/native cast.
- **FR-011 Proposal titles**: Long provider titles MUST be sanitized (control characters removed)
  and truncated to the 120-character server limit with an ellipsis in Master and guest before
  queueing; server validation stays strict and accepts exactly 120 characters.
- **FR-012 Queue, history & moderation**: Pending proposals MUST NOT be capped at 3 per
  participant by default; each addition and removal re-ranks the fair queue immediately. Host
  moderation MUST be able to remove a pending proposal (audited, fairness counters unchanged).
  Playback history MUST be retained in memory (newest-first, capped at 50) with title,
  provider/source id, round and proposer; replay re-adds the track via the normal queue path
  and reuses cached audio when present.

### Key Entities

- **WaveformAnalysis / WaveformSidecar**: peaks, decoded duration, version, file size.
- **PlaybackStatus.seekable**: whether the active track supports seeking now.
- **Seek generation token**: monotonically increasing token cancelling stale seeks.
- **ServerMessage::Joined**: direct join acknowledgement with participant id.
- **Master Now Playing**: sticky-bottom dock + expanded modal backed by shared waveform/backdrop.
- **Sidebar Invite card**: sticky-bottom, large borderless QR, Share/Copy link, Public/LAN
  selection, no displayed URL.
- **PlaybackHistoryEntry**: playback id, round, participant/display name, title, provider,
  source id; newest-first in `PartySnapshot.history`.

## Success Criteria *(mandatory)*

- **SC-001**: Fresh guest joins and acts in open and approval-required lobbies; submitting
  before WS open succeeds; refresh/new tab keeps identity; automated tests cover all cases.
- **SC-002**: Thumbnails render on every surface and as Now Playing background; thumbnail
  responses are cross-origin embeddable; no hidden-state CSS regression; release smoke passes.
- **SC-003**: Waveform yields non-empty peaks + positive duration for standard and live/long
  tracks including the No Logo Live Session; loading/unavailable/fallback states observable;
  no fake single bar.
- **SC-004**: Seek never holds the active mutex during preparation; `status()`/`stop()` stay
  responsive during a slow seek; incomplete streams report non-seekable and UI disables seek.
- **SC-005**: Master shows 4 nav themes, one sticky-bottom Now Playing dock with full-height
  artwork/expanded-size waveform and expand modal (Skip only, no Vote button), full-height
  Up next/History right column with remove/replay actions, sticky-bottom borderless large QR
  Invite card without URL; `svelte-check` 0 errors/warnings; no Play workspace or duplicate
  invite QR. Unlimited queue additions re-rank immediately.
- **SC-006**: All workspace and rodio tests, clippy, svelte-check, frontend build, release
  smoke, MPRIS smoke pass; Linux arm64 artifacts rebuilt and docs hashes/test counts updated.
- **SC-007**: Master/guest search autocomplete verified; out-of-scope items explicitly
  documented (Chromecast, DLNA, native cast, Android build, manual proposals).
