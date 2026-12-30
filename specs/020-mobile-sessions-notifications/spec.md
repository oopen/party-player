# Feature Specification: Mobile Sessions, Media Notifications and UX Polish

**Feature Branch**: `feature/019-roadmap` (020 slice)

**Created**: 2026-12-29

**Status**: Draft (Wave 0 spec)

**Input**: Post-`v0.1.2` Android APK and desktop feedback: unify desktop/Android update
lifecycle; add Android Media3/MediaSession notification with progress, vote-skip actions,
lockscreen/headset/Bluetooth controls, audio-focus and network-change handling; map desktop
MPRIS Next to vote skip; add Android SAF folders without copying files; make guest session
cookies persistent until party close and fix reconnect/name conflicts; exclude offline guests
from skip-vote quorum; refresh mobile UI (larger QR, Runtime in Settings, Android back closes
Now Playing sheet, live volume drag, top minimal toasts, Settings accordions, collapsible
lyrics, GitHub link, dev branch display); keep notifications minimal; exclude sensitive server
state from Android backups.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Updates behave the same on desktop and Android (Priority: P1)

A user launches Party Player after updating. Both desktop and Android automatically check for
updates at startup, reconcile the previous update state against the installed version, clear
any stale update banner, and show one concise “Updated to vX” notification on the next launch
after an installation actually succeeded. Dismissed and pending state survives restarts and
crashes without resurrecting an old banner.

**Why this priority**: The current update state lives only in frontend storage and can keep
showing an update that is already installed or lose the installed notification across the
Android installer/process restart.

### User Story 2 - Android playback works from the system media notification (Priority: P1)

While Party Player plays on Android, the foreground notification and lockscreen use a stable
Media3 `MediaSession` with current artwork, title, artist, elapsed/duration progress, play/pause,
Next mapped to the Master vote-skip action, and contextual Skip/Keep vote actions when a skip
motion is open. Wired/Bluetooth headsets and Bluetooth AVRCP controls behave identically.
Progress updates are throttled and never re-alert or spam the notification shade.

**Why this priority**: Android's current notification lacks progress, vote-skip actions and
reliable Bluetooth/lockscreen behavior, and high-frequency position updates can cause battery
and notification churn.

### User Story 3 - Desktop media keys use vote skip (Priority: P1)

Pressing Next on Linux MPRIS (or the desktop media controls equivalent) opens/joins the
current skip vote and casts the host Yes ballot, exactly like the Master Skip vote button and
the Android Next action. It never force-skips; the explicit host override remains the audited
“Remove track” action.

**Why this priority**: The current desktop Next path calls the direct host skip action and
diverges from the democratic vote model.

### User Story 4 - Android folder libraries work through SAF without copying (Priority: P1)

On Android, the host adds a music folder through the system folder picker. Party Player keeps
the persisted tree URI permission, scans documents in bounded batches through
`ContentResolver`/`DocumentsContract`, caches metadata in the collection index, and reads
audio directly from a read-only content file descriptor for tags, analysis, waveform and
playback — without copying files into app storage. Revoked or removed tree permissions mark
the folder unavailable with a clear recovery path instead of crashing or silently deleting the
library.

**Why this priority**: Android folder picking is currently unsupported, and copying libraries
is unacceptable for large local collections.

### User Story 5 - Guests keep their session across browser/process kills (Priority: P1)

A guest who joins a party keeps the same signed session cookie when the browser tab, browser
process or Android WebView is killed and reopened during the same party. The cookie is
persistent for the lifetime of the party, Android WebViews flush cookies before process death,
and the server restores the existing participant mapping without showing a spurious “name
already taken” conflict. Sessions are revoked only by deliberate party stop, invite rotation
or explicit revocation; transient Master exit/crash/update and offline grace do not revoke them.

**Why this priority**: Losing a session cookie turns a returning guest into a duplicate name,
breaks their queue slot/likes and makes mobile guests repeatedly rejoin.

### User Story 6 - Offline guests cannot block a skip vote (Priority: P1)

When a skip vote opens, only currently online/reachable guests (plus the host) are eligible
voters. Guests without a live heartbeat-verified connection are excluded immediately, and an
eligible guest who disconnects without voting is removed from the denominator and the outcome
is re-evaluated without waiting for the offline grace period. Ballots cast while online remain
valid, and the motion passes or rejects exactly once.

**Why this priority**: A single offline guest currently keeps quorum open until the 15-minute
grace period expires even when everyone present agrees to skip.

### User Story 7 - Android Back closes Now Playing without leaving the app (Priority: P1)

On Master and Guest Now Playing sheets, Android Back closes the sheet and returns to the
underlying workspace/party view. It does not navigate away, hide the app or leave a ghost
history entry; a subsequent Back behaves normally.

**Why this priority**: Users currently lose their place or leave the app when dismissing the
mobile sheet with the system back gesture.

### User Story 8 - Mobile UI polish and accessible controls (Priority: P2)

On mobile: invite and TV/share QR codes are large enough to scan; Runtime controls live in
Settings instead of a Share tab; the volume slider applies changes live while dragging; toasts
are compact, top-anchored and minimal; Settings accordions toggle reliably and keep their
state; lyrics are collapsible with the redundant Lyrics jump button removed/fixed; Settings
contains a clear GitHub link and displays the dev branch in development builds.

**Why this priority**: These are high-visibility usability regressions reported after testing
the Android APK.

### User Story 9 - Android interruptions and network changes are handled cleanly (Priority: P1)

Audio focus loss/transient loss/ducking, headphone unplug (becoming noisy) and default-network
changes are handled without crashing, spamming notifications or corrupting play state.
Transient interruptions pause and resume only when appropriate; network changes refresh LAN
advertising/invite URLs and tunnel state without stopping local playback or revoking guest
sessions.

**Why this priority**: Mobile calls/notifications, headphone changes and Wi-Fi/mobile handovers
are normal party conditions and must not break background playback.

### User Story 10 - Minimal notifications and safe Android backups (Priority: P2)

Master/guest notifications are concise and limited to actionable or exceptional events, with
durable history retained in the notification center. Android cloud backup/device transfer never
contains server signing secrets, invite tokens, guest sessions, host paths/tree URIs or other
sensitive local state.

**Why this priority**: Too many noisy toasts reduce trust, and Android backups could otherwise
exfiltrate the local party's authority material.

## Requirements

### Update lifecycle (desktop + Android)

- **FR-001 Startup check**: The Master MUST run one automatic update check per process launch
  on both desktop and Android, regardless of the previous cached check age (cached status is
  only an offline/display fallback). Automatic failures are silent; manual Settings checks keep
  explicit success/error feedback. Existing signed desktop updater and Android APK SHA-256 /
  allowed-GitHub-URL safeguards remain mandatory.
- **FR-002 Persistent update state**: Update state MUST be versioned and persisted reliably
  across restarts, WebView storage loss and Android installer process deaths. Rust owns the
  authoritative `update-state.json` in the app data directory (pending target version, dismissed
  tag, last-notified installed version, last check metadata); the frontend may mirror it. On
  startup/check the state MUST be reconciled with `env!("CARGO_PKG_VERSION")`: if the installed
  version is greater than or equal to the stored latest/pending target, `update_available` is
  cleared, the stale banner is hidden and obsolete fields are removed. Target mismatches or
  corrupt files are discarded safely without blocking startup.
- **FR-003 Installed notification**: Before starting a desktop install/restart or handing the
  Android installer an APK, the app MUST persist the pending target version. On the next launch,
  if the installed version is at least that target and it has not been notified yet, the Master
  MUST show one concise in-app “Updated to vX” toast and clear the pending marker. Cancelled
  installs or unchanged versions MUST NOT show the notification. The update banner MUST NOT
  reappear for the installed version.

### Android media controls and playback integration

- **FR-004 Media3 session and notification**: On Android, replace the legacy framework
  `MediaSession`/`Notification.MediaStyle` with a stable Media3 `MediaSession` (pinned stable
  version recorded in `docs/developer/versions.md`) hosted by the existing foreground
  `MediaPlaybackService`. Keep one low-importance ongoing media notification/channel with
  `setOnlyAlertOnce(true)`, public lockscreen visibility, artwork, title, artist, duration and
  current position. The notification MUST show playback progress (elapsed/total) for seekable
  duration and stay consistent with the paused/stopped state.
- **FR-005 Notification and session actions**: The Media3 session/notification MUST expose
  play/pause (toggle reflects current state), Next, contextual skip-vote actions, and stop where
  appropriate. Next MUST map to the Master vote-skip action (`request_skip_vote`: open the skip
  motion if needed and cast the host’s Yes ballot), never a direct force-skip. When a skip
  motion is open and the host has not voted, the notification/session MUST offer Skip vote
  (Yes) and Keep (No) actions; when not applicable they are hidden/disabled. Custom actions MUST
  be available from lockscreen/MediaSession controllers as well as the notification. Errors
  (closed vote, already voted, no current playback) are ignored/logged without crashing.
- **FR-006 Lockscreen, headset and Bluetooth**: Media3 session callbacks and media-button
  handling MUST support lockscreen play/pause/Next, wired headset hook/play/pause/Next, and
  Bluetooth AVRCP/headset controls. Session metadata/state/actions update immediately on track,
  playback, artwork and skip-vote changes; the session is released and media-button handling
  stops when playback stops or the service is destroyed.
- **FR-007 Throttled updates**: Position/progress-only updates MUST be coalesced to at most one
  update per second (immediate updates for play/pause, track metadata, artwork, next/skip-vote
  availability or action state). No notification sound/vibration/re-alert, no duplicate
  notification posts, and no callbacks left running after stop/destroy. Rust must not block the
  monitor loop on notification work.
- **FR-008 Desktop MPRIS parity**: `MediaControlEvent::Next` (MPRIS/hardware media controls)
  MUST invoke the same vote-skip action as the Master Skip vote button and Android Next,
  replacing `host_skip_action`. Previous/seek/play/pause/toggle/volume behavior stays coherent;
  metadata/state/progress stay synced. Direct force-skip remains only the explicit audited host
  Remove track moderation action.
- **FR-024 Audio focus and interruptions**: On Android, requested audio focus MUST handle
  `AUDIOFOCUS_LOSS` (pause, no auto-resume), `AUDIOFOCUS_LOSS_TRANSIENT` (pause and remember
  transient interruption), `AUDIOFOCUS_GAIN` (auto-resume only if interrupted transiently and
  the user did not pause/stop), `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK` (temporary duck applied to
  the Rust audio path and restored on gain without changing the user’s stored volume), and
  `ACTION_AUDIO_BECOMING_NOISY` (pause on headphone unplug with no auto-resume). Focus loss
  updates the notification/media session once and never leaves stale “playing” state.
- **FR-025 Android network-change handling**: Listen for default-network changes via
  `ConnectivityManager.NetworkCallback` in the Android shell and forward debounced, coalesced
  network-state changes to Rust. When the party is active, Rust MUST reconcile runtime state:
  re-check LAN address/QR/invite links, restart mDNS advertising and the tunnel generation as
  needed, and publish runtime/invite updates without stopping the guest server, playback or
  revoking sessions. Losing network marks tunnel/remote availability appropriately while local
  playback and LAN server state remain stable; regaining network re-establishes remote access.
  Avoid restart storms on rapid changes and avoid duplicate/noisy notices.

### Android SAF collection

- **FR-009 SAF folder picking without copy**: On Android, `pick_collection_folders` MUST open
  the SAF tree picker (`ACTION_OPEN_DOCUMENT_TREE` with read + persistable permission), call
  `takePersistableUriPermission`, and persist the tree URI plus display name in the host-only
  collection index. Audio files MUST NOT be copied into app storage or cache. Desktop keeps the
  native folder picker; guests never receive host paths, tree URIs or document IDs.
- **FR-010 Batch scan and metadata cache**: Android SAF scanning MUST use
  `ContentResolver`/`DocumentsContract` child queries with batched cursor projection
  (document ID, display name, MIME type, size, last modified), an iterative work queue with
  visited-ID cycle/depth guards, not naive recursive per-file traversal. Skip non-audio and
  virtual/system entries, enforce sane depth/entry caps, persist metadata and analysis cache in
  `collection.json`, compute a stable opaque `source_id` from the tree URI + document ID, and
  support incremental rescans by size + last-modified while removing disappeared documents.
- **FR-011 Direct reads and revoked URIs**: Tags, duration/waveform analysis and playback MUST
  read directly through `ContentResolver.openFileDescriptor(uri, "r")` (or an equivalent
  seekable in-process descriptor/stream) with descriptors closed deterministically; no copy
  path is allowed. Unsupported/non-seekable providers produce a clear unavailable error rather
  than silent copying. Revoked or lost URI permissions (including at startup), deleted
  documents and provider errors MUST mark the folder/tracks unavailable without crashing or
  deleting cached analysis; the UI offers re-authorize and remove actions. Removing a folder
  releases its persisted URI permission and index entries gracefully.

### Guest session, cookies and skip quorum

- **FR-012 Persistent guest cookie**: The guest session `Set-Cookie` MUST include an explicit
  `Max-Age` (constant for the party lifetime, at least 30 days and refreshed on valid session
  exchange/re-exchange) while keeping `HttpOnly; SameSite=Strict; Path=/`. Android WebView MUST
  enable cookies and call `CookieManager.flush()` on pause/stop and after cookie-affecting
  events so the cookie survives process death; standard browsers rely on the persistent cookie.
  Do not set `Secure` on plain LAN HTTP.
- **FR-013 Session survival and name conflict fix**: A guest session and participant mapping
  MUST survive browser/tab/process kills, reloads, transient Master restarts/crashes and
  offline grace removal. `/api/me` and idempotent `join` restore the same participant identity
  (including when currently pending or in offline grace) without checking display-name
  uniqueness against the caller’s own identity. A returning guest with a valid session cookie
  MUST never see “name already taken”. Genuine duplicate names return a stable error (with
  compatible text/error code) without resetting the session; guests never reclaim an identity
  by name alone. The guest client revalidates session/identity before surfacing a name error.
- **FR-014 Revocation scope**: Guest sessions are revoked ONLY by deliberate party stop, invite
  token rotation or explicit revoke-all action (plus bounded capacity eviction/new-party reset).
  Master exit/crash/update/restart, network changes, client disconnects and offline grace
  expiry MUST NOT revoke sessions or clear the cookie mapping; after grace removal the guest
  may rejoin with the same session. Stop/rotation/revoke close affected sockets with the
  existing terminal codes and reject old cookies with 401.
- **FR-015 Online-only skip quorum**: Skip-vote eligible voters at motion open MUST be the host
  (always reachable locally) plus approved guests with a live heartbeat-verified WebSocket
  session; pending, offline, disconnected and read-only screen clients are excluded. Strict
  majority is computed over the current eligible set. If an unvoted eligible guest disconnects,
  leaves or is removed while the motion is open, remove them from the eligible denominator
  immediately and re-evaluate pass/reject using existing outcomes; ballots cast while eligible
  remain counted and outcomes/events publish at most once. A guest who was not eligible at
  open cannot vote on that motion even after reconnecting. Master and guest skip counts,
  notices and snapshots reflect only the live eligible set.

### Master UI, mobile controls and notifications

- **FR-016 Larger mobile QR codes**: Invite and TV/share QR codes MUST be larger and responsive
  on phones (TV rows stack as needed; QR target roughly 160–220 CSS px on phones, invite QR
  centered up to about `min(68vw, 280px)` without overflowing 320–360 px viewports), keeping a
  white quiet zone, crisp SVG rendering and visible copy/share actions. Desktop layout remains
  balanced and usable.
- **FR-017 Runtime moved to Settings**: Move the party Runtime panel (live status, Start,
  Restart, Stop, guest server/mDNS/tunnel status, preferred-port fallback/reset) from Share
  into Settings on all viewports; remove the mobile Share Runtime tab (Share becomes Invite/TV).
  Avoid duplicate control panels. If a preferred-port warning is relevant to sharing, keep only
  a concise read-only warning/link to Settings there. Confirmation dialogs and runtime events
  continue to work.
- **FR-018 Android Back closes Now Playing**: On Master expanded Now Playing and guest player
  sheet, opening the sheet MUST push a history sentinel; Android/browser Back MUST close only
  the sheet via `popstate` without leaving the app, changing route or breaking focus/scroll.
  Closing by button/backdrop/Escape/touch MUST consume or normalize the sentinel so no ghost
  history entry remains and the next Back behaves normally. This applies to Master and embedded
  guest pages, with desktop Escape unchanged.
- **FR-019 Live volume drag**: Slider `input` events MUST apply volume to playback continuously
  while dragging (throttled/coalesced around 20–30 Hz, last-write-wins), while UI value updates
  immediately; release/change commits the exact final value. Out-of-order backend responses
  must not snap the slider back mid-drag; mute toggle remains immediate; keyboard changes work;
  no toast is emitted for normal volume changes.
- **FR-020 Minimal toasts and notification policy**: Master toasts MUST render top-center under
  the safe area (compact pill/card, small icon, single-line truncated title, optional concise
  one-line detail, limited stack, ~4 s auto-dismiss, dismiss button, aria-live, non-blocking)
  instead of covering the bottom controls. Apply a minimal/concise notifications policy on
  Master/guest: short actionable/exceptional titles/details, no raw errors/dev noise, coalesce
  repeats, suppress echoes of the user’s own routine actions and churn from polls/reconnects.
  Toast-worthy events are actionable join requests, guest-open skip votes, actionable failures
  and one-time update/status notices; routine approvals, offline/quit chatter, likes and
  pass/reject results remain in durable history/preferences rather than firing noisy toasts.
  Guest skip notices stay one-shot per motion; Android system notifications stay limited to the
  single media notification (no party-event notification spam). Notification preferences still
  control toast eligibility while history remains available.
- **FR-021 Settings accordion fix**: Settings collapsible sections (Audio diagnostics, Audit
  activity and any new Runtime/lyrics sections) MUST toggle reliably by mouse, touch and
  keyboard, keep chevron/aria-expanded in sync, and preserve user toggles across unrelated
  reactive updates; initialize desktop open/mobile collapsed without forcing state on resize
  after mount.
- **FR-022 Collapsible lyrics and cleanup**: Lyrics in Master expanded Now Playing and the guest
  player sheet MUST be collapsible via an accessible header control (`aria-expanded`,
  `aria-controls`, chevron), default collapsed on mobile, expand on demand (loading lyrics when
  opened), preserving sync/seek and auto-follow only while expanded. Remove the redundant mobile
  “Lyrics” jump button inside the Master expanded sheet; keep at most one coherent lyrics
  affordance (opening Now Playing with lyrics expanded) and make it reliable. No layout shift or
  focus trap breakage.
- **FR-023 GitHub link and dev branch display**: Settings MUST include a clear GitHub repository
  link (`https://github.com/oOpen/party-player`) that opens externally safely on desktop/mobile,
  alongside version/target/license. Development builds (debug or non-release branch) MUST show
  the Git branch (and optional short commit/dirty marker) supplied at build time; release builds
  omit branch info. Never read Git at runtime on-device, never expose local paths or secrets;
  sanitize/truncate the branch label.

### Privacy and validation

- **FR-026 Android backup exclusion**: Android MUST exclude sensitive server/local state from
  cloud backup and device transfer: set `android:allowBackup="false"` and add explicit
  `dataExtractionRules`/`fullBackupContent` exclusions (defense in depth) covering
  `guest-server-state.json` (session signing secret, invite token/sessions), `collection.json`
  (host paths/tree URIs), history/likes/notifications/settings/update state and app cache. No
  signing secrets, tokens, host paths, tree URIs or session cookies may reach backups.
- **FR-027 Validation and documentation**: Add/update automated tests for update reconciliation
  and notification-once behavior, cookie header/Max-Age/session persistence/idempotent join and
  revocation scope, online-only skip quorum and mid-vote disconnect resolution, notification
  policy/coalescing, MPRIS/Android action mapping, build-info branch display, SAF scan/cursor
  logic and network-focus state helpers where testable. Update developer/user docs
  (`docs/developer/updates.md`, `architecture.md`, `versions.md`, relevant `docs/users/*`) and
  this spec’s tasks. Run repository `just` checks/tests sequentially via the validator lead;
  all new user-facing strings stay English source, externalized/i18n-ready, accessible and
  responsive.

## Key Contracts and Decisions

- **Update state file and Tauri commands**: Rust persists `update-state.json` in app data with
  at least `{ schema_version, pending_target: Option<String>, last_notified_version:
  Option<String>, dismissed_tag: Option<String>, last_checked_at_secs: Option<u64> }`. Add
  Tauri commands `mark_update_install_started(version)`, `take_update_installed_notification()`
  (returns the newly installed version once, clears pending and records notified) and
  `set_update_banner_dismissed(tag)` / `get_update_state()` (or equivalent merged into
  `check_for_update` without breaking existing DTO fields). `UpdateStatusDto` keeps existing
  JSON field names; frontend `api.ts` types mirror any additive fields.
- **Android media contract**: Rust `AndroidMediaState` adds camelCase JSON fields for
  `positionMs`, `durationMs`, skip-vote availability/vote state (`skipVoteOpen`,
  `hostVoted`, `canNext`); Android-to-Rust actions keep `play`, `pause`, `toggle`, `next`,
  `stop` and add `skipVote`, `skipVoteKeep`, plus duck/unduck handling. `next` and `skipVote`
  both route to host vote-skip semantics. Media3 uses stable releases only; pin the exact
  Media3 version and update Gradle/versions docs in the same change.
- **SAF contract**: Collection index gains a location enum (`path` for desktop, `tree` for
  Android SAF) plus opaque tree URI/document metadata (host-only). Kotlin plugin exposes
  `pickTree`, `scanTree` (batched entries), `openDocumentFd` (detached read-only fd) and
  `releaseTree`; Rust wraps it in an Android-only module and keeps `local` `source_id`s opaque
  (`hash("tree", tree_uri + document_id)` for SAF, path hash for desktop). Guests receive only
  provider/source IDs; never URIs/paths.
- **Session cookie decision**: `SESSION_COOKIE_MAX_AGE_SECS = 30 * 24 * 60 * 60` (30 days),
  refreshed on valid invite exchange; server-side revocation is authoritative at deliberate stop,
  rotation and explicit revoke. Keep `HttpOnly; SameSite=Strict; Path=/`; conditional `Secure`
  is not added for plain LAN HTTP. Android WebView flushes cookies on lifecycle pause/stop and
  cookie changes.
- **Skip-vote decision**: Reachability means host locally or a live heartbeat-verified guest
  WS bound to an approved participant. Eligibility is snapshotted from reachable approved
  members at open and monotonically removes unvoted voters who become unreachable/removed during
  the motion; already-cast ballots stay. Outcome is recomputed immediately and published once.
- **Notification policy decision**: Durable notification history and preferences keep existing
  categories (`guest_presence`, `skip_votes`, `likes`); toast eligibility is narrower and
  concise as described in FR-020. No new Android notification channels for party events; only
  the media playback notification is ongoing, and update-installed feedback is an in-app toast.
- **Copy and privacy decisions**: No audio copy for SAF; no host paths/URIs/tokens/secrets in
  guest payloads, logs, tracked files or Android backups. Preserve the guest listener rule and
  Master-only authority. No Apple builds, no prerelease dependencies, no new network services.

## Success Criteria

- Desktop and Android both auto-check on every launch; after installing a newer version the
  stale banner is gone on first launch and exactly one “Updated to vX” toast appears; a
  cancelled/failed install does not claim success.
- Android notification/lockscreen/headset/Bluetooth show artwork, progress, play/pause, Next
  (vote skip) and contextual Skip/Keep; progress updates are ≤1 Hz; no re-alert churn; MPRIS
  Next vote-skips without force-skipping.
- Android SAF adds a tree folder, scans in batches, plays/analyzes directly via read-only fd
  without copying, persists URI permission across reboot, and handles revoked permissions with
  a recovery path.
- A guest session/cookie survives browser/process kill and Master restart, rejoins without
  name conflict, and is revoked only by stop/rotation/revoke. Offline guests never inflate skip
  quorum; disconnect during an open vote re-evaluates outcome correctly.
- Mobile QR codes scan easily; Runtime lives in Settings; Back closes Now Playing on Master and
  Guest without leaving; volume drag is live; toasts are top/compact; Settings accordions and
  collapsible lyrics work; GitHub link and dev branch display are visible; audio focus and
  network changes behave without crashes/session loss; Android backups contain no sensitive
  server state.
- Automated checks and targeted tests pass via sequential `just` recipes; docs and spec index
  are updated; no secrets, local paths or `docs/website/` changes are introduced.

## Out of Scope

- Apple/macOS/iOS builds and update channels.
- Background/silent Android APK installation (system confirmation remains mandatory).
- Copying SAF audio into app storage, cloud sync of collections, or exposing local libraries to
  guests.
- New notification channels for party events, push notifications or server-side telemetry.
- Replacing the Rust audio engine or adding a media player service outside the existing
  foreground service/Media3 session.
- Full redesign of the Guest UI/TV layout (tracked by 024) beyond the Now Playing back/lyrics/
  notification polish required here.
