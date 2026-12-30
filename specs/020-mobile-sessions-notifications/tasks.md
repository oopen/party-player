# Tasks: Mobile Sessions, Media Notifications and UX Polish

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (SAF streaming audio analysis and manual device audit pending)

## Contracts, dependencies and documentation baseline

- [x] T001 Freeze additive contracts before wave-1 edits: update-state file/commands,
  `AndroidMediaState` fields/actions, SAF plugin method/locator fields, `AppInfoDto` branch
  fields and notification-policy helper; update `apps/master/src/lib/api.ts` types and document
  them in this spec/plan. (FR-002, FR-004, FR-005, FR-009, FR-023, FR-027)
- [x] T002 Verify and pin a stable Media3 version (`media3-session`/`media3-common`) in
  `gen/android/app/build.gradle.kts` and `docs/developer/versions.md`; confirm no alpha/beta/RC
  and record Gradle resolution constraints. (FR-004, FR-027)
- [x] T003 Add/extend pure Rust domain helpers and tests for notification toast eligibility and
  concise drafts in `crates/party-core/src/notifications.rs` without changing existing history
  categories or preference defaults. (FR-020, FR-027)

## Update lifecycle (desktop + Android)

- [x] T004 Implement Rust-owned versioned `update-state.json` persistence (atomic write,
  corrupt-file tolerance) and state reconciliation in `apps/master/src-tauri/src/update.rs`.
  (FR-001, FR-002)
- [x] T005 Add Tauri commands for `mark_update_install_started`,
  `take_update_installed_notification`, `set_update_banner_dismissed`/`get_update_state` (or
  equivalent additive status fields) and register them in `apps/master/src-tauri/src/lib.rs`;
  mirror types/calls in `apps/master/src/lib/api.ts`. (FR-002, FR-003)
- [x] T006 Update Master update lifecycle in `apps/master/src/routes/+page.svelte`:
  startup auto-check on every launch, semver reconciliation against `current_version`, stale
  banner suppression, persistent dismissal, one-time “Updated to vX” top toast, pending marker
  before install/restart, silent automatic errors and manual feedback. (FR-001, FR-002, FR-003)
- [x] T007 Wire pending install marker before desktop restart (`install_self_update`) and
  Android installer launch (`download_and_install_android_update`/`UpdatePlugin.kt`), and ensure
  cancelled/failed installs never notify or hide a still-valid update. (FR-003)
- [x] T008 Update `apps/master/src/lib/components/UpdateBanner.svelte` copy/visibility so an
  installed or reconciled version cannot render a stale banner; add Rust tests for semver
  reconciliation, pending notification once and corrupt state. (FR-002, FR-003, FR-027)

## Android Media3, playback controls, audio focus, network

- [x] T009 Replace framework `android.media.session.MediaSession`/`Notification.MediaStyle`
  in `MediaPlaybackService.kt` with a Media3 `MediaSession` + stable Player adapter and
  `MediaStyleNotificationHelper.MediaStyle`/custom provider; retain one foreground notification,
  channel and `setOnlyAlertOnce(true)`. (FR-004, FR-007)
- [x] T010 Extend `apps/master/src-tauri/src/android_media.rs` and `MediaPlugin.kt` payloads
  with `positionMs`, `durationMs`, skip-vote state and new actions (`skipVote`, `skipVoteKeep`,
  duck/unduck); wire playback anchor/duration and current skip snapshot in `lib.rs`. (FR-004,
  FR-005, FR-024)
- [x] T011 Implement notification/session layout and actions: play/pause toggle, Next → vote
  skip, contextual Skip/Keep when motion open and host not voted, Stop; compact view priorities;
  metadata/artwork/progress updates; hide/disable inapplicable actions. (FR-004, FR-005, FR-006)
- [x] T012 Wire Media3 session callbacks, media-button receiver and Bluetooth/AVRCP/headset
  events to the same action mapping in `MediaPlaybackService.kt`; release session/receiver on
  stop/destroy and keep metadata/progress synced. (FR-005, FR-006)
- [x] T013 Implement notification/position throttling (progress-only ≤1 Hz, immediate
  state/metadata/action changes, timer cancellation, no re-alert/sound/vibration) in
  `MediaPlaybackService.kt` and keep Rust sync non-blocking/deduped in `android_media.rs`.
  (FR-007)
- [x] T014 Replace direct `host_skip_action` on desktop `MediaControlEvent::Next` in
  `apps/master/src-tauri/src/media_controls.rs` with the shared host vote-skip action; add
  shared helper in `lib.rs` used by Master UI/MPRIS/Android and update pure mapping tests.
  (FR-008)
- [x] T015 Implement Android audio-focus state machine in `MediaPlaybackService.kt`/
  `android_media.rs`: permanent loss, transient loss/gain auto-resume, duck/unduck without
  mutating saved volume, becoming-noisy receiver pause, deduped actions and notification state.
  (FR-024)
- [x] T016 Add Android `NetworkPlugin.kt`/`MainActivity` default-network callback, debounced
  event bridge and `apps/master/src-tauri/src/android_network.rs`; add runtime reconcile in
  `lib.rs` (LAN invite/QR refresh, mDNS re-advertise, tunnel restart by generation, runtime/invite
  events, no server/playback/session stop, no toast storms). (FR-025)
- [x] T017 Add tests for pure media action mapping, skip-vote action state and network
  reconcile/debounce/generation helpers; document manual Android focus/Bluetooth/network checks
  in `docs/developer/testing.md`. (FR-027)

## Android SAF collection

- [x] T018 Add `SafPlugin.kt` and `apps/master/src-tauri/src/android_saf.rs` exposing SAF tree
  picker with read+persistable flags, `takePersistableUriPermission`, persisted tree listing,
  batched `scanTree` via `DocumentsContract` cursor projections, `openDocumentFd` and
  `releaseTree`; register the plugin in `lib.rs`. (FR-009, FR-010, FR-011)
- [x] T019 Extend `collection.rs` index to v2 with path/tree location records, migration from
  v1, host-only tree URI/document metadata, stable tree-based `source_id`, incremental rescan by
  size/mtime and missing-document cleanup; keep paths/URIs out of guest payloads. (FR-009,
  FR-010)
- [x] T020 Implement iterative bounded SAF scanning with visited-ID/depth/entry guards,
  batching, non-audio/virtual skipping and error collection; wire Android
  `pick_collection_folders` to SAF and keep desktop native folder picker unchanged. (FR-010)
- [ ] T021 Implement direct fd-backed reading for tags, probe/waveform/analysis and playback
  (owned `File`/seekable stream path, reopen/close per job, no copy); handle unsupported/
  non-seekable providers with clear errors. (FR-011)
- [x] T022 Implement revoked/lost URI permission and provider-error handling at startup, scan
  and read: mark folder/tracks unavailable, keep metadata/analysis, one concise host notice,
  re-authorize/remove actions; release permission on folder removal. (FR-011)
- [x] T023 Update Sounds/collection UI in `apps/master/src/routes/+page.svelte` for SAF folder
  display names, unavailable/revoked state and re-authorize/remove actions; add Rust/Kotlin
  tests for SAF locator/scan helpers where testable. (FR-009, FR-011, FR-027)

## Guest sessions, cookies and skip-vote quorum

- [x] T024 Add `SESSION_COOKIE_MAX_AGE_SECS` and `Max-Age` to `session_cookie_value`; refresh
  cookie on valid `/api/session` re-exchange while preserving existing session mapping; keep
  `HttpOnly; SameSite=Strict; Path=/` and no `Secure` on plain LAN HTTP. (FR-012)
- [x] T025 Add Android WebView cookie setup/flush (`CookieManager.setAcceptCookie(true)` and
  `flush()` on pause/stop/cookie changes) in `MainActivity.kt`/cookie helper; update guest client
  handling so session loss is never inferred from reload/offline/name errors. (FR-012, FR-013)
- [x] T026 Audit/fix `handle_join` and guest HTTP/WS identity flow in
  `crates/party-server/src/{actions.rs,http.rs,session.rs}` and guest `index.html`: idempotent
  restore for pending/approved/offline-grace participants, no self name conflict, stable error
  for genuine duplicate names, session preserved; add tests for process-kill/reload, grace
  rejoin, duplicate names and Master restart. (FR-013)
- [x] T027 Enforce revocation scope and add explicit tests that transient Master
  shutdown/restart, network changes and offline grace preserve sessions/cookies while deliberate
  stop, invite rotation and revoke-all invalidate them with terminal closes/401. (FR-014)
- [x] T028 Add reachability tracking and online-only eligible-voter selection to
  `crates/party-node/src/service.rs`/`crates/party-core/src/vote.rs`, with host always reachable
  and party-server presence hooks updating reachability. (FR-015)
- [x] T029 Implement mid-motion voter removal/re-evaluation (`SkipMotion` remove unvoted voter,
  preserve cast ballots, single outcome event, reject later votes) and hook WS close/stale
  heartbeat/leave/kick/offline-grace removal in `party-server`; wire requester eligibility and
  host-only behavior. (FR-015)
- [x] T030 Update guest/Master skip-vote UI and counts for live eligible set/ineligible reasons
  in `crates/party-server/src/guest/index.html` and `apps/master/src/routes/+page.svelte`; add
  party-core/node/server tests for offline exclusion, disconnect during vote, reconnect
  ineligibility and single pass/reject event. (FR-015, FR-027)

## Master UI polish

- [x] T031 Enlarge responsive invite/TV QR codes in `InviteCard.svelte` and `+page.svelte`:
  mobile-centered invite QR (~`min(68vw,280px)`), TV rows stacked with 160–220 px QR, crisp
  scaling, copy/share controls visible, no 320–360 px overflow. (FR-016)
- [x] T032 Move Runtime panel/status/actions/port warning/reset from Share into Settings in
  `+page.svelte`; remove mobile Share Runtime tab and desktop Share runtime block; update
  Share tabs/empty states and confirmation flows; update related docs/copy. (FR-017)
- [x] T033 Add shared history-sentinel behavior for Master `expandedOpen` and guest player sheet
  in `+page.svelte` and `crates/party-server/src/guest/index.html`: push on open, `popstate`
  closes only sheet, all close paths consume/normalize sentinel, focus/scroll restored; verify
  Android Wry back integration. (FR-018)
- [x] T034 Implement live throttled volume drag in `+page.svelte` (leading/coalesced commits
  during `input`, stale-response guard, final exact commit on change/release, immediate mute, no
  volume toast); keep `VolumeControl.svelte` controlled. (FR-019)
- [x] T035 Restyle `Toasts.svelte` to top-center compact minimal cards under safe area and
  tighten `toast.svelte.ts` (stack/duration/concise cleanup); review toast call sites in
  `+page.svelte` and server pages to apply the FR-020 policy: remove noisy/echo/duplicate
  toasts, keep actionable/exceptional notices, keep history/preferences behavior. (FR-020)
- [x] T036 Fix Settings accordions in `+page.svelte` with explicit `$state` + `bind:open`,
  stable chevron/aria-expanded, click/touch/keyboard toggle, no forced reset on unrelated
  updates/resize; reuse for Runtime/other new accordions. (FR-021)
- [x] T037 Make lyrics collapsible in Master expanded Now Playing and guest sheet
  (`+page.svelte`/`index.html`): accessible toggle/header, collapsed default mobile, lazy fetch
  on expand, auto-follow only while expanded, keep sync/seek/footer, remove redundant mobile
  expanded-sheet Lyrics jump button and make remaining captions/dock affordance reliable.
  (FR-022)
- [x] T038 Add explicit GitHub repository link in Settings App info (safe external opening);
  extend `build.rs`/`get_app_info`/`AppInfo`/Settings with optional build branch/short commit/
  dev marker, sanitized and shown only for dev/non-release builds; add tests/docs for label
  handling. (FR-023)

## Android privacy and final convergence

- [x] T039 Set `android:allowBackup="false"` and add `data_extraction_rules.xml`/
  `backup_rules.xml` excluding sensitive server/local state in `gen/android/app/src/main/`;
  verify merged manifest/backup behavior and document in `docs/developer/architecture.md` or
  user install docs. (FR-026)
- [ ] T040 Update developer/user documentation for changed behavior (update lifecycle,
  Media3/MPRIS/audio focus/network, SAF no-copy collection, persistent sessions/revocation, skip
  quorum, notification policy, backup exclusion, UI changes); update `docs/README.md` if needed;
  run `just check-docs` via validator. (FR-027)
- [x] T041 Lead validator runs sequential niced checks/tests with the roadmap lock:
  `just check-rust`, `just test-rust`, `just check-js`, `just build-web`, `just check-docs`,
  then Android Gradle/Kotlin build/compile check for Media3/SAF/network plugins and manifest/XML
  backup verification; fix regressions and record results. (FR-027)
- [ ] T042 Manual device validation checklist: update from previous release (desktop restart +
  Android installer), Media3 lockscreen/headset/Bluetooth/progress/throttle, audio focus/noisy/
  duck, network airplane/Wi-Fi↔mobile, SAF add/reboot/revoked permission/no-copy playback,
  session survives browser/process kill/name conflict, skip vote with offline/disconnecting
  guests, Back closes sheet Master/Guest, mobile QR/volume/toasts/accordions/lyrics/Settings
  link/branch, backup inspection. (all FRs)
- [x] T043 Update spec status/convergence notes and task checkboxes after implementation;
  verify no `docs/website/` changes, no secrets/local paths and no unrequested commits/tags/
  branch operations. (FR-027)

## Validation ownership

Subagents implement disjoint file groups and do not run builds, tests, clippy, cargo, pnpm or
raw scripts. T041/T042 are performed by the lead validator sequentially with `flock`, `nice -n
19`, bounded jobs and RAM as required by the roadmap.

## Convergence notes

Convergence notes: SAF tree scanning/metadata/playback, persistent cookie/session, online-only skip quorum, Media3/Mpris controls, update lifecycle, mobile UI fixes and backup exclusion are implemented. Streaming audio analysis/waveform for SAF documents and manual phone/TV validation remain open; update lifecycle docs may need a final user-facing pass.
