# Implementation Plan: Mobile Sessions, Media Notifications and UX Polish

**Branch**: `feature/019-roadmap` (020 slice) | **Date**: 2026-12-29 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Master frontend: `apps/master/src/routes/+page.svelte`,
  `apps/master/src/lib/api.ts`, `apps/master/src/lib/toast.svelte.ts`,
  `apps/master/src/lib/components/{Toasts.svelte,VolumeControl.svelte,InviteCard.svelte,UpdateBanner.svelte}`.
- Master Rust/Tauri: `apps/master/src-tauri/src/{lib.rs,update.rs,android_media.rs,android_update.rs,media_controls.rs,collection.rs}`,
  new Android bridge modules (`android_saf.rs`, `android_network.rs`), `build.rs`,
  `apps/master/src-tauri/gen/android/app/src/main/java/app/partyplayer/master/{MainActivity.kt,MediaPlugin.kt,MediaPlaybackService.kt,UpdatePlugin.kt}`,
  new `SafPlugin.kt`/`NetworkPlugin.kt`, `AndroidManifest.xml`, backup XML, and
  `apps/master/src-tauri/gen/android/app/build.gradle.kts`.
- Party/guest/server: `crates/party-core/src/{vote.rs,party.rs,notifications.rs,events.rs}`,
  `crates/party-node/src/service.rs`,
  `crates/party-server/src/{session.rs,http.rs,actions.rs,state.rs,lib.rs,guest/index.html}`.
- Docs: `docs/developer/{updates.md,architecture.md,versions.md,testing.md}`, `docs/users/*`
  where user-visible behavior changes; never `docs/website/`.
- Constraints: stable dependencies only (Media3 exact stable pin documented in
  `docs/developer/versions.md`); no secrets/host paths in tracked files or guest payloads;
  Master remains single authority; user strings English/i18n-ready; Wave 1 agents do not run
  `cargo`/`pnpm`/builds/tests — the lead validator runs sequential `just` recipes with `flock`
  and `nice -n 19`.

## Design

### 1. Unified update lifecycle

- Add a Rust-owned persisted update state (`update-state.json` in the app data directory) with
  schema version, `pending_target`, `last_notified_version`, `dismissed_tag` and last check
  metadata. Load defensively (missing/corrupt => default), write atomically (temp + rename).
- Extend `update.rs` commands/DTOs additively without renaming existing fields:
  `mark_update_install_started(version)` before desktop `download_and_install`/restart and
  before opening the Android system installer; `take_update_installed_notification()` returns a
  target version once when current semver ≥ pending target and it differs from
  `last_notified_version`, then clears pending and records notified; `set_update_banner_dismissed(tag)`
  and `get_update_state()` (or an additive field on status) keep dismissal authoritative.
- Frontend `api.ts` types extend additively. On bootstrap call `getAppInfo`/`getUpdateState`/
  `takeUpdateInstalledNotification`, run `loadUpdateLocalState` reconciliation against
  `current_version`, and run `checkForUpdates(false)` once per launch regardless of cache age
  (cached status only renders before the response). Manual checks keep toasts; automatic
  failures stay silent. Reconcile stale status using semver comparison, clearing
  `update_available`, banner visibility and stale latest/download metadata when the installed
  version is already ≥ stored target/tag. Show the one-time “Updated to vX” top toast only
  after a real version change; mark install started before invoking install/restart/installer.
- Keep `UpdateBanner` dismiss controls, trusted URL validation, desktop signed updater and
  Android SHA-256 checks unchanged. Update `docs/developer/updates.md` and `docs/users/updates.md`
  for startup checks, persistent state, installed notification and stale-banner removal.

### 2. Android Media3, MPRIS, audio focus and network changes

- **Android Media3**: add stable `androidx.media3:media3-session` + `media3-common`
  dependencies (verify latest stable at implementation and record in `versions.md`; no alpha/
  beta/RC). Keep `MediaPlaybackService` as the foreground service and `MediaEventBridge` as the
  Tauri channel, but replace `android.media.session.MediaSession`/`Notification.MediaStyle` with
  a Media3 `MediaSession` backed by a small read-only `Player` adapter (e.g. `SimpleBasePlayer`)
  whose state comes from `updateState` and whose command handling emits `MediaEventBridge`
  actions. Use `MediaStyleNotificationHelper.MediaStyle(session)` (or a custom
  `MediaNotification.Provider` if needed for custom actions/layout) with one notification ID and
  low-importance channel.
- Extend `AndroidMediaState` JSON with `positionMs`, `durationMs`, `skipVoteOpen`,
  `hostVoted` (and `canNext`); pass playback anchor/duration from `playback_status` and skip
  view from `current_party_snapshot`. Kotlin actions: play/pause toggle, `next` (vote skip),
  `skipVote` (Yes), `skipVoteKeep` (No), stop. Restrict custom actions to when open/not voted;
  keep compact view to play/pause + Next (+ highest-priority contextual action if room).
  Media3 session callbacks + media-button/AVRCP events use the same action mapping. Ensure
  Bluetooth/lockscreen metadata/state stays current; `setOnlyAlertOnce(true)`; no sound/vibration.
- **Throttling**: in Kotlin coalesce progress-only updates to ≤1 Hz with a Handler/coroutine
  timer based on `lastPositionUpdateElapsed`; post immediately on metadata/state/artwork/skip
  action changes; cancel timer on pause/stop/destroy. Rust `sync_playback` keeps exact-state
  dedupe and never blocks the monitor loop on the bridge.
- **MPRIS**: change `media_controls.rs` `MediaControlEvent::Next` to call the vote-skip action
  (`request_skip_vote` semantics, same helper as Master Skip vote button) instead of
  `host_skip_action`; keep explicit moderation UI force-skip separate. Add a shared helper in
  `lib.rs` for host vote-skip usable by UI, MPRIS and Android action handler; update error
  logging to ignore closed/already-voted idempotently.
- **Audio focus**: in `MediaPlaybackService`, track `interruptedByFocus`/`duckedByFocus`.
  `AUDIOFOCUS_LOSS` pauses and abandons; `LOSS_TRANSIENT` pauses via action with a transient
  reason while keeping intent and requesting/retaining focus; `GAIN` resumes only if
  transiently interrupted and playback is still expected; `CAN_DUCK` emits a duck/unduck
  action (Rust temporarily scales output gain without mutating user volume) or pauses when
  ducking unsupported; register `BroadcastReceiver` for `ACTION_AUDIO_BECOMING_NOISY` (pause,
  no auto-resume) and unregister in `onDestroy`. Update `MediaPlugin`/`android_media.rs` action
  payloads/state.
- **Network changes**: add `NetworkPlugin.kt` (or MainActivity hook) using
  `ConnectivityManager.registerDefaultNetworkCallback` to emit debounced (~1.5 s), deduplicated
  network-availability/transport events to a new `android_network.rs` module. Rust calls a
  single-flight/debounced runtime reconcile: update cached LAN address/invite view, restart mDNS
  advertising (`GuestServerHandle` helper) and tunnel generation if active, publish
  `party://runtime`/`party://invite`, keep guest server/playback/sessions running. Network loss
  sets tunnel/remote state to unavailable without throwing away local server state; restore
  re-establishes remote access. No runtime toast storms; only concise user-visible changes.

### 3. Android SAF collection without copy

- Add `android_saf.rs` + `SafPlugin.kt` mobile plugin. Kotlin `pickTree` launches
  `ACTION_OPEN_DOCUMENT_TREE` with read/persistable flags (Activity result through Tauri
  plugin/activity launcher), calls `takePersistableUriPermission(uri, FLAG_GRANT_READ_URI_PERMISSION)`,
  returns tree URI + display name. Persist in `collection.json` v2 with a
  `location_kind: "path" | "tree"` field and host-only `tree_uri`; migrate v1 path records.
- Kotlin `scanTree` performs iterative directory traversal: query children with
  `DocumentsContract.buildChildDocumentsUriUsingTree` and a projection for document_id,
  display_name, mime_type, size, last_modified; push subdirectories into a bounded queue,
  track visited document IDs, skip cycles/virtual/non-audio/oversized entries, return batches
  (e.g. ≤256 records) to Rust/low priority worker. Rust `CollectionManager` supports tree
  folders: stable `source_id = hash("folder-tree", tree_uri + "\0" + document_id)`, stores
  display metadata without exposing URI/document ID anywhere outside host IPC, incremental
  rescan by size/mtime, removes missing documents, preserves analysis cache on transient errors.
- Reading: `openDocumentFd(tree_uri, document_id)` calls
  `ContentResolver.openFileDescriptor(uri, "r")`, validates the document belongs to the tree,
  detaches the fd and returns it to Rust in-process. Rust wraps it as an owned `File`/seekable
  input for tag probing, duration/waveform/analysis and playback (or extends the existing
  stream/File input path in `party-audio`/`party-media` as needed); reopen per job and close
  via RAII. Non-seekable/unsupported providers return a clear unavailable error; never copy.
- Revoked/missing permission: on startup and scan/open, detect lost persisted permission or
  `SecurityException`/provider errors; mark folder/tracks `available=false`, emit one concise
  host notice with recovery guidance, expose re-authorize (pick tree again) and remove
  actions; keep the index/analysis. `remove_collection_folder` releases persisted URI permission
  for tree folders and removes index/sidecars. `pick_collection_folders` on Android invokes SAF
  and returns the updated snapshot; desktop path picker is unchanged. Update Sounds UI labels to
  display folder display name and unavailable/revoked state.

### 4. Persistent sessions, cookies and skip-vote quorum

- **Cookie**: add `SESSION_COOKIE_MAX_AGE_SECS` (30 days) to `session.rs` and include
  `Max-Age=...` in `session_cookie_value`. On `POST /api/session`, when an existing valid cookie
  is presented, reissue `Set-Cookie` with refreshed Max-Age and keep the session mapping
  (do not create a new session). Keep `HttpOnly; SameSite=Strict; Path=/`; no `Secure` on plain
  HTTP. In Android `MainActivity`/helper call `CookieManager.getInstance().setAcceptCookie(true)`
  and `.flush()` on pause/stop and after cookie-affecting events; rely on persistent cookie in
  browsers. Extend tests for header and exchange.
- **Session survival/name conflict**: audit `handle_join`/`session.rs`: existing session mapping
  to a still-present pending/approved/offline-grace participant returns the idempotent
  `joined` ack without display-name uniqueness check; only clear mapping when the participant no
  longer exists. Ensure `/api/me` recovery works after reload/process kill. Return a structured
  name-conflict error (preserve human text for compatibility; guest client recognizes it) only
  for a different identity; guest client retries `/api/me`/identity restore before showing the
  concise “name already in use” message and never resets a valid session on that error. Add
  tests for returning guest, offline grace removal + rejoin, genuine duplicate, and Master
  restart/transient preservation. Revocation stays limited to deliberate stop, invite rotation,
  explicit revoke (and capacity/new-party reset); verify existing session tests and add explicit
  negative assertions for transient restart/network/offline grace.
- **Skip quorum**: add reachability tracking to `PartyService` (e.g.
  `set_reachable_participants`/`mark_participant_reachable` called by `party-server` connection
  lifecycle and with host always reachable) or pass the online approved set into
  `open_skip_motion_for`/`request_skip_vote`. Filtered eligible set = host + approved guests
  whose session has a live heartbeat-verified WS; requester must be eligible. Extend
  `SkipMotion` with `remove_eligible_voter(voter)` that drops only unvoted voters, recomputes
  outcome immediately, and returns transition; `PartyService` publishes passed/rejected event
  once, keeps cast ballots, and rejects later votes from removed voters. Hook server presence
  transitions (WS close/stale heartbeat/leave/kick/offline-grace removal) into the service so
  disconnect during an open motion re-evaluates immediately. Update snapshot counts; guest UI
  shows ineligible state/reason concisely; Master skip status counts update live. Keep existing
  strict-majority tests plus new offline/disconnect/host-only/reconnect cases.
- **Notification policy**: add a small pure policy helper in `party-core::notifications`
  (e.g. `draft_from_domain_event` remains unchanged for history; add `is_toast_worthy` or
  `toast_eligible`) or narrow Master toast emission so routine approval/offline/quit/likes and
  own-action echoes do not toast while history/preferences remain. Update tests and wording for
  concise titles/details. Guest skip notice stays one-shot per motion; no duplicate banners on
  reconnect.

### 5. Master UI and mobile polish

- **QR sizing**: update `InviteCard.svelte` and `+page.svelte` TV links: on mobile center and
  cap invite QR to ~`min(68vw, 280px)`; TV QR rows stack/wrap with QR ~160–220 px
  (`w-40`/`w-48` responsive) and copy buttons remain visible; keep desktop sidebar compact;
  prevent horizontal overflow at 320–360 px. Ensure QR `@html` SVG scales (`w-full h-auto`).
- **Runtime in Settings**: extract the existing Share runtime panel into a Settings section
  (or shared snippet rendered in Settings), move preferred-port warning/reset there, remove the
  mobile Share “Runtime” tab (`SHARE_TABS` becomes Invite/TV) and the desktop Share runtime
  block. Keep start/restart/stop confirmation dialogs and runtime events; update user docs/copy.
  Share may show a concise read-only port-fallback warning linking to Settings if needed.
- **Back closes Now Playing**: add a small history-sentinel helper for Master (`expandedOpen`)
  and guest (`index.html` player sheet): on open `history.pushState({ ppOverlay: 'now-playing' }, '', location.href)`
  and track an actual pushed flag; `popstate` closes the sheet without calling `history.back()`;
  UI/backdrop/Escape/touch close calls `history.back()` when our sentinel is on top (or
  `replaceState`/skip when not), avoiding ghost entries and preventing duplicate pushes. Verify
  WryActivity back uses `canGoBack()` -> `goBack()`, which triggers `popstate`; desktop Escape
  keeps existing behavior. Apply the same pattern to the guest sheet; preserve focus/restore
  behavior.
- **Live volume drag**: in `+page.svelte` replace the 160 ms debounce with a leading/throttled
  commit loop (e.g. 40 ms) driven by `oninput`, coalescing to the latest value; ignore backend
  responses while `volumeDirty`/newer seq; commit exact value on `onchange`/pointerup; keep mute
  immediate. `VolumeControl.svelte` remains controlled; no toast on normal volume changes.
- **Minimal top toasts**: restyle `Toasts.svelte` fixed top-center with `env(safe-area-inset-top)`,
  compact card, single-line title/detail truncation, smaller icon, max ~2 visible on mobile
  (3 desktop), 4 s auto-dismiss, subtle shadow; update `toast.svelte.ts` defaults/concise
  cleanup and avoid duplicate titles. Review `+page.svelte` toast call sites and notification
  emission per policy; keep `aria-live`, error `role=alert`, dismiss button. Apply concise styling
  to guest top notice/banners where relevant without changing behavior.
- **Settings accordions**: replace `<details open={isDesktop}>` with explicit Svelte state
  (`audioOpen`, `auditOpen`, `runtimeOpen`, etc.) initialized once from viewport, `bind:open`,
  `aria-expanded`/`aria-controls` if needed, chevron bound to state; ensure summary remains
  clickable/keyboard accessible and state survives unrelated updates/tab switches. Reuse for
  any new collapsible Settings section.
- **Lyrics**: add `lyricsExpanded` state for Master expanded Now Playing and guest sheet; render
  an accessible header toggle (button with `aria-expanded`/`aria-controls`/chevron); default
  collapsed on mobile; call `ensureLyrics()` only when expanded (or keep cached data), pause
  auto-follow when collapsed, keep line seek/sync/versioned footer. Remove the mobile
  `scrollToLyrics` button in the expanded sheet; keep the dock captions affordance
  (`openExpandedLyrics`) and make it open Now Playing with lyrics expanded reliably. Guest:
  wrap `#sheet-lyrics` body in a toggleable region, collapse default on narrow screens, keep
  hidden when no current track/status appropriately.
- **GitHub link/dev branch**: in Settings App info section add a clear GitHub link with icon/
  external open handling (existing `<a>` with `target=_blank rel=noopener` plus safe URL, or
  Tauri opener where configured). Add `branch`/`commit`/`is_dev` optional fields to
  `AppInfoDto`/`AppInfo`; extend `build.rs` to capture `git rev-parse --abbrev-ref HEAD` and
  short commit (dirty optional) at compile time via `cargo:rustc-env`, falling back silently if
  Git is unavailable; expose only in debug/dev builds and display sanitized label
  `dev · <branch>` in App info. Update `docs/developer/build.md`/`versions.md` if needed.

### 6. Android backup exclusion

- Set `android:allowBackup="false"` on `<application>` in
  `gen/android/app/src/main/AndroidManifest.xml`; add
  `res/xml/data_extraction_rules.xml` (API 31+) and `res/xml/backup_rules.xml` (legacy)
  with explicit full exclusions (root/domain `.` plus named sensitive files) so re-enabling
  backup later cannot leak `guest-server-state.json`, `collection.json`, `history.json`,
  `likes.json`, `notifications.json`, `settings.json`, `update-state.json` or cache. Verify no
  other manifest/manifest merge re-enables backup; document backup behavior if relevant.

## Validation Strategy

- Subagents edit only their assigned, disjoint files and do not run builds/tests. The lead
  validator runs sequentially with the roadmap lock:
  `nice -n 19 env CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0 RUST_TEST_THREADS=2 just check-rust`,
  then `just test-rust`, `just check-js`, `just build-web`, `just check-docs`; full
  `just check-all` / `just test-all` at wave gates. Android Gradle/Kotlin compilation is
  verified through the repository's existing just/build recipe on a machine with the Android
  toolchain, including a manifest/XML check for backup settings and stable Media3 pin.
- Tests to add/update:
  - Rust `update.rs`: semver reconcile, stale state clearing, pending/install notification
    once, corrupt state, dismissed tag persistence.
  - Rust `session.rs`/`http.rs`/server tests: cookie `Max-Age`, refresh on re-exchange,
    idempotent returning join, name conflict vs restore, offline grace rejoin, revocation only
    stop/rotation/revoke.
  - Rust `party-core`/`party-node`/server tests: online-only eligible set, host-only motion,
    offline exclusion at open, disconnect/leave/kick mid-vote recompute and single event,
    cast ballots preserved, ineligible reconnect/vote rejection.
  - Rust `notifications.rs`: toast policy matrix/concise drafts/coalescing.
  - Rust `get_app_info`/build info sanitization; media action mapping/MPRIS Next helper tests
    where pure; network reconcile debounce/generation tests where pure; collection SAF locator/
    scan logic helpers tests (Kotlin JVM if harness supports, otherwise Rust metadata/URI
    abstraction + Android manual verification).
  - Frontend checks (`just check-js`): Svelte a11y/type checks; manual viewport checks for QR,
    toasts, accordions, lyrics, Back sentinel, volume drag, Settings GitHub/branch.
- Manual Android/TV validation checklist (documented in tasks): SAF picker + reboot + revoked
  permission + no-copy playback/analysis, Media3 notification/lockscreen/headset/Bluetooth/
  focus/noisy/duck, network change airplane mode/Wi-Fi↔mobile, Android back sheet Master and
  Guest, backup inspection (`bmgr`/manifest/aapt), update flow from previous release.
- Documentation and spec index updates; `just check-docs`; no changes under `docs/website/`.

## Risks and Edge Cases

- Media3/Android Gradle compatibility with compileSdk 37 and current Tauri plugin APIs; keep the
  Player adapter minimal and isolate Media3 imports; pin a stable version and verify Kotlin
  compilation in the validator phase.
- SAF providers vary (local storage, SD card, cloud): non-seekable descriptors and slow cursors
  must degrade cleanly without copying; never enumerate recursively unbounded.
- Name-conflict rules must not permit identity takeover by display name; enforce session-cookie
  mapping as the only reclaim key.
- Skip-vote dynamic removal must avoid double events/reopen and preserve strict-majority math;
  watch concurrent presence updates and existing audit/history invariants.
- History sentinel can conflict with other modals or desktop Escape; keep a single scoped
  sentinel per sheet and clean it on every close path.
- Update notification must not fire after cancelled APK install or on downgrade; compare semver
  and target version carefully.
- Audio focus transient resume must not fight the Master controller if the track changed or the
  user paused; verify Rust state before emitting resume and dedupe pause events.
