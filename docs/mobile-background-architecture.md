# Mobile Background Architecture — Android Master in the Foreground, with Desktop Parity

**Status**: Proposed · **Date**: 2026-12-25 · **Branch**: `feature/resolver-architecture`

References: [Constitution](../.specify/memory/constitution.md) · [Architecture](architecture.md) ·
[ADR 0001](adr/0001-foundation-decisions.md) · [M0 gates](m0-gates.md) ·
[001-core-fair-queue](../specs/001-core-fair-queue/spec.md) ·
[002-toolchain-manager](../specs/002-toolchain-manager/spec.md)

Owner direction recorded on 2026-12-25 (this document proposes the design; it does not amend
shared docs):

- **No Resolver companion in the MVP.** The phone Master is standalone and resolves media through
  API providers directly (host-configured Invidious and SoundCloud official APIs; no downloaded
  executables on the phone).
- **Targets: desktop + Android.** iOS is deferred.
- **Robust background operation on Android is an MVP requirement**, not a later hardening task.
- **Strict feature parity between mobile and desktop Masters.** Android background mode is not a
  reduced-feature mode ([§2](#2-parity-contract-desktop--android)).

## 1. Scope and principles

### 1.1 What "background" means

A party is in **background** when the host has locked the screen, switched to another app, pressed
Home, or removed the task from Recents, while the Android app process is still alive and running a
foreground service. In background the party must keep behaving exactly as it does on a desktop
Master whose window is hidden/minimised to the tray:

- guests on the LAN can still load the guest SPA, open WebSocket sessions, search, propose and
  vote;
- remote guests can still connect through the OpenTunnel relay when the Host enabled it;
- the phone still answers mDNS queries for `_partyplayer._tcp.local.`;
- playback continues under Auto-DJ with the same fades, static loudness gain and transition
  rules, through the phone's audio output (Bluetooth speaker or wired/phone speaker).

**Background is not process death.** If Android kills the process (memory pressure, OEM policy,
crash, or an explicit user stop), the party is recovered from SQLite in a **paused, consistent
state** and the Host explicitly resumes, exactly like a desktop crash ([§8](#8-failure-restart-and-recovery)).
A foreground service makes process death rare — Android documents that a service "declared to run
in the foreground ... is rarely killed" — but it does not make it impossible, so recovery is part
of the design ([Android: Services](https://developer.android.com/develop/background-work/services)).

### 1.2 Why the phone cannot carry the toolchain

Android 10 (API 29) and higher forbid `execve()` on files in the writable app home directory: apps
"should load only the binary code that's embedded within an app's APK file"
([Android 10 behavior changes](https://developer.android.com/about/versions/10/behavior-changes-10)).
The managed `yt-dlp`/Deno/FFmpeg toolchain therefore stays off the phone. The phone Master's
`party-media` resolves through API providers over HTTPS in the Rust core; cache, prefetch, the
loudness/BeatGrid pipeline and Auto-DJ stay on the phone under the standalone-phone scope defined
by `003-media-resolver`/`004-playback-engine`. This document does not design a Resolver; it
designs the Android runtime that hosts the full party.

### 1.3 Non-goals

- iOS (deferred by owner direction; nothing here is claimed for iOS).
- Resolver companion or any second device requirement.
- Auto-starting a party after reboot, after a force-stop, or from `BOOT_COMPLETED`. Apps targeting
  Android 15+ cannot launch a `mediaPlayback` foreground service from a `BOOT_COMPLETED` receiver
  ([Android 15 behavior changes](https://developer.android.com/about/versions/15/behavior-changes-15#fgs-boot-completed)),
  and a party is an explicit Host action anyway.
- Keeping a party alive after the user explicitly stops it (notification End party, Task Manager
  Stop, system Force stop, or uninstall).
- A screen-on/kiosk mode on the phone (kiosk display remains a desktop feature).

## 2. Parity contract (desktop ↔ Android)

### 2.1 Contract

> **Desktop and Android Masters provide the same party behaviour in every observable dimension.**
> Background party continuation, the local guest server (HTTP + WebSocket), OpenTunnel remote
> guest access, mDNS advertisement, playback and Auto-DJ, and crash/restart recovery **must work
> on both platforms**. The only permitted differences are OS-specific implementation mechanisms
> and their user-facing presentation: desktop uses a tray icon/background window plus OS
> keep-awake; Android uses a foreground service plus its persistent notification, Android
> permission prompts and power/lock management. Android background operation must never be framed,
> documented or shipped as a reduced-feature mode.

Consequences:

- **No Android-only feature drops.** "Guest join only while the app is open", "tunnel stops when
  the screen locks", "mDNS only in foreground", "Auto-DJ disabled in background", or "no recovery
  after screen-off" are contract violations, not acceptable differences.
- **OS constraints are solved or surfaced as symmetric preflight requirements**, not silent
  degradation. A missing Android permission (`ACCESS_LOCAL_NETWORK`, `POST_NOTIFICATIONS`,
  disabled Wi-Fi) is handled like a desktop preflight failure (no LAN interface, no audio device,
  sleep not inhibited): the Host sees a concrete blocker with a fix action before the party starts.
- **Failure to meet the contract blocks release.** If an OS constraint cannot be solved within the
  MVP, the documented outcome is the gate failing and the release being blocked, or the owner
  explicitly amending the parity contract through an ADR — never a quiet Android exception
  ([§11](#11-gate-proposals)). This mirrors the constitution's rule that a failed gate activates its
  documented fallback before dependent work proceeds.
- **One core, two lifelines.** All party logic lives in the shared Rust crates (`party-core`,
  `party-node`, `party-audio`, `party-server`, `party-media`, `party-protocol`). The platform
  layer is only a *lifeline adapter*: desktop tray/keep-awake vs. Android foreground
  service/notification/permissions.

### 2.2 Capability parity matrix

| Capability | Observable contract (both platforms) | Desktop lifeline | Android lifeline | Shared code + evidence |
|---|---|---|---|---|
| Background party continuation | Party keeps running when the app is not visible; Host can return without interrupting guests or audio | Tray/background window; closing the window hides to tray; keep-awake prevents sleep during a party | Foreground service (`mediaPlayback` + `specialUse`, see [§3.4](#34-foreground-service-types-and-permissions)) + persistent notification; no dependency on the Activity being alive | `party-node`, `party-core`; G8, G10 |
| Local guest server | Guest SPA, sessions, CSP, rate limits, artwork proxy, HTTP + WebSocket usable while app is backgrounded | Embedded axum listener in the always-running Rust process | Embedded axum listener in the FGS-protected process; Wi-Fi-bound socket; local-network permission handled | `party-server`; G8 |
| OpenTunnel remote access | Opt-in HTTPS + WSS relay works while backgrounded; visible indicator; explicit consent; teardown at party end/revocation; reconnect after network blip | OpenTunnel client in the desktop Rust process | OpenTunnel client in the Android Rust process; credentials/certs in app-private storage; reconnect on network change | `party-node`, `006-opentunnel`; G9 |
| mDNS advertisement | `_partyplayer._tcp.local.` advertised while party runs; best-effort; never carries secrets | `mdns-sd` in the desktop Rust process | `mdns-sd` in the Rust process + `MulticastLock` (and local-network permission on target SDK 37) | `lan-discovery`; G8/G9 |
| Playback and Auto-DJ | Same dual-deck engine, fades, static loudness gain, transition director and `FadeOutIn` fallback; continuous through track changes while screen is locked | `party-audio` on desktop OS audio (`cpal`) | `party-audio` on Android `cpal`/AAudio; audio focus + FGS; Bluetooth A2DP routing | `party-audio`, `party-core`; G2 (desktop) + G8 (Android) |
| Guest sessions and reconnect | Existing sessions survive activity destruction; WebSocket reconnects with state snapshot; vote thresholds use the same presence rules | Session store + WS tasks in Rust process | Same process, same store; FGS keeps tasks alive while locked | `party-server`, `party-node`, `party-protocol`; G8 |
| Host controls | Pause/Resume, skip, moderation, End party, tunnel toggle available through the Host surface; End party is confirmed and audited; all go through `party-node` commands | Host UI window + tray menu (Open, Pause/Resume, End party, status) | Host UI + notification actions (Open, Pause/Resume, End party with confirmation, status) | `party-node`; G8/G9 |
| Persistence and audit | Every transition persisted in SQLite WAL; host overrides audited and attributed | SQLite in app data dir | SQLite in app-private data dir; backup exclusion for secrets | `party-core`, `party-node`; G8/G10 |
| Crash / restart recovery | Process death or crash → paused, consistent state; Host explicitly resumes; no auto-blast | App relaunch / crash recovery | FGS restart or app relaunch → `Recovering (paused)` notification, Host resumes | `party-node` recovery; G9/G10 |
| Cache / prefetch / offline | Prefetch next 2 tracks, bounded cache, LRU eviction, cache-only behaviour | Desktop cache | Phone cache (smaller budget; same policy) | `party-media`; G3/G8 |
| Security invariants | Guest listener never exposes admin/Host routes; invite tokens in fragment; `HttpOnly` revocable sessions; self-only CSP; tunnel untrusted; no secrets in logs/mDNS/notifications | Desktop server/tunnel | Same + Android component/backup/permission hardening ([§9](#9-security-of-the-exposed-android-server)) | `party-server`, `party-node`; G4/G6/G7/G9 |
| Diagnostics | Party Doctor shows party state, guest sessions, tunnel state, server/mDNS health, power state, redacted export | Desktop diagnostics | Same + FGS state, permission status, battery/thermal snapshot, lock state | `008-diagnostics-simulator`; G8/G10 |

### 2.3 Permitted OS-specific differences only

| Concern | Desktop implementation | Android implementation |
|---|---|---|
| "App is not visible" lifeline | Tray icon + hidden/background window; tray or menu Quit | Foreground service + persistent notification; swipe from Recents removes the Activity only |
| Keep-awake | Existing keep-awake during party (desktop power assertion) | Foreground service + media playback + audio focus; `WifiLock`/`MulticastLock`/optional `PARTIAL_WAKE_LOCK` ([§6](#6-locks-battery-doze-and-party-mode)) |
| Host controls outside the window | Tray menu | Notification actions |
| Permissions / preflight | Audio device, LAN interface, firewall, sleep inhibition | Notification permission, local-network permission (target 37), Wi-Fi state, battery optimisation status, audio route |
| Music output | System default audio device | Android audio framework route (Bluetooth A2DP, wired, speaker) |
| Visual chrome | Window, kiosk display (desktop only) | Touch Activity; no kiosk display (desktop-only feature, not a parity gap) |

**Desktop lifeline work required for parity**: the desktop app currently has a Host window and
keep-awake; this contract requires *close window → hide to tray, party continues*, a tray menu
(Open, Pause/Resume, End party with confirmation, status) and an explicit Quit that ends an active
party through the same command path as Android's notification End party. That is spec work for
`apps/master` and is part of this proposal, not an optional extra.

### 2.4 Parity verification

- Every release-candidate scenario that involves background behaviour is executed on **both**
  platforms with the same script and acceptance criteria (G10).
- Gate evidence records both platforms side by side; a pass on one platform with a gap on the
  other is a failed gate.
- Notification/tray actions call the same `party-node` commands and produce the same audit
  entries (`host_override` / `party_stopped` with source `desktop_tray` or `android_notification`
  for attribution).

## 3. Android execution model

### 3.1 Components and processes

```mermaid
flowchart LR
    subgraph PHONE["Android phone — one app process"]
        ACT["Tauri Activity<br/>Host UI WebView"]
        subgraph RUST["Tauri 2.13.1 Rust runtime"]
            CORE["party-node<br/>party lifecycle, SQLite WAL, recovery"]
            AUDIO["party-audio<br/>cpal/AAudio, Auto-DJ execution"]
            SERVER["party-server<br/>axum HTTP + WS, sessions, CSP"]
            MEDIA["party-media<br/>API providers, cache, prefetch"]
            MDNS["mDNS responder<br/>_partyplayer._tcp.local."]
            TUN["OpenTunnel client<br/>outbound TLS"]
            CORE --> AUDIO
            CORE --> SERVER
            CORE --> MEDIA
            CORE --> MDNS
            CORE --> TUN
        end
        subgraph KOTLIN["Tauri Android plugin (Kotlin)"]
            FGS["PartyForegroundService<br/>mediaPlayback + specialUse"]
            NOTIF["Persistent notification<br/>+ actions"]
            FOCUS["Audio focus bridge<br/>AudioManager"]
            LOCKS["WifiLock, MulticastLock,<br/>optional PARTIAL_WAKE_LOCK"]
        end
        ACT <-->|"Tauri IPC (Host only)"| CORE
        CORE <-->|"JNI"| FGS
        FGS --> NOTIF
        FGS --> FOCUS
        FGS --> LOCKS
    end
    GUESTS["LAN guests<br/>mobile browsers"] -->|"HTTP + WS"| SERVER
    RGUESTS["Remote guests"] --> RELAY["OpenTunnel relay"] --> TUN
    MDNS -.->|"mDNS"| LAN["LAN peers"]
    AUDIO -->|"AAudio output"| SPEAKER["Bluetooth A2DP speaker / audio device"]
    MEDIA -->|"HTTPS API calls"| PROVIDERS["API providers<br/>Invidious / SoundCloud"]
```

- **Single process.** The Tauri application process hosts the WebView Activity, the Rust core
  (Tauri's runtime, our Tokio runtime for server/network tasks, audio threads, SQLite) and the
  Kotlin foreground service. Services run in the app's process and on its main thread by default,
  so the Kotlin service does no blocking work; all party logic and I/O stay in Rust on background
  threads ([Android: Services](https://developer.android.com/develop/background-work/services)).
- **Kotlin service = lifeline + system bridge, not a second authority.** It owns only Android
  system objects (`Service`, notification, `AudioManager` focus request, `WifiLock`,
  `MulticastLock`, wake lock) and forwards commands/events over JNI to Rust. `party-node` remains
  the single owner of party state.
- **Kotlin↔Rust bridge** (proposed, names illustrative):
  - Rust → Kotlin: `startPartyForeground(state)`, `updateNotification(payload)`,
    `stopPartyForeground()`, `requestAudioFocus()`, `abandonAudioFocus()`, `acquirePartyLocks()`,
    `releasePartyLocks()`.
  - Kotlin → Rust: `onNotificationAction(action)` (pause/resume/end-confirmed),
    `onAudioFocusChange(change)`, `onServiceStart(intent)` (including `null` intent after
    `START_STICKY` restart), `onNetworkChanged(description)`, `onActivityVisibility(boolean)`.
  - Tauri's mobile plugin guide documents both directions: a Kotlin plugin class extends
    `app.tauri.plugin.Plugin` with `@TauriPlugin`/`@Command` and is invoked from Rust via
    `PluginHandle`; Kotlin can call Rust via JNI "even when the application WebView is suspended"
    ([Tauri: Mobile Plugin Development](https://v2.tauri.app/develop/plugins/develop-mobile/)).
- **Threads**: axum/HTTP/WS, OpenTunnel, mDNS, provider fetches and analysis bookkeeping are Tokio
  tasks; `party-audio` runs its decode/mix pipeline feeding the `cpal` AAudio stream callback; the
  Kotlin main thread only handles service lifecycle, notifications and framework callbacks.

### 3.2 Tauri 2 mobile lifecycle

Tauri 2.13.0 adds `RunEvent::ActivityRequested` on Android, emitted "when the system creates an
activity that is not attached to a window, for instance when the app is launched again while a
foreground service kept its process alive"; the event carries `activity_id`, which must be passed
to `WebviewWindowBuilder::activity_id` so the new window attaches to that activity
([Tauri 2.13 release notes](https://tauri.app/blog/tauri-2.13)). The design relies on three Tauri
behaviours:

1. **Keep the Rust runtime alive when no window exists.** On `RunEvent::ExitRequested` while a
   party is active (or its foreground service is running), call `api.prevent_exit()` so closing or
   destroying the Activity does not end the Rust process; Tauri's plugin lifecycle documents this
   pattern ([Tauri: Plugin Development — `on_event`](https://v2.tauri.app/develop/plugins/)).
   Activity destruction is a background transition, not a party stop.
2. **Re-attach UI when the user returns.** On `RunEvent::ActivityRequested` (plus cold launch),
   build a window bound to the provided `activity_id`; the WebView then loads the Host UI and
   re-reads state from `party-node` via Tauri IPC. State is never stored in the WebView/Activity,
   so activity recreation (rotation, configuration change, process-kept relaunch) loses nothing.
   Guard against duplicate windows/listeners per activity id.
3. **Kotlin service survives WebView suspension.** Because the foreground service and Rust core
   do not depend on the WebView event loop, JS timers or the Activity, backgrounding, screen-off
   and WebView suspension do not stop the party. On resume the Host UI rebuilds from the Rust
   state snapshot.

Cold start (no process) is always a fresh Tauri launch: the app opens the Host UI, which reads
persisted state from SQLite and shows either `Idle` or a recovery screen if a party was interrupted
([§8](#8-failure-restart-and-recovery)).

### 3.3 Party start sequence (foreground, user-initiated)

Android 12+ forbids starting a foreground service from the background except under specific
exemptions ([Android: FGS background start restrictions](https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start)),
and Android 17 grants while-in-use (WIU) capability to a foreground service started while the app
is visible or in response to explicit user intent ([Android 17: background audio hardening](https://developer.android.com/about/versions/17/changes/bg-audio)).
The party always starts from the visible Host UI:

1. Host opens **Start party**; preflight runs ([§6.3](#63-party-mode-and-preflight)). Blockers are
   fixed or explicitly waived where allowed; nothing starts in the background.
2. Host taps **Start** (user-initiated, app visible). `party-node` creates the party, persists it,
   starts `party-server`, mDNS, optional OpenTunnel and `party-audio` (not yet audible).
3. Rust asks the Kotlin plugin to start the service: `context.startForegroundService(intent)` →
   service `onStartCommand()` → `ServiceCompat.startForeground(id, notification, typeMask)` within
   the platform's 5-second expectation ([Android: FGS launch](https://developer.android.com/develop/background-work/services/fgs/launch)).
   The type mask is `FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK | FOREGROUND_SERVICE_TYPE_SPECIAL_USE`.
4. Only after `startForeground` succeeds does Rust request audio focus via the Kotlin bridge and
   begin playback. An FGS start failure (`ForegroundServiceStartNotAllowedException`,
   `SecurityException`, missing manifest type) aborts the start in the foreground with a visible
   error and no zombie party.
5. Kotlin acquires party locks (multicast, Wi-Fi, optional partial wake lock; [§6](#6-locks-battery-doze-and-party-mode))
   and updates the notification with party state.

Because the foreground service stays running for the whole party (including `Paused`) — both for
continuity of server/tunnel/mDNS and to retain WIU capability — resuming from `Paused` only
re-requests audio focus and restarts playback; it does not need a new `startForeground` call. If
the service had been stopped, the full order above is repeated from the foreground.

### 3.4 Foreground service types and permissions

**Proposed declaration** (illustrative; exact attribute details are verification item V1):

```xml
<uses-permission android:name="android.permission.INTERNET"/>
<uses-permission android:name="android.permission.ACCESS_NETWORK_STATE"/>
<uses-permission android:name="android.permission.ACCESS_WIFI_STATE"/>
<uses-permission android:name="android.permission.CHANGE_WIFI_MULTICAST_STATE"/>
<uses-permission android:name="android.permission.WAKE_LOCK"/>
<uses-permission android:name="android.permission.FOREGROUND_SERVICE"/>
<uses-permission android:name="android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK"/>
<uses-permission android:name="android.permission.FOREGROUND_SERVICE_SPECIAL_USE"/>
<uses-permission android:name="android.permission.POST_NOTIFICATIONS"/>
<!-- Only when targeting Android 17 (API 37)+; see below -->
<uses-permission android:name="android.permission.ACCESS_LOCAL_NETWORK"/>

<service
    android:name=".PartyForegroundService"
    android:exported="false"
    android:foregroundServiceType="mediaPlayback|specialUse">
  <property
      android:name="android.app.PROPERTY_SPECIAL_USE_FGS_SUBTYPE"
      android:value="Party host: keeps the local guest server, WebSocket sessions, mDNS responder, media provider fetches, remote guest tunnel and background audio playback running while the screen is locked or the app is not visible."/>
</service>
```

`ACCESS_LOCAL_NETWORK` is **only** declared/requested when the app targets SDK 37+. Android's
local-network documentation is explicit that for target SDK ≤ 36 apps local network access is
implicitly granted through `INTERNET` today: "For these lower target SDKs, don't add
`ACCESS_LOCAL_NETWORK` to your manifest or request it at runtime"
([Android: Local network permission](https://developer.android.com/privacy-and-security/local-network-permission)).

| FGS type / mechanism | Decision | Rationale (source) |
|---|---|---|
| `mediaPlayback` | **Use** | Purpose "continue audio or video playback from the background"; requires `FOREGROUND_SERVICE_MEDIA_PLAYBACK`; no runtime prerequisite ([FGS types](https://developer.android.com/develop/background-work/services/fg-service-types)); not listed under the 6 h/24 h timeout, which currently covers `dataSync`/`mediaProcessing` for target 35+ ([FGS timeout](https://developer.android.com/develop/background-work/services/fgs/timeout)). |
| `specialUse` | **Use, pending policy verification** | Covers valid FGS use cases not covered by another type; requires `FOREGROUND_SERVICE_SPECIAL_USE`, the manifest `<property>` subtype, and Google Play Console review of the declared use case ([FGS types](https://developer.android.com/develop/background-work/services/fg-service-types)). Needed so the guest server, tunnel and mDNS stay alive while playback is paused, between tracks, or before the first track is ready. |
| `dataSync` | **Reject** | Android 15 (target 35+) limits `dataSync` to **6 h per 24 h**, then calls `Service.onTimeout`; not suitable for a party host and does not describe a local server ([FGS timeout](https://developer.android.com/develop/background-work/services/fgs/timeout)). |
| `mediaProcessing` | **Reject** | Same 6 h/24 h limit; meant for transcoding-style work, not playback/hosting ([FGS timeout](https://developer.android.com/develop/background-work/services/fgs/timeout)). |
| `shortService` | **Reject** | About 3 minutes, no sticky behaviour, cannot be the ongoing party lifeline ([FGS types](https://developer.android.com/develop/background-work/services/fg-service-types#short-service)). |
| `connectedDevice` | **Not chosen** | Intended for interactions with external devices over Bluetooth/NFC/IR/USB/network; although our manifest already declares `CHANGE_WIFI_MULTICAST_STATE` (one of its runtime prerequisites), using it as the umbrella for a local web server and tunnel is a semantic stretch and carries its own Play review risk ([FGS types](https://developer.android.com/develop/background-work/services/fg-service-types)). |

Multiple types are supported: declare them with `|` and pass the bitwise combination to
`startForeground`; types can be added by calling `startForeground` again
([Android: Declare FGS](https://developer.android.com/develop/background-work/services/fgs/declare),
[Android: Launch FGS](https://developer.android.com/develop/background-work/services/fgs/launch)).
Android 14 (target 34+) requires every FGS to declare a type and hold the matching
`FOREGROUND_SERVICE_*` permission, or `startForeground` throws `SecurityException`
([Android 14 behavior changes](https://developer.android.com/about/versions/14/behavior-changes-14#fgs-types-required)).
Starting both types at party start avoids type-switch races mid-party. Whether Google Play accepts
this combination and subtype wording for a party-host/server use case is **not assumed**; it is
verification item V1 and a gate concern (G9).

### 3.5 Android version constraints

`minSdk` proposal: **26 (Android 8.0)**, the minimum for `cpal`'s Android AAudio backend
([cpal README](https://github.com/RustAudio/cpal)). `targetSdk`: **37 (Android 17)** proposed for
release so local-network permission and Android 17 audio rules are exercised explicitly; targeting
36 is only a temporary option with the implicit local-network grant (V2). Verify the supported
Tauri/AGP/NDK matrix before pinning.

| Android version | Change that affects this design | Design response |
|---|---|---|
| 8.0 (26) | `cpal` AAudio backend minimum ([cpal](https://github.com/RustAudio/cpal)); `POST_NOTIFICATIONS` did not exist (notifications allowed by default) | Set `minSdk 26`; request notification permission only on 33+ |
| 12 (31) | Apps targeting 31+ cannot start foreground services from the background except listed exemptions; `PendingIntent` mutability must be specified; notification actions cannot start an activity indirectly through a service/broadcast receiver ("notification trampoline") ([Android 12 changes](https://developer.android.com/about/versions/12/behavior-changes-12)) | Start FGS only from visible Host UI or explicit notification/media action; notification `PendingIntent`s use explicit intents and `FLAG_IMMUTABLE`; "Open" uses `PendingIntent.getActivity` directly, Pause/End send service commands without launching activities, and confirmation UI is launched directly from an activity `PendingIntent` |
| 13 (33) | `POST_NOTIFICATIONS` runtime permission (FGS launch itself does not require it, but the FGS notification is not shown in the drawer if denied — it still appears in Task Manager); Task Manager **Stop** kills the entire app; `NEARBY_WIFI_DEVICES` for Wi-Fi APIs such as `startLocalOnlyHotspot` | Request notifications in context; handle denial (controls remain in-app, Task Manager still shows the service); map Task Manager Stop to user-stopped recovery; declare `NEARBY_WIFI_DEVICES` only if hotspot/Wi-Fi APIs need it (V13) |
| 14 (34) | FGS types and type-specific permissions mandatory; runtime-registered receivers need exported flags; implicit intents no longer reach unexported components; dynamic-code rules | Declare `mediaPlayback` + `specialUse` and their permissions; use explicit intents/flags; no dynamic code loading on Android |
| 15 (35) | `dataSync`/`mediaProcessing` 6 h per 24 h timeout; **audio focus requests require being top app or running an FGS**; `BOOT_COMPLETED` cannot launch `mediaPlayback` and other FGS types; narrower `SYSTEM_ALERT_WINDOW` exemption | Avoid `dataSync`; request focus from the running FGS; never auto-start from boot; do not use overlay-window exemptions |
| 16 (36) | Local Network Protection available as opt-in (deprecated path with `NEARBY_WIFI_DEVICES`); edge-to-edge enforced; background jobs started from an FGS must respect job quotas | Prepare LNP handling; adaptive Host UI; party networking does not depend on `JobScheduler`/`WorkManager` |
| 17 (37) | **Local network protections enforced for target 37+**: `ACCESS_LOCAL_NETWORK` runtime permission required for local traffic including **accepting incoming TCP connections**, sending/receiving multicast (mDNS) and `.local` resolution; default blocked without it. **Background audio hardening**: all apps on Android 17 need a visible activity or an FGS not of type `shortService`; apps targeting 37 additionally need the FGS to hold WIU capability (granted when started by user action or while visible), except the exact-alarm/`USAGE_ALARM` case. Certificate transparency on by default | Declare/request `ACCESS_LOCAL_NETWORK` and explain it in preflight; start the FGS while visible and keep it running; test with `adb shell cmd audio set-enable-hardening`; use normal TLS roots |

Sources for the table: [Android 14](https://developer.android.com/about/versions/14/behavior-changes-14),
[Android 15](https://developer.android.com/about/versions/15/behavior-changes-15),
[Android 16](https://developer.android.com/about/versions/16/behavior-changes-16),
[Android 17](https://developer.android.com/about/versions/17/behavior-changes-17),
[FGS changes](https://developer.android.com/develop/background-work/services/fgs/changes),
[FGS timeout](https://developer.android.com/develop/background-work/services/fgs/timeout),
[Android 17 background audio](https://developer.android.com/about/versions/17/changes/bg-audio),
[Notification permission](https://developer.android.com/develop/ui/views/notifications/notification-permission),
[Task Manager / user stopping](https://developer.android.com/develop/background-work/services/fgs/handle-user-stopping),
[Local network permission](https://developer.android.com/privacy-and-security/local-network-permission),
[Wi-Fi permissions](https://developer.android.com/develop/connectivity/wifi/wifi-permissions).

### 3.6 Permission matrix

| Permission | Type | Why it is needed | When requested | If missing / denied |
|---|---|---|---|---|
| `INTERNET` | Normal | Guest server, OpenTunnel, API provider fetches | Install time | App cannot host; fatal preflight |
| `ACCESS_NETWORK_STATE` | Normal | Network change callbacks, Wi-Fi/Ethernet detection, tunnel reconnect | Install time | Degraded network-change handling (verify); required for `ConnectivityManager` callbacks |
| `ACCESS_WIFI_STATE` | Normal | Read Wi-Fi state / LAN address | Install time | Cannot verify LAN readiness; preflight warns |
| `CHANGE_WIFI_MULTICAST_STATE` | Normal | Hold `WifiManager.MulticastLock` so the Wi-Fi stack delivers mDNS multicast packets ([MulticastLock](https://developer.android.com/reference/android/net/wifi/WifiManager.MulticastLock)) | Install time | mDNS unavailable; QR join by LAN IP / tunnel still works (existing best-effort mDNS rule) |
| `WAKE_LOCK` | Normal | Required for `WifiLock` ([WifiLock](https://developer.android.com/reference/android/net/wifi/WifiManager.WifiLock)) and any `PARTIAL_WAKE_LOCK` ([WakeLock](https://developer.android.com/reference/android/os/PowerManager.WakeLock)) | Install time | Wi-Fi may sleep when idle; G8/G9 verify impact |
| `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, `FOREGROUND_SERVICE_SPECIAL_USE` | Normal | Declare and promote the party FGS on Android 14+ | Install time | `startForeground` fails with `SecurityException`; party start fails visibly |
| `POST_NOTIFICATIONS` | Runtime (33+) | Show the persistent FGS notification and its Pause/End actions in the drawer | In context at first party start, with rationale (Tauri plugin permission flow) | FGS still runs; notification only in Task Manager and system may not show controls; in-app controls remain; preflight explains how to enable |
| `ACCESS_LOCAL_NETWORK` | Runtime (37+ only) | Accept incoming LAN TCP (guest HTTP/WS), send/receive mDNS multicast; part of `NEARBY_DEVICES` group ([LNP](https://developer.android.com/privacy-and-security/local-network-permission)) | In context at first party start on target 37+, with rationale; not declared/requested on target ≤36 | Inbound LAN requests and mDNS fail; local guest join blocked; remote/tunnel path (internet) still works if enabled; party can still play from cache; surface clear remediation |
| `NEARBY_WIFI_DEVICES` | Runtime (33+) | Only if we use Wi-Fi APIs that require it (e.g. `startLocalOnlyHotspot` as a future hotspot fallback; Wi-Fi scanning) ([Wi-Fi permissions](https://developer.android.com/develop/connectivity/wifi/wifi-permissions)) | Only when that optional feature is first used | Optional hotspot fallback unavailable; QR LAN-IP/tunnel paths unaffected |
| `BLUETOOTH_CONNECT` | Runtime (31+) | Only if the app queries Bluetooth profile/connection state for UI (not required to output audio through the system A2DP route; verify V9) | Only if such a feature is added | No Bluetooth status UI; playback routing unaffected by this permission |

Tauri exposes a plugin permission helper (`@TauriPlugin(permissions = [...])` with
`checkPermissions`/`requestPermissions`) that the Kotlin plugin can use for runtime permissions
such as `POST_NOTIFICATIONS` and `ACCESS_LOCAL_NETWORK`
([Tauri: Mobile Plugin Development](https://v2.tauri.app/develop/plugins/develop-mobile/)); the
exact Kotlin-side request flow for `ACCESS_LOCAL_NETWORK` is verification item V2.

## 4. What keeps running while the screen is locked

| Subsystem | Runs in | Why it survives background/lock | Android-specific requirements and risks | Verified by |
|---|---|---|---|---|
| Playback (`cpal`/AAudio) + Auto-DJ execution | Rust audio threads in `party-audio`; Kotlin audio-focus bridge | Process is a foreground service; `mediaPlayback` type keeps audio legitimate while not visible | Android 17 background audio hardening: without a valid FGS (or visible activity), background audio calls are suppressed — `AAudioStream_write` is explicitly listed as impacted; target 37 also needs WIU-capable FGS (started while visible/user action). Audio focus must be requested from the running FGS/top app (Android 15+). `cpal` on Android needs its AAudio `JavaVM`/`Activity` context initialised before any CPAL call ([cpal README](https://github.com/RustAudio/cpal)); audio focus is requested by `party-node` through Kotlin `AudioManager` | G8 (V5, V7, V8) |
| Guest HTTP + WebSocket server | Rust Tokio (`party-server`, axum) | Independent of Activity/WebView; FGS keeps the process alive and sockets open | Inbound LAN TCP requires `ACCESS_LOCAL_NETWORK` when targeting 37 (before enforcement target ≤36 gets an implicit grant) ([LNP](https://developer.android.com/privacy-and-security/local-network-permission)); Wi-Fi must stay associated and awake (`WifiLock` candidate); socket should bind to the Wi-Fi LAN address rather than all interfaces ([§9](#9-security-of-the-exposed-android-server)); AP/client isolation on venue Wi-Fi is outside app control | G8 (V2, V3, V11) |
| WebSocket sessions, presence, votes | Rust Tokio tasks + SQLite | Same process/FGS; session cookies and WS tasks do not reference the Activity | Heartbeats must tolerate screen-off scheduling jitter; reconnects use existing session/snapshot flow; keep-alive timers must not assume JS timers run | G8 (V3) |
| OpenTunnel outbound tunnel | Rust Tokio client | Outbound TLS connection owned by the Rust process; no inbound port | Network may be suspended in Doze (verify V3) and changes on Wi-Fi/mobile handover; reconnect via connectivity callbacks; credentials/certs in app-private storage ([§5](#5-opentunnel-storage-and-certificates-on-android)); visible indicator in notification | G9 (V3, V12) |
| mDNS responder (`_partyplayer._tcp.local.`) | Rust (`mdns-sd`) | FGS keeps process; responder task runs independently of UI | Receiving multicast needs `WifiManager.MulticastLock` (Wi-Fi stack filters multicast without it; acquire can cost battery, release when not needed); local-network permission covers multicast on target 37; re-register after IP/network change; best-effort fallback is QR with LAN IP/tunnel URL | G9 (V2, V11) |
| Persistence and audit | SQLite WAL in app-private storage (`party-node`) | Synchronous writes off the main thread; survives process death | Every state transition persisted before side effects; fsync/busy handling; cache index consistent after crash | G9/G10 (V6) |

**Local network reachability from guests.** Guest phones reach the Master over the same Wi-Fi/LAN:
the phone's Wi-Fi interface holds a LAN address, the app's listening socket accepts connections on
that address while the process is alive, and the guest's browser resolves the QR URL. In
background the only Android gates are (a) keeping the process alive (FGS), (b) the local-network
permission on target 37, (c) keeping Wi-Fi associated/awake, and (d) not binding only to loopback.
Router features such as client/AP isolation can still block guest↔phone traffic; the preflight
cannot always detect this, so the Host UI reports live guest reachability (last successful guest
request / WS session count) and the tunnel path (when consented) remains the fallback. A phone
hotspot mode is a possible future fallback, not part of this proposal; Android requires
`NEARBY_WIFI_DEVICES` for `startLocalOnlyHotspot`
([Wi-Fi permissions](https://developer.android.com/develop/connectivity/wifi/wifi-permissions)).

## 5. OpenTunnel, storage and certificates on Android

- **Client location**: OpenTunnel runs inside the Rust core on Android exactly like on desktop, in
  the FGS-protected process. It is designed as an outbound relay client (no inbound port on the
  phone); the 006-opentunnel specification must confirm that the Android integration opens no
  inbound listener. The 006-opentunnel `TunnelProvider` interface and consent/teardown rules are
  unchanged, and the provider's exact credential format and Android compatibility are verification
  item V12.
- **Certificate and credential storage (requirements for 006-opentunnel on Android)**:
  - relay credentials, client keys/certificates and any cached tokens are stored in app-private
    storage (internal files dir), never in shared storage or logs;
  - exclude credentials, SQLite databases and session material from cloud backup and
    device-to-device transfer (`android:dataExtractionRules` plus `android:allowBackup="false"`;
    verify Tauri template defaults, V12);
  - where the provider's key format allows, wrap/import private key material through Android
    Keystore; otherwise document the app-private-file trade-off and rely on app sandboxing and
    backup exclusion;
  - TLS server verification uses standard trust roots (certificate transparency is on by default
    for apps targeting Android 17); no custom "accept all" verifier; pinning only if the provider
    specifies it;
  - secrets never appear in the notification, mDNS TXT records, Party Doctor export or logs.
- **Lifecycle**: tunnel starts only on explicit Host consent from the Host UI, shows a visible
  indicator in-app and in the persistent notification, and is torn down automatically at party
  end or on revocation. If the tunnel fails or the network changes, LAN guests continue
  unaffected, remote guests reconnect, and the Host UI reports status (same failure row as
  architecture §7 / G4). The notification indicator must remain accurate after Activity
  destruction and process restart.

## 6. Locks, battery, Doze and "Party mode"

### 6.1 Keep-awake and locks

| Mechanism | Desktop analogue | Proposal for Android | Notes |
|---|---|---|---|
| Foreground service + audio playback | Keep-awake during party (`party-node`) | Always on for the whole party, including `Paused` | Primary lifeline; also required for background audio on Android 17 |
| `WifiLock` (`WAKE_LOCK` permission) | Keep-awake keeps NIC/USB alive | Acquire while party runs so the Wi-Fi radio is not turned off when the device is idle; release on party end | Docs: keeps Wi-Fi radio awake while Wi-Fi is on; cannot override Wi-Fi off/Airplane mode ([WifiLock](https://developer.android.com/reference/android/net/wifi/WifiManager.WifiLock)) |
| `MulticastLock` (`CHANGE_WIFI_MULTICAST_STATE`) | No direct analogue | Hold while mDNS advertisement is active; release on party end | Docs: required to receive Wi-Fi multicast; costs battery, disable when not needed ([MulticastLock](https://developer.android.com/reference/android/net/wifi/WifiManager.MulticastLock)) |
| `PARTIAL_WAKE_LOCK` (`WAKE_LOCK`) | Part of keep-awake | **Only if G8 shows CPU/network stalls with screen off**; acquire with timeout, release on party end; never a screen-on lock | Doze ignores wake locks, so it is not a Doze fix ([WakeLock](https://developer.android.com/reference/android/os/PowerManager.WakeLock), [Doze](https://developer.android.com/training/monitoring-device-state/doze-standby)) |
| Audio focus (`AUDIOFOCUS_GAIN`, `USAGE_MEDIA`) | OS media session | Requested when playback starts, abandoned on stop/end; held while playing/paused-at-user-request per audio-focus guidance | Android 15+: request only when top app or running an FGS; Android 17: FGS must satisfy hardening rules; Android 12+ system fades/mutes on focus change ([Audio focus](https://developer.android.com/media/optimize/audio-focus)) |
| Bluetooth A2DP routing | Desktop output device selection | **System-managed**: output follows the Android audio framework to the connected A2DP sink; the app requests focus with media attributes and plays via AAudio | Route changes, disconnect→speaker fallback, codec latency/absolute volume are OS behaviour verified in G8 (V9); the app does not implement A2DP itself |

Audio-focus policy (proposed, shared semantics on both platforms where an OS focus model exists):
transient loss (call, notification, another app briefly taking focus) fades out and pauses
playback, keeps the party, server and tunnel running, and resumes automatically only if playback
was active and the Host had not paused; permanent loss pauses and never auto-resumes; focus regain
after a user pause does not start playback. All pauses/resumes use the existing fade rules.

### 6.2 Doze, App Standby and battery optimisation

Documented Android behaviour ([Doze and App Standby](https://developer.android.com/training/monitoring-device-state/doze-standby)):

- **Doze** (unplugged, stationary, screen off): suspends network access, ignores wake locks,
  defers standard alarms and `JobScheduler`/`WorkManager` jobs, disables Wi-Fi scans; periodic
  maintenance windows briefly restore network/CPU. Connecting a charger or moving/waking the device
  exits Doze.
- **App Standby**: an app with "a process currently in the foreground, either as an activity or
  foreground service" is not considered idle. The party FGS therefore keeps the app out of App
  Standby — documented.
- **Doze vs. a running FGS is not assumed.** The Doze documentation states that its restrictions
  are applied to apps and does not carve out an exception for a music/party foreground service;
  whether audio playback, an active `WifiLock` or a held FGS keeps the device out of deep Doze on
  every OEM build must be measured (V3). If network is suspended in Doze, LAN guest HTTP/WS and
  the OpenTunnel/WSS connection would stall even though audio may continue — that would violate
  the parity contract and must be solved before release.
- **Battery-optimisation exemption**: users can exempt an app from Doze/App Standby in system
  settings; Google Play policy prohibits apps from requesting the direct exemption
  (`ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS`) unless the core function is adversely affected,
  and the official acceptable-use table does not list party hosting/background server use cases
  ([Doze exemption policy](https://developer.android.com/training/monitoring-device-state/doze-standby#exemption-cases)).
  Therefore the default design does **not** depend on an exemption: normally tests must pass
  without it. "Party mode" may show the current exemption status and deep-link to the standard
  battery-optimisation settings page for hosts who want extra protection, with an honest
  explanation; it must never block a party or silently request a direct exemption. Whether to
  request the direct exemption is an owner/Play-policy question (Q3).
- **OEM-specific battery managers** (outside AOSP documentation) may still kill background apps.
  They are part of the real-device gate matrix (at least one non-AOSP OEM device, V3) and are
  addressed with preflight guidance, not platform-specific claims in this document.

### 6.3 "Party mode" and preflight

"Party mode" is the Host-facing name for running a party (the same state on desktop and Android;
on Android it maps to the foreground service + notification). Before **Start party**, the Host UI
shows one symmetric preflight screen:

| Check | Desktop | Android |
|---|---|---|
| Audio output | Output device present and tested | Audio route shown (Bluetooth/wired/speaker); test tone; Bluetooth connected state if available |
| Network | LAN interface up; remote tunnel option if desired | Wi-Fi connected (not mobile-only) for LAN guests; `ACCESS_LOCAL_NETWORK` granted on target 37; `NEARBY_WIFI_DEVICES` not needed unless hotspot feature used |
| Local network discovery | mDNS advertised (best-effort) | mDNS responder + multicast lock acquired (best-effort) |
| Remote access | Tunnel consent + indicator | Tunnel consent + indicator; data connection present |
| Notifications | Not required | `POST_NOTIFICATIONS` granted (recommended; FGS still runs if denied) |
| Power | Keep-awake active; warn on battery if laptop | Battery % and charging state; recommend charging ("keep phone plugged in"); battery-optimisation status shown with optional settings link; warn at low battery |
| Permissions / blockers | Firewall/sleep blockers | `FOREGROUND_SERVICE*` declared at install; any missing runtime permission blocks or warns as specified in [§3.6](#36-permission-matrix) |

Ongoing "Party mode" guidance: screen may be locked; keeping the phone charging is recommended
(also exits Doze per Android docs); do not swipe the app away expecting it to stop — End party is
an explicit action; low-battery and permission-revocation warnings are shown in-app and (best
effort) in the notification. Battery/thermal budget: G8 measures drain per hour and thermal state
on screen-off playback with Wi-Fi + FGS + (in G9) tunnel; the owner freezes the acceptance
threshold before the run (initial proposal: ≤ 15 %/h on the reference device, no thermal shutdown
or playback dropout). Android thermal throttling must not cause audio underruns or guest-server
timeouts; mitigation is measuring and documenting, not reducing features.

## 7. Notification and Host controls

### 7.1 Persistent notification

- **Channel**: dedicated ongoing-party channel, low importance (FGS notifications must use
  priority `PRIORITY_LOW` or higher; low keeps it quiet) ([Launch FGS](https://developer.android.com/develop/background-work/services/fgs/launch)).
- **Content**: party name/state (`Playing` / `Paused`), current track title (sanitized, truncated),
  guest count and join mode (`LAN`, `Remote`), tunnel indicator when active, and a short status
  line ("Screen can be locked; party continues"). **Never**: invite tokens, session cookies,
  tunnel URLs with secrets, guest names, or local file paths.
- **Actions** (explicit intents only, `PendingIntent.FLAG_IMMUTABLE`):
  - **Pause / Resume** — sends a command to the running service, forwarded over JNI to
    `party-node`; playback fades out/in, while server, tunnel, mDNS and sessions stay alive.
  - **End party** — destructive, therefore confirmed (confirmation in the Host UI or an equivalent
    explicit confirmation step); executes the same `party-node` teardown as desktop tray End
    party (safety fade, tunnel teardown, mDNS unregister, locks released, FGS stopped, audit
    entry). Mis-tap protection is part of the UX design.
  - **Open** — `PendingIntent.getActivity` to the Host UI (existing task or new activity; Tauri
    `ActivityRequested` handling attaches the window).
- **Updates**: Rust pushes notification state changes (throttled) to Kotlin; notification updates
  are skipped while the Activity is visible if redundant, but the FGS notification itself always
  exists while the service runs.
- **Dismissal**: the notification is bound to the foreground service and is not the way to end a
  party; ending goes through the confirmed action or the in-app control.
- **Media-style controls** (lock-screen play/pause/next, media-session notification): optional
  enhancement. Note that media-session notifications are exempt from the `POST_NOTIFICATIONS`
  denial behaviour ([Notification permission](https://developer.android.com/develop/ui/views/notifications/notification-permission)),
  but our playback engine is native Rust, so integrating `MediaSession`/MediaStyle is verification
  item V10, not an assumed capability.

`POST_NOTIFICATIONS` on Android 13+: launching an FGS does not require the permission, but the
app must still provide a notification, and if the user denies it the FGS notice appears only in
the Task Manager, not the notification drawer ([Notification permission](https://developer.android.com/develop/ui/views/notifications/notification-permission)).
Preflight explains why the permission is needed and requests it in context; if denied, the party
still runs and the Host controls it from the app (function parity preserved; notification actions
unavailable).

### 7.2 Desktop parity mapping

| Host control / signal | Desktop (tray / background window) | Android (notification + app) | Shared command |
|---|---|---|---|
| Open Host UI | Tray "Open" / click tray icon | Notification body / "Open" action | — |
| Party running in background | Window hidden to tray, party continues | Activity not visible, FGS continues | `PartyState` snapshot |
| Pause / Resume | Tray menu + Host UI | Notification action + Host UI | `pause_party`, `resume_party` |
| End party (confirmed) | Tray menu / Host UI, confirmation | Notification action (confirmed) / Host UI | `stop_party` (same teardown + audit) |
| Tunnel indicator | Tray tooltip/icon + Host UI | Notification line + Host UI | tunnel status event |
| Low battery / blocker | Laptop battery warning | Battery/notification + Host UI | preflight/health events |
| User stops app | Quit (window close hides to tray; Quit ends party after confirmation) | Task Manager Stop / Force stop (no callback; recorded next launch) | audit `party_stopped` with source |
| Crash / process death | Relaunch → recovery screen (paused state) | Relaunch/restart → recovery notification + screen (paused state) | recovery path |

## 8. Failure, restart and recovery

### 8.1 Lifecycle state diagram (Android)

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Preflight: Host opens Start party
    Preflight --> Idle: Blocker unresolved or cancelled
    Preflight --> Starting: Start tapped (app visible, user-initiated)
    Starting --> Idle: FGS start fails (error shown in foreground)
    Starting --> RunningForeground: FGS active with WIU, server + tunnel + audio up
    RunningForeground --> RunningBackground: Screen off, Home, activity stopped or task removed
    RunningBackground --> RunningForeground: Screen on, ActivityRequested, notification Open
    RunningForeground --> Paused: Host pause, transient or permanent audio-focus loss
    RunningBackground --> Paused: Notification Pause, transient or permanent audio-focus loss
    Paused --> RunningForeground: Resume in app
    Paused --> RunningBackground: Resume via notification/media key (screen stays off)
    RunningForeground --> RecoveringPaused: Process death, app reopened
    RunningBackground --> RecoveringPaused: Process death, START_STICKY restart or app reopened
    RecoveringPaused --> RunningForeground: Host explicitly resumes
    RecoveringPaused --> Stopping: Host discards party
    RunningForeground --> Stopping: End party in app
    RunningBackground --> Stopping: End party via notification (confirmed)
    Paused --> Stopping: End party (app or notification, confirmed)
    Stopping --> Ended: Fade out, tunnel teardown, mDNS unregister, locks released, FGS stopped
    Ended --> Idle: New party
    note right of RunningBackground
        Task Manager Stop or system Force stop kills the whole app
        without callbacks. Next launch records a user stop and does
        not auto-resume. Transient focus loss auto-resumes only if
        playback was active and not user-paused.
    end note
```

### 8.2 State rules

| State | What runs | Notification | Entered by / leaves to |
|---|---|---|---|
| `Idle` | App only | None | Before first party / after `Ended` |
| `Preflight` | Host UI checks | None | Start wizard; proceeds to `Starting` or returns to `Idle` |
| `Starting` | Servers/audio prepared, FGS promotion in progress | Posted by `startForeground` | Visible Start tap; succeeds → `RunningForeground`, fails → `Idle` with error |
| `RunningForeground` | Full party | Ongoing (Playing) | Tauri `ExitRequested` is prevented if not exiting |
| `RunningBackground` | Full party | Ongoing (Playing) | Activity gone/screen off; FGS keeps everything alive |
| `Paused` | Server, tunnel, mDNS, sessions and FGS stay alive; playback faded out | Ongoing (Paused) | Host pause or audio-focus loss; service is **not** stopped |
| `RecoveringPaused` | Rebuilt from SQLite in paused consistent state; no active audio, tunnel, or mDNS until Host resumes | Recovery notice ("Party paused after interruption — tap to resume/discard") | Process death/relaunch or `START_STICKY` null-intent restart |
| `Stopping` | Fade out, teardown, persistence | Ending | End party (confirmed) |
| `Ended` | App only; audit persisted | Removed (`stopForeground`/`stopSelf`) | After teardown / user stop detected on next launch |

### 8.3 Failure and restart matrix

| Event | Android behaviour | Parity with desktop |
|---|---|---|
| Screen locked / app backgrounded / activity destroyed | `RunningBackground`; FGS + Rust core continue; Tauri `ExitRequested` prevented; guests and audio unaffected | Same as desktop close-to-tray |
| Activity recreated / user reopens notification or launcher | Tauri `ActivityRequested` (or cold start) attaches a window via `activity_id`; Host UI re-reads state; party never restarted | Same as restoring hidden window |
| Audio focus transient loss (call, notification) | Fade/pause, keep party server/tunnel alive; auto-resume if playback was active and not user-paused | Desktop: audio device interruption handling in `party-audio` |
| Audio focus permanent loss | Pause and do not auto-resume; Host resumes explicitly | Same policy |
| Bluetooth speaker disconnects / changes | System reroutes or pauses per audio policy; app observes focus/route state, keeps party alive, updates Host UI; re-route verified in G8 | Desktop output hot-plug handling |
| OpenTunnel drops or network changes | Reconnect with backoff; LAN guests unaffected; remote guests reconnect; notification indicator reflects state; teardown still enforced at End party | Same failure row as architecture §7 / G4 |
| Wi-Fi drops / moves to another network | Local guest server may become unreachable; Host UI warns; reconnect/rebind socket and re-register mDNS when Wi-Fi returns; playback continues; tunnel may resume over new network | Desktop network change handling |
| `ACCESS_LOCAL_NETWORK` denied or revoked mid-party (target 37) | Inbound LAN and mDNS blocked by OS; playback and internet/tunnel continue; notification/Host UI warning with remediation; re-grant restores LAN | Symmetric to desktop LAN interface loss; cannot be worked around silently |
| Process killed by OS (memory pressure, crash) | FGS "rarely killed" but possible. FGS restart (`START_STICKY`, null intent) or next app launch runs crash recovery: SQLite WAL → paused consistent state, notification recovery notice, **no auto-play**, no auto-tunnel; Host resumes explicitly | Identical recovery rule (architecture §4.3, constitution) |
| FGS restarted in background after kill | Must not attempt audio/focus without WIU on target 37; stays in `RecoveringPaused` until user opens/resumes | — |
| User removes task from Recents | Activity destroyed/recreated on next open; party continues in `RunningBackground` | Desktop closing window to tray |
| Task Manager **Stop** (Android 13+) or system Force stop | Entire app stopped without callbacks; audio/notification/tunnel stop; next launch reads `ApplicationExitInfo` (`REASON_USER_REQUESTED`) and records a user-requested stop; no auto-resume; party recovered as ended/interrupted, not silently resumed | Desktop explicit Quit |
| Device reboot | No auto-start (apps targeting Android 15+ cannot launch `mediaPlayback` from `BOOT_COMPLETED`; user intent is a party start); next app open offers recovery as paused | Desktop reboot → recovery on next launch |
| Foreground service start failure | Visible foreground error; no party left half-started | Desktop start failure path |
| Tunnel revoked / party end | Teardown within the existing G4 window; public endpoint stops serving; notification updates or is removed | Same as desktop |

## 9. Security of the exposed Android server

All invariants from [architecture.md](architecture.md) §6 and the constitution remain in force;
the guest listener is a network-facing service even while the screen is locked:

- **No admin on the network.** Host/admin operations stay behind Tauri IPC. The guest listener
  exposes only guest SPA assets, session exchange, guest commands, state snapshots and proxied
  artwork; no pause/stop/tunnel/moderation endpoints. The Android notification actions call the
  service/Kotlin→Rust path, not an HTTP route.
- **Same join/transport model.** Invite token in the URL fragment, exchanged for an `HttpOnly`,
  revocable, rate-limited session; strict self-only CSP; metadata treated as untrusted; external
  artwork proxied/cached; no arbitrary guest URLs; LAN HTTP/WS is documented as trusted-LAN
  transport with tunnel access recommended on untrusted Wi-Fi; remote access only with explicit
  Host consent, visible indicator and automatic teardown. The server never trusts loopback,
  `Host`, or forwarding headers, including through OpenTunnel.
- **Bind narrowly.** Bind the guest listener to the Wi-Fi LAN address (or otherwise restrict to
  the Wi-Fi network) instead of `0.0.0.0`, so the guest surface is not also reachable via
  cellular/VPN interfaces. On network change the server rebinds and re-advertises mDNS; the
  Host/admin plane stays on Tauri IPC and never shares the guest listener. Feasibility with
  Tokio/axum on Android is verified in G9 (V2).
- **Android component hygiene.** `PartyForegroundService` is `android:exported="false"` with
  explicit intents only (Android's guidance for services); notification `PendingIntent`s are
  immutable and explicit; runtime-registered receivers specify exported flags (Android 14+);
  deep links / `onNewIntent` validate inputs and never log invite tokens; no dynamic code loading
  (Android 14/17 restrictions).
- **Storage and backup.** Party state, sessions and provider credentials live in app-private
  storage; exclude databases/secrets from cloud backup and device-to-device transfer
  (`android:dataExtractionRules` plus `allowBackup="false"` — Android notes that
  `allowBackup="false"` alone does not disable D2D transfer on some manufacturers' devices,
  [Android 12 changes](https://developer.android.com/about/versions/12/behavior-changes-12#backup-restore));
  no secrets in logs, notification, mDNS TXT, or diagnostics export. API-provider credentials
  (e.g. SoundCloud client credentials, Invidious instance settings) must follow the owning spec's
  secret-storage rule; do not ship provider secrets hardcoded in the APK — verify the provider
  auth model in the API-provider spec (V15).
- **Tunnel surface.** OpenTunnel runs as an outbound relay client (no inbound listener; confirm
  in V12) and never exposes admin/Host planes; remote requests are treated as untrusted exactly
  as on desktop.
- **Lock screen.** Notification content is limited to non-sensitive party metadata; invite QR and
  guest tokens remain in the Host UI, not the notification.

## 10. Build and packaging constraints

- **Tauri 2.13.1** on Android (project-pinned line; `ActivityRequested` requires ≥ 2.13.0).
  Host UI remains Svelte 5/SvelteKit 3 static build in the Tauri WebView; guest SPA is served by
  `party-server` as today.
- **Minimum SDK 26** (cpal AAudio minimum; verify Tauri default minimum SDK does not conflict).
  Target SDK 37 proposed ([§3.5](#35-android-version-constraints)).
- **NDK/native libraries**: Tauri's mobile plugin guide notes Google's move to 16 KB memory pages
  and recommends NDK 28+ (or the `max-page-size=16384` linker flag) ([Tauri: Mobile Plugin
  Development](https://v2.tauri.app/develop/plugins/develop-mobile/)); this affects the Rust/cpal
  native library packaging and is verified in G8 (V14). Native libraries loaded with
  `System.load()` must be read-only for apps targeting Android 17 (no dynamic code loading).
- **Rust core packaging**: the Rust workspace is built as the Tauri Android library; Kotlin plugin
  code loads it and calls JNI functions. No toolchain binaries are bundled or downloaded on
  Android.
- **Foreground service manifest metadata** (types, `specialUse` property, permissions) is part of
  the Tauri Android project and reviewed with the Play Console declaration (V1).

## 11. Gate proposals

New M0/release gates, all `pending`; thresholds are proposals to freeze with the owner **before**
the runs (same provenance rule as `docs/m0-gates.md`). Existing gates extend to the phone host:
G2 desktop playback stays; Android playback is G8; G4 tunnel longevity on Android is in G9;
G6 mDNS and G7 QR usability re-run with the phone as Master host. Implementation of these gates
records evidence in `docs/m0-gates.md` when run.

| ID | Gate | Owner | Method / evidence | Proposed pass threshold | Fallback if failed | Next action |
|---|---|---|---|---|---|---|
| G8 | **Android background party — playback + LAN guest server (30+ min screen locked)** | 004-playback-engine, 005-guest-web | On real Android phones (matrix: at least one Android 17 device and one Android 14/15 device; one non-AOSP OEM if available) with a real Bluetooth speaker: start party from Host UI, connect 2+ guest phones on LAN by QR, lock the screen and leave the app backgrounded for ≥ 30 min while guests search/propose/vote and tracks transition (including Auto-DJ). Force Doze (`adb shell dumpsys deviceidle force-idle`) in a second run. Verify FGS notification/actions, playback continuity, guest HTTP/WS, mDNS visibility from a LAN peer, change of activity visibility, `ActivityRequested` UI restore, and record battery %/h, thermal state, CPU, xruns. | Playback continues ≥ 30 min with no audible dropout/xrun and correct fades/Auto-DJ; guest search/propose/vote over WS succeeds while the host screen is locked, with reconnect ≤ 5 s after a short network blip; guest server reachable on LAN (with `ACCESS_LOCAL_NETWORK` granted on target 37); mDNS resolved from a LAN peer ≤ 3 s while locked; notification actions Pause/Resume work; returning to the app shows state unchanged; battery/thermal within the frozen budget; top of queue ready and playable. | **No feature-reduced fallback (release-blocking parity gate).** Remediate FGS types/permissions, locks, audio-focus bridge, cpal integration or networking and re-run; if a constraint is unsolvable, owner must amend the parity contract via ADR before release. | Build the Tauri Android FGS plugin + cpal audio spike, freeze thresholds, run on real devices, record raw evidence; resolve V1–V5, V7–V11, V14 first. |
| G9 | **Android background party — OpenTunnel, mDNS, permissions and recovery (30+ min screen locked)** | 006-opentunnel, lan-discovery, 005-guest-web, 008-diagnostics-simulator | With tunnel consent enabled: remote guest joins over cellular through OpenTunnel and a LAN guest joins on Wi-Fi; screen locked ≥ 30 min. Inject: Wi-Fi off/on and Wi-Fi↔cellular change; audio-focus interruption (incoming call/another player); Android 17 audio hardening (`adb shell cmd audio set-enable-hardening enable`, then `throw`); `ACCESS_LOCAL_NETWORK` denial/revocation on target 37; kill the app process (crash/kill) and verify START_STICKY/reopen recovery; Task Manager Stop (`adb shell cmd activity stop-app <package>`); Force stop; reboot; notification Pause/Resume/End (confirmed) incl. teardown probe of the tunnel endpoint. | Remote guest WS survives/reconnects within 5 s and event delivery meets the G4 threshold while screen is locked; tunnel indicator accurate; teardown makes the public endpoint refuse connections within 10 s; mDNS resolves ≤ 3 s while locked; no background-audio suppression under Android 17 hardening when the party was started in foreground (logcat has no `AudioHardening` `level: full/partial` failures); process death always yields `RecoveringPaused` with no auto-play, no auto-tunnel and no data loss; Task Manager Stop/Force stop is recorded as a user stop and never auto-resumes; permission revocation degrades only LAN (with clear warning) and recovers on re-grant; OpenTunnel credentials are not readable outside app-private storage/backup. | **No feature-reduced fallback (release-blocking parity gate).** Fix tunnel Android storage/reconnect, permission flow, recovery or notification handling and re-run; unsolvable platform limits require an owner-approved ADR amendment. | Implement OpenTunnel-on-Android storage/reconnect, LNP/Tauri permission flow, recovery paths in `party-node`; script fault injection with adb; run on real devices; record evidence. |
| G10 | **Desktop ↔ Android parity soak** | release-hardening, 008-diagnostics-simulator | Run the same 2 h scenario script on a desktop Master (window closed to tray) and an Android Master (screen locked, FGS): LAN guest join + search/propose/vote, skip vote, Auto-DJ transition, cache-only/offline behaviour, tunnel on/off, pause/resume, audit entries, induced network loss and recovery. Compare behaviour and audit logs against the parity matrix ([§2.2](#22-capability-parity-matrix)). | 100 % of parity-matrix checks pass on **both** platforms with matching guest-visible and audit behaviour; no Android-only or desktop-only gaps; Party Doctor reports equivalent state on both. | **Release-blocking.** Fix the failing platform before release; no parity waiver without owner-approved ADR amendment. | Turn the parity matrix into an executable `party-sim` + device test script; run after G8/G9 pass; record evidence. |

## 12. Items to verify in official docs or spikes

Nothing below is assumed as fact in this design; each item has a gate and a next action.

| ID | Item to verify | Official docs / method | Gate |
|---|---|---|---|
| V1 | FGS type combination `mediaPlayback\|specialUse` is accepted for a party host; `specialUse` subtype wording and Google Play Console declaration/review; whether Play policy requires a different type for the server/tunnel when paused | [FGS types](https://developer.android.com/develop/background-work/services/fg-service-types), [FGS declare](https://developer.android.com/develop/background-work/services/fgs/declare), Play Console foreground-service declaration process; test on device and review Play policy | G8, G9 |
| V2 | `ACCESS_LOCAL_NETWORK` runtime request flow from a Tauri Kotlin plugin on target 37 (and behaviour on target 36): inbound TCP guest server, mDNS multicast, `.local`; denial/revocation UX; binding guest listener to the Wi-Fi LAN address and rebinding on network change | [Local network permission](https://developer.android.com/privacy-and-security/local-network-permission), [LNP behavior changes](https://developer.android.com/about/versions/17/behavior-changes-17); device tests with `adb shell am compat enable RESTRICT_LOCAL_NETWORK` (Android 16 opt-in) and target-37 build | G8, G9 |
| V3 | Doze/App Standby effect on a running party FGS with audio + Wi-Fi + tunnel; whether network is suspended in forced idle; OEM battery savers; battery-optimisation exemption policy (direct intent vs settings link) | [Doze and App Standby](https://developer.android.com/training/monitoring-device-state/doze-standby#testing_doze_and_app_standby); `adb shell dumpsys deviceidle force-idle`, `adb shell dumpsys battery unplug`; real-device overnight/idle soak | G8, G9 |
| V4 | Android 17 WIU behaviour: FGS started while visible retains WIU for the party; notification-started FGS/resume; `START_STICKY` restart lacks WIU; adb hardening tests | [Android 17 background audio](https://developer.android.com/about/versions/17/changes/bg-audio); `adb shell cmd audio set-enable-hardening enable\|disable\|throw`; `adb dumpsys audio`, logcat `AudioHardening` | G9 |
| V5 | Tauri 2.13 `RunEvent::ActivityRequested`, `ExitRequested` + `api.prevent_exit()`, `WebviewWindowBuilder::activity_id`, no duplicate windows/core, runtime alive after Activity destroy and WebView suspension; cold-start recovery path | [Tauri 2.13 notes](https://tauri.app/blog/tauri-2.13), [Tauri plugin events](https://v2.tauri.app/develop/plugins/), [Tauri mobile plugins](https://v2.tauri.app/develop/plugins/develop-mobile/); Tauri 2.13.1 Android spike | G8, G9 |
| V6 | `START_STICKY` restart semantics for FGS after process kill and Android 12+ background-start rules; null-intent `onStartCommand`; Task Manager Stop / Force stop detection via `ApplicationExitInfo` (`REASON_USER_REQUESTED`); no auto-resume; behaviour after reboot/package update | [Services](https://developer.android.com/develop/background-work/services), [FGS launch](https://developer.android.com/develop/background-work/services/fgs/launch), [User stopping](https://developer.android.com/develop/background-work/services/fgs/handle-user-stopping); `adb shell cmd activity stop-app <pkg>`, kill process via adb, reboot tests | G9 |
| V7 | `cpal`/AAudio inside the Tauri app: AAudio `JavaVM`/`Activity` context initialisation before any CPAL call (`ndk_context`), stream format/sample-rate negotiation, 10-minute stability, underrun/xrun measurement, CPU on phone | [cpal README](https://github.com/RustAudio/cpal), Tauri JNI plugin pattern; G8 benchmark app | G8 |
| V8 | Audio focus bridge Kotlin↔Rust: `AudioAttributes` (`USAGE_MEDIA`/`CONTENT_TYPE_MUSIC`), `AudioFocusRequest` gain/loss callbacks, transient vs permanent loss, ducking, calls/notifications, Android 15 top-app/FGS rule, Android 17 hardening | [Audio focus](https://developer.android.com/media/optimize/audio-focus), [Android 15 changes](https://developer.android.com/about/versions/15/behavior-changes-15), [Android 17 bg audio](https://developer.android.com/about/versions/17/changes/bg-audio); device fault tests | G8, G9 |
| V9 | Bluetooth A2DP routing while locked: connect/disconnect/reconnect, fallback to speaker, route changes, codec latency/absolute volume, whether `BLUETOOTH_CONNECT` is needed for any UI status; cpal output device behaviour on route change | Android audio framework behaviour; real Bluetooth speaker tests in G8 | G8 |
| V10 | Notification behaviour: actions while locked via `PendingIntent.getService`/`getForegroundService`/`getActivity`, immutable flags, notification trampoline rules, `POST_NOTIFICATIONS` denial (Task Manager-only notice), optional MediaStyle/`MediaSession` lock-screen controls and media-session exemption | [Notification permission](https://developer.android.com/develop/ui/views/notifications/notification-permission), [FGS launch](https://developer.android.com/develop/background-work/services/fgs/launch), [Android 12 notification trampoline restrictions](https://developer.android.com/about/versions/12/behavior-changes-12#notification-trampoline); device tests including locked-screen actions | G8, G9 |
| V11 | Locks in practice: `MulticastLock` makes `mdns-sd` work while locked; `WifiLock` necessity/mode; whether `PARTIAL_WAKE_LOCK` is needed; battery cost; release ordering on End party and crash | [MulticastLock](https://developer.android.com/reference/android/net/wifi/WifiManager.MulticastLock), [WifiLock](https://developer.android.com/reference/android/net/wifi/WifiManager.WifiLock), [WakeLock](https://developer.android.com/reference/android/os/PowerManager.WakeLock); device measurements | G8, G9 |
| V12 | OpenTunnel on Android: TLS roots and certificate handling, credential/key storage (app-private vs Keystore), backup exclusion, reconnect on network change/Doze, teardown timing, battery, process-restart behaviour | `006-opentunnel` design + Android storage/backup docs; G9 fault-injection script | G9 |
| V13 | Real-world LAN reachability: phone Wi-Fi vs guest Wi-Fi (AP isolation), phone hotspot fallback (`LocalOnlyHotspot` requires `NEARBY_WIFI_DEVICES`), IP/network change handling, QR LAN-IP URL validity while locked | [Wi-Fi permissions](https://developer.android.com/develop/connectivity/wifi/wifi-permissions), venue/router testing; optional hotspot spike only if chosen | G8, G9 |
| V14 | Android build constraints: NDK 28+/16 KB page-size alignment for Rust + cpal native libraries, min SDK compatibility with Tauri defaults, target/compile SDK 37 support in Tauri 2.13.1 toolchain | [Tauri mobile plugins — 16 KB pages](https://v2.tauri.app/develop/plugins/develop-mobile/#android-16kb-memory-pages), Android 16 KB page docs; build and install on 16 KB devices | G8 |
| V15 | API-provider credentials on the phone (SoundCloud official API, host-configured Invidious): no hardcoded secrets in APK, secure storage, token refresh, network security config (cleartext outbound disabled) | Owning API-provider spec + [Android network security configuration](https://developer.android.com/privacy-and-security/security-config); review before implementation | pre-G8 / provider spec |

## 13. Open questions and decisions

| # | Question | Why it matters | Next action / owner |
|---|---|---|---|
| Q1 | Approve the **parity contract** (Android background is not a reduced mode) and the desktop tray/background-window work it implies | It changes `apps/master` desktop scope and makes G8–G10 release-blocking | Owner decision on this document; then ADR for tray/background lifeline and gate registration in `docs/m0-gates.md` |
| Q2 | Is `mediaPlayback\|specialUse` acceptable to Google Play for a party host, or does policy require another type/justification? | If rejected, FGS coverage of server/tunnel while paused is at risk; parity would require redesign | V1 spike + Play policy review before 004/005 implementation |
| Q3 | Battery-optimisation stance: rely on FGS only, show settings deep-link in Party mode, or (if policy allows) request exemption for "core function adversely affected"? | Direct requests are policy-restricted; Doze network suspension could break parity if not solved | G8/G9 Doze evidence, then owner + Play policy decision |
| Q4 | Is `targetSdk 37` the release target (with `ACCESS_LOCAL_NETWORK` runtime flow) or is `36` a temporary start? | Gate criteria, Tauri/AGP support, permission UX | Confirm with Tauri 2.13.1 toolchain spike (V14/V2); record decision |
| Q5 | Pause semantics: keep server, tunnel, mDNS and sessions alive while `Paused` (proposed) and only pause audio? | Needed for parity and for FGS type rationale; affects guest UX ("party paused") | Owner confirm; implement same semantics on desktop |
| Q6 | Audio-focus policy: auto-resume after transient focus loss only if playback was active and not user-paused; never auto-resume after permanent loss or process death | Guest-visible behaviour must be identical on both platforms | Confirm policy in `party-audio`/`party-node` spec and parity tests |
| Q7 | Notification End party confirmation UX and whether lock-screen `MediaSession` controls are in MVP or follow-up | Destructive action safety; lock-screen controls may improve background UX but add Kotlin media-session integration | UX decision + V10 spike; follow-up spec if accepted |
| Q8 | `minSdk 26` acceptance (Android 8.0) and device matrix for G8/G9 | cpal AAudio requires API 26; older devices excluded | Owner confirm; freeze device matrix before gate runs |
| Q9 | Hotspot fallback (phone as Wi-Fi AP) for venues with client isolation | Could rescue LAN guest join without a tunnel, but needs `NEARBY_WIFI_DEVICES` and extra UX | Defer unless G9 field testing shows LAN isolation is common; spike after MVP gates |

## 14. Sources

Official sources verified on 2026-12-25:

- Android 10 W^X (execution from writable app home forbidden):
  <https://developer.android.com/about/versions/10/behavior-changes-10>
- Android 12 behavior changes (background FGS start restrictions, `PendingIntent` mutability,
  notification trampoline restrictions, backup/D2D rules):
  <https://developer.android.com/about/versions/12/behavior-changes-12>
- Android 14 behavior changes (FGS types required):
  <https://developer.android.com/about/versions/14/behavior-changes-14>
- Android 15 behavior changes (dataSync timeout, audio focus top-app/FGS rule, BOOT_COMPLETED FGS restrictions):
  <https://developer.android.com/about/versions/15/behavior-changes-15>
- Android 16 behavior changes (Local Network Permission plan, FGS/job quotas, edge-to-edge):
  <https://developer.android.com/about/versions/16/behavior-changes-16>
- Android 17 behavior changes (`ACCESS_LOCAL_NETWORK`, background audio hardening, CT default):
  <https://developer.android.com/about/versions/17/behavior-changes-17>
- Android 17 background audio hardening:
  <https://developer.android.com/about/versions/17/changes/bg-audio>
- Local network permission (Android 16/17 enforcement, inbound/outbound/multicast rules, `ACCESS_LOCAL_NETWORK`):
  <https://developer.android.com/privacy-and-security/local-network-permission>
- Foreground services overview, changes, types, launch, declare, timeouts, background-start restrictions, user stopping:
  <https://developer.android.com/develop/background-work/services/fgs> ·
  <https://developer.android.com/develop/background-work/services/fgs/changes> ·
  <https://developer.android.com/develop/background-work/services/fg-service-types> ·
  <https://developer.android.com/develop/background-work/services/fgs/launch> ·
  <https://developer.android.com/develop/background-work/services/fgs/declare> ·
  <https://developer.android.com/develop/background-work/services/fgs/timeout> ·
  <https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start> ·
  <https://developer.android.com/develop/background-work/services/fgs/handle-user-stopping>
- Services overview (`START_STICKY`, `exported=false`, process/main-thread model, foreground rarely killed):
  <https://developer.android.com/develop/background-work/services>
- Doze and App Standby (restrictions, testing, battery-optimisation exemption policy):
  <https://developer.android.com/training/monitoring-device-state/doze-standby>
- Notification runtime permission (`POST_NOTIFICATIONS`, FGS/Task Manager behaviour, media-session exemption):
  <https://developer.android.com/develop/ui/views/notifications/notification-permission>
- Audio focus and Android 15/17 requirements:
  <https://developer.android.com/media/optimize/audio-focus>
- `WifiManager.MulticastLock`, `WifiManager.WifiLock`, `PowerManager.WakeLock`:
  <https://developer.android.com/reference/android/net/wifi/WifiManager.MulticastLock> ·
  <https://developer.android.com/reference/android/net/wifi/WifiManager.WifiLock> ·
  <https://developer.android.com/reference/android/os/PowerManager.WakeLock>
- Wi-Fi permissions (`NEARBY_WIFI_DEVICES`, `neverForLocation`):
  <https://developer.android.com/develop/connectivity/wifi/wifi-permissions>
- Tauri 2.13 release notes (`RunEvent::ActivityRequested`, `activity_id`):
  <https://tauri.app/blog/tauri-2.13>
- Tauri plugin lifecycle (`on_event`, `ExitRequested` + `prevent_exit`):
  <https://v2.tauri.app/develop/plugins/>
- Tauri mobile plugin development (Kotlin `@TauriPlugin`/`@Command`, JNI calls to Rust while WebView suspended, plugin permissions, Android 16 KB pages):
  <https://v2.tauri.app/develop/plugins/develop-mobile/>
- cpal README (Android AAudio backend, API 26 minimum, `ndk_context` requirement, iOS CoreAudio):
  <https://github.com/RustAudio/cpal>
- rodio README (playback via cpal, Symphonia decoding):
  <https://github.com/RustAudio/rodio>

Project-internal references: [Constitution](../.specify/memory/constitution.md),
[architecture.md](architecture.md), [ADR 0001](adr/0001-foundation-decisions.md),
[M0 gates](m0-gates.md), `specs/001-core-fair-queue`, `specs/002-toolchain-manager`.
