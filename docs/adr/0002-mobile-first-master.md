# ADR 0002: Mobile-First Master, Self-Contained Desktop and Android Masters, and Strict Feature Parity

- **Status**: Proposed
- **Date**: 2026-12-25
- **Scope**: MVP platform scope (desktop + Android Masters, iOS deferred), self-contained Master topology (no Resolver), Android background party continuation, strict desktop/Android functional parity, shared provider strategy, and mobile go/no-go gates G8–G11
- **Related**: [Constitution](../../.specify/memory/constitution.md) · [ADR 0001](0001-foundation-decisions.md) · [Architecture](../architecture.md) · [M0 gates](../m0-gates.md) · [Mobile constraints](../mobile-constraints.md) · [Toolchain manager spec](../../specs/002-toolchain-manager/spec.md)

## Context

The validated architecture in [ADR 0001](0001-foundation-decisions.md) assumed a single **desktop Master** (Tauri 2 on Linux, Windows and macOS) that owns party state, plays audio, runs the guest web server, OpenTunnel, mDNS and the managed media toolchain (`party-toolchain`: downloaded and executed `yt-dlp`, Deno, FFmpeg and rhythm models).

The product owner has stated that the Master app is often a **phone connected to a Bluetooth speaker**, not a laptop or desktop. The owner has finalised the following decisions (2026-12-25):

1. **No Resolver companion in the MVP.** The Master is self-contained on every supported platform. There is no second party-player device required to resolve media, analyse tracks or cache audio.
2. **Platform targets for the MVP: desktop + Android.** iOS is deferred (see [Deferred iOS](#deferred-ios)).
3. **Platform baseline stated by the owner**:
   - Desktop Master: managed `party-toolchain` (`yt-dlp`, Deno, FFmpeg, models) **plus** optional API providers.
   - Android Master: **API-only providers** (host-configured Invidious instance, preferably self-hosted; SoundCloud official API with OAuth 2.1 PKCE; pure-Rust extractors only as experimental) because `yt-dlp`/Deno/FFmpeg binaries cannot execute on Android (W^X, see [D3](#d3--why-the-managed-toolchain-cannot-run-as-is-on-phones)).
4. **Robust background is required from the MVP on Android**: a foreground service with notification keeps the guest web server (axum), OpenTunnel, playback and mDNS alive while the screen is locked. Desktop keeps the party alive when minimised/backgrounded (tray/background, keep-awake).
5. **Strict functional parity is a first-class requirement**: there must be **no feature difference** between desktop and Android Masters. Both implement the same feature set (guest web, QR, fair queue, votes, lobby, Auto-DJ, loudness, offline cache/prefetch, providers, OpenTunnel, mDNS, read-only kiosk display, background party continuation). Platform differences are limited to OS integration and implementation and must never reduce features.

Decisions 3 and 5 interact: a desktop-only `yt-dlp` provider would give desktop capabilities that Android cannot offer, which violates parity. The provider strategy must therefore be **identical on desktop and Android**, and the choice between the two parity-safe strategies is recorded as an explicit open decision in [D5](#d5--open-decision-shared-provider-strategy-owner-decision-pending).

The constitution currently says "Platform scope: desktop Master (Linux, Windows, macOS)" and describes the managed toolchain as the app's media toolchain. Acceptance of this ADR requires a constitution amendment (see [Consequences](#consequences)).

## Decisions

### D1 — Self-contained Masters; no Resolver in the MVP

**Decision**: Every supported Master is self-contained: it owns party state, fair scheduling, votes, lobby, audit, guest web server, WebSocket events, media resolution, playback, Auto-DJ execution, OpenTunnel, mDNS, the Host UI, read-only kiosk display and the offline cache. There is no Resolver companion device or service in the MVP.

- **Desktop Master** (Linux, Windows, macOS): Tauri 2 desktop app; managed `party-toolchain` for executable media tools plus optional API providers; keeps the party alive when minimised/backgrounded (tray/background, keep-awake).
- **Android Master**: Tauri 2 Android app (cpal 0.18.2 AAudio requires Android 8.0 / API 26 or later; exact `minSdk` to be verified in the mobile shell spike); no executables downloaded or executed; API-only providers under the shared provider strategy; foreground service + notification for background party continuation.
- **iOS Master**: deferred, not part of the MVP.

**Why**: The phone is the device that is physically connected to the speaker at most parties, so requiring a second computer would make the product unusable for the primary scenario. A companion Resolver adds pairing, discovery, authentication, network reachability and troubleshooting to every party; eliminating it keeps the product local-first and zero-setup beyond installing the Master app.

**Consequences**:

- Party state, fairness, audio and resolution stay on one device; the single-authority principle (Constitution I) is preserved without protocol delegation to a second role.
- Heavy media extraction, loudness measurement, BeatGrid analysis, decoding and prefetch run on the Master device. On Android this must be implemented without executable toolchain binaries; CPU, thermal and battery budgets become mobile release gates (G8, G10).
- Offline cache/prefetch/cache-only mode must work on both desktop and Android with bounded storage; there is no second device to hold a canonical cache.
- Troubleshooting is simpler (one device, one log set), but a phone Master is exposed to mobile OS lifecycle limits (foreground service, local network permission, battery management), covered by G9 and G11.
- Existing desktop all-in-one behaviour remains supported; no desktop installation loses capabilities.

### D2 — Strict functional parity between desktop and Android Masters

**Decision**: Strict functional parity is a first-class, release-blocking decision for the MVP. Desktop and Android Masters MUST implement the same feature set and observable behaviour:

- guest web app, QR join, sessions, fair queue, current-track-only skip votes, lobby/moderation, audit trail;
- Auto-DJ (all transition candidates, deterministic scoring and `FadeOutIn` fallback), loudness normalisation (static gain, true-peak guard, no dynamic compression), always-faded starts/stops;
- search, resolve, playback, offline cache, prefetch of the next 2 tracks, cache-only mode;
- shared provider strategy (same providers and capabilities on both platforms; see D5);
- OpenTunnel, mDNS advertisement, read-only kiosk display;
- Host controls, Party Doctor diagnostics, background party continuation (Android foreground service; desktop tray/background and keep-awake).

**Allowed differences** are limited to OS integration and implementation details: native foreground service on Android versus tray/keep-awake on desktop; managed `party-toolchain` binaries on desktop versus embedded/native libraries and API providers on Android; JNI/AAudio/CoreAudio wiring; storage paths; notification/tray UX; second-screen presentation mechanism for the kiosk display. These differences must not change feature availability, semantics, fairness rules, audio rules, protocol contracts or guest-visible behaviour.

**How parity is enforced**:

- The cross-platform feature matrix in [docs/mobile-constraints.md](../mobile-constraints.md) is part of release-hardening: every listed feature must have dated evidence on a desktop Master and an Android Master.
- Gates G8–G11 measure the Android implementations against the same thresholds and golden vectors as their desktop counterparts; the real-device soak test (Constitution VI) runs on both platforms.
- A platform-specific bug, missing feature or reduced fallback is a release blocker. A fallback may change the implementation (for example an alternative audio bridge), never the feature set. If a platform limit appears to prevent parity, it goes to the project owner for an explicit scope decision; it is not silently absorbed.
- "Desktop-only" or "Android-only" features, provider advantages or diagnostics are not allowed in the MVP.

### D3 — Why the managed toolchain cannot run as-is on phones

The existing `party-toolchain` model downloads executables into a per-user writable directory, verifies them, smoke-tests them and executes them. This model is incompatible with Android and iOS platform rules.

| Platform restriction | Official source | Effect on the managed toolchain |
|---|---|---|
| Android 10+ (API 29+) removes execute permission for the writable app home directory (W^X): untrusted apps cannot invoke `execve()` on files in their home directory; apps should load only binary code embedded in the APK. | [Android 10 behavior changes for apps targeting API 29+](https://developer.android.com/about/versions/10/behavior-changes-10) | `party-toolchain` cannot download `yt-dlp`, Deno or FFmpeg into app storage and execute them. Downloaded executables are not a supported delivery path on Android. |
| Android uses bionic libc and its linker; `/system/lib/libc.so`, `libm.so`, `libdl.so` and `/system/bin/linker` are symlinks into APEX runtime paths; shared objects with text relocations are rejected; system executable segments are mapped execute-only. | [Android 10 behavior changes for all apps](https://developer.android.com/about/versions/10/behavior-changes-all) | The `yt-dlp_linux_*` standalone builds are Linux glibc/PyInstaller executables, not Android bionic executables. Moving them into the APK as native libraries would still not make glibc binaries run; any embedded native component must be built against the Android NDK/bionic. The toolchain manifest targets desktop triples only (spec 002 FR-002). |
| iOS App Review Guideline 2.5.2: apps should be self-contained in their bundles, may not read or write data outside the designated container area, nor download, install or execute code that introduces or changes features or functionality of the app. | [Apple App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/) | A managed toolchain that downloads and executes `yt-dlp`, Deno or FFmpeg at runtime is prohibited on iOS. iOS is deferred from the MVP. |
| iOS App Review Guideline 5.2.3: apps should not save, convert or download media from third-party sources (such as YouTube or SoundCloud) without explicit authorisation from those sources. | [Apple App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/) | Even an embedded downloader carries App Review risk on iOS. This is part of why iOS is deferred; any post-MVP iOS design needs a compliance review. |

**Decision**: `party-toolchain` remains a **desktop-side implementation** of the desktop Master. Android never downloads or executes binaries into writable storage. Android capabilities that depend on media analysis (loudness, BeatGrid/intro cues) are implemented as embedded native code/data in the app package with the same outputs and contracts as the desktop path. Because provider capability must be identical on both platforms, desktop `yt-dlp` is **not parity-safe** as a differentiating provider (see D5).

### D4 — Platform implementation baseline (MVP)

The table below records the current implementation baseline. Where a cell says "shared provider strategy", the concrete providers depend on open decision D5; the feature set does not.

| Concern | Desktop Master | Android Master | Parity rule |
|---|---|---|---|
| Shell | Tauri 2 desktop (Linux, Windows, macOS) | Tauri 2 Android (API 26+; verify `minSdk` in spike) | Same Host UI features; OS integration differs |
| Party authority, fairness, votes, lobby, audit, Auto-DJ Director | `party-core` + `party-node` + SQLite WAL | Same crates + SQLite WAL in app-internal storage | Identical semantics and persistence |
| Guest server and events | `party-server` axum HTTP + WebSocket, embedded guest SPA | Same axum server on the phone's LAN address; kept alive by foreground service | Identical session, CSP, rate-limit and guest UX behaviour |
| Playback | `party-audio` (rodio 0.23, cpal 0.18.2, symphonia, biquad) | Same crates; cpal AAudio backend (API 26+); JNI `ndk_context` init required | Identical fades, static gain, transitions, Auto-DJ execution |
| Media analysis | Loudness and BeatGrid via desktop path (`FFmpeg ebur128` / beat-this models); shared Rust contracts | No FFmpeg binary: pure-Rust loudness/analysis and models embedded as data assets (not executables) | Same `Loudness`/`BeatGrid` semantics, thresholds and golden vectors |
| Providers | Managed `yt-dlp` toolchain + optional API providers (owner baseline); final provider strategy pending D5 | API-only providers: host-configured Invidious (preferably self-hosted), SoundCloud official API OAuth 2.1 PKCE, pure-Rust extractors experimental only (owner baseline); final provider strategy pending D5 | Provider set and capabilities MUST be identical; desktop-only yt-dlp is not parity-safe |
| Offline cache/prefetch/cache-only | Bounded local cache, prefetch next 2 tracks, cache-only mode | Same behaviour with mobile byte budgets in app-internal storage | Identical user-visible behaviour and eviction semantics |
| OpenTunnel | Opt-in HTTPS + WSS, explicit Host consent, visible indicator, teardown | Same, running while foreground service keeps process alive | Identical consent, security and teardown behaviour |
| mDNS | Optional `_partyplayer._tcp.local.`, TXT `v=1,id,name` | Same, with Android multicast/local-network permissions | Same discovery semantics and fallback to QR IP/tunnel |
| Kiosk display | Existing read-only kiosk display (second window/screen) | Read-only kiosk display required; presentation mechanism (external display/cast or in-app read-only kiosk mode) is an implementation spike | Feature present on both; no reduced variant |
| Background continuation | Party continues when window is minimised/hidden to tray; keep-awake during party; explicit quit stops/tears down | Foreground service + persistent notification keeps guest server, OpenTunnel, playback and mDNS alive while screen is locked | Party survives backgrounding on both; OS mechanism differs |
| Local network permissions | OS firewall prompts only (unchanged) | Runtime permissions and local-network permission (Android 17/API 37+), multicast lock, cleartext policy for self-hosted Invidious if HTTP | Guest join, mDNS and provider access must work on both |
| Diagnostics | Party Doctor + redacted export | Same features; logs must record foreground-service/permission state | Same diagnostics feature set |

**Implementation notes**:

- **cpal on mobile**: cpal 0.18.2 supports Android AAudio (minimum Android 8.0 / API 26) and iOS CoreAudio; rodio 0.23 playback uses cpal 0.18.2 ([cpal README](https://github.com/RustAudio/cpal), [rodio v0.23.0 Cargo.toml](https://github.com/RustAudio/rodio/blob/v0.23.0/Cargo.toml)). CPAL embedded outside `cargo-apk` (as in Tauri) needs `ndk_context::initialize_android_context(vm_ptr, activity_ptr)` set from JNI before any CPAL call. Exact wiring and lifecycle across activity destruction/recreation are a G8/G9 spike.
- **Tauri mobile**: Tauri 2 supports `tauri android dev` and `tauri ios dev` ([Tauri develop docs](https://v2.tauri.app/develop/)). Android builds require Android Studio, Android SDK/NDK, Java and Rust Android targets; iOS requires macOS and Xcode ([Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)). The current Linux aarch64 headless environment has neither Android SDK/Studio nor macOS/Xcode and no physical devices, so no mobile build or device test has been executed yet; all mobile gates are pending.
- **Foreground service**: Tauri 2.13 adds `RunEvent::ActivityRequested` on Android for the case where a foreground service kept the process alive after activities were destroyed and the system creates a new windowless activity; `activity_id` can attach a new window ([Tauri 2.13 announcement](https://v2.tauri.app/blog/tauri-2.13/)). This helps reattach the UI but does **not** itself provide a foreground service or an audio background service. The Android Master requires a native Kotlin foreground service plus a Tauri plugin/native bridge (G9 spike).
- **Kiosk on Android**: The read-only kiosk display is a parity feature. How it is presented on Android (external display, casting, or in-app read-only kiosk mode) is an implementation spike; absence of a second screen must not remove the feature.

### D5 — Open decision: shared provider strategy (owner decision pending)

Because strict parity forbids platform-specific provider capability, and `yt-dlp` binaries cannot execute on Android, the provider strategy is an **explicit open decision**. The two parity-safe candidates are:

| Option | Description | Parity | Main trade-offs | Next action |
|---|---|---|---|---|
| **A. API-only shared providers** | Both desktop and Android use the same API providers: host-configured Invidious (preferably self-hosted; health-checked, fallback, no public instance rotation), SoundCloud official API with OAuth 2.1 PKCE, and pure-Rust extractors as experimental only. | Parity-safe by construction | No `yt-dlp` coverage of YouTube/SoundCloud URL extraction; depends on a host-configured Invidious instance and SoundCloud API credentials/quota; OAuth token lifecycle (about 1 h access tokens, single-use refresh tokens) must be handled. Desktop `party-toolchain` provider role would be retired from party flows or reduced to an opt-in experiment that does not change capabilities; owner must decide its fate. | Prototype shared API-only provider stack on desktop + Android in G10; measure G1 corpus success and p95 latency; record owner decision as an ADR amendment. |
| **B. Embedded cross-platform extractor** | Both platforms embed the same extractor implementation in the app package (Rust/native code compiled for desktop and Android NDK/bionic; no runtime-downloaded executables). Pure-Rust extractors may be the starting point. | Parity-safe in principle, pending proof | Requires proving Android execution/permit compliance (embedded in APK, no downloaded code), extraction coverage, maintenance burden and licences; might still not match `yt-dlp` coverage. Desktop managed `party-toolchain` may remain only for implementation details that do not change observable features. | Spike an embedded extractor against the G1 corpus on desktop + Android in G10; assess APK size, CPU and update cadence; record owner decision as an ADR amendment. |
| **C. Desktop `yt-dlp` + Android API-only (split)** | The platform baseline stated in owner decision 3 taken as the final provider design: desktop keeps `yt-dlp`, Android uses API-only providers. | **NOT parity-safe** | Desktop can resolve sources Android cannot (and vice versa); this directly contradicts strict functional parity and would require an explicit owner decision to relax parity. | Not eligible for MVP under D2. Desktop `yt-dlp` must not be exposed as a desktop-only capability. |

**Decision**: No provider strategy is finalised by this ADR. Until the owner chooses in a written amendment:

- Both platforms expose the same provider interface and the same provider set/capability contract; no provider is enabled on only one platform.
- `party-toolchain`/`yt-dlp` on desktop is an implementation artefact only and is **not parity-safe** as the provider baseline; it may not be relied upon for desktop-only features or acceptance evidence.
- The open decision must be closed through G10 before provider-dependent work is declared complete. This is not a placeholder: G10 defines the measurement harness, corpus and decision record.

**SoundCloud official API constraint** (from [SoundCloud API guide](https://developers.soundcloud.com/docs)): OAuth 2.1 with mandatory PKCE (`code_challenge_method=S256`), authorization-code flow via browser redirect; access tokens expire in about 1 hour and refresh tokens are single-use, so token refresh must be serialised and tokens stored in OS-protected secure storage. Invidious is host-configured, off by default, preferably self-hosted ([Invidious documentation](https://docs.invidious.io/)), health-checked and never rotated across public instances (Constitution IV).

### D6 — Background party continuation

**Decision**:

- **Android (MVP requirement)**: While a party is active, the Master runs an Android foreground service with a persistent notification so that the guest web server (axum), OpenTunnel, playback and mDNS advertisement remain alive while the screen is locked or the app is not in the foreground. The service is started while the app is in the foreground (party start or first playback), stopped at party end or explicit Host quit, and accompanied by a Tauri native bridge and a Kotlin service. `RunEvent::ActivityRequested` is used to reattach the UI activity without losing party state.
- **Desktop (MVP requirement)**: Closing the Host window while a party is active hides it to the system tray/background instead of quitting; playback, guest server, OpenTunnel and mDNS continue; the existing keep-awake behaviour prevents sleep during parties; an explicit Quit/Stop party action tears everything down (including OpenTunnel and mDNS).

**Verified platform facts** (official Android documentation):

- A foreground service must declare a type; for background audio playback the type is `mediaPlayback`, declared as `android:foregroundServiceType="mediaPlayback"` with permission `FOREGROUND_SERVICE_MEDIA_PLAYBACK` and `FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK` passed to `startForeground()`. It has no runtime prerequisites, and apps targeting Android 15 or higher cannot start a media playback foreground service from a `BOOT_COMPLETED` receiver ([foreground service types](https://developer.android.com/develop/background-work/services/fgs/service-types)).
- Apps targeting Android 8.0+ are subject to background execution limits; idle apps have limited access to background services, while foreground services are exempt from those limits but must be visible to the user ([background execution limits](https://developer.android.com/about/versions/oreo/background), [foreground services overview](https://developer.android.com/develop/background-work/services/fgs)).
- Starting foreground services from the background is restricted; the app must start its foreground service while in the foreground, which matches party start ([foreground service launch restrictions](https://developer.android.com/develop/background-work/services/fgs/launch)).
- Android 13+ requires the `POST_NOTIFICATIONS` runtime permission to show notifications; the foreground-service notification is how the user sees and stops the running party ([notification permission](https://developer.android.com/develop/ui/views/notifications/notification-permission)).
- Android 17 (API 37+) enforces local network protections for apps targeting API 37+: `ACCESS_LOCAL_NETWORK` must be declared and requested at runtime, and local network access is blocked by default ([local network permission](https://developer.android.com/privacy-and-security/local-network-permission)).
- Doze/App Standby can defer background CPU and network work when the device is idle; long-running screen-locked parties must be tested under real conditions ([Doze and App Standby](https://developer.android.com/training/monitoring-device-state/doze-standby)).

**Unverified items for spike (G9)**:

- Foreground service type strategy while a party is active but audio is paused or between tracks (for example whether `mediaPlayback` alone is accepted/policy-compliant for the whole party session, or whether another type/combination is required by Android 14+ and Google Play policy). The spike must verify the exact manifest, permission and `startForeground` requirements against official docs and Play policy and record the result.
- Whether mDNS multicast continues under the foreground service on real devices (Android multicast lock, Wi-Fi sleep) and whether OpenTunnel survives Wi-Fi/cellular transitions and Doze.
- OEM battery-management behaviour (aggressive process killers) on representative devices; user guidance/preflight if an OEM requires battery-optimisation exemption.
- Re-initialisation of CPAL/JNI context and party state when the activity is destroyed and recreated while the service keeps the process alive.
- Desktop tray/background behaviour per OS (Linux, Windows, macOS) while minimised and when the display sleeps.

### D7 — Android local network, permissions and discovery

**Decision**: The Android Master requests the permissions needed for a full LAN party at party start with user-visible rationale: network access, foreground service + notification, multicast/Wi-Fi state for optional mDNS, and local network access (`ACCESS_LOCAL_NETWORK` on Android 17/API 37+ targets). Denial must produce actionable preflight guidance and must not silently break the party: LAN host discovery and LAN joining are OS-permission dependent, while the OpenTunnel route remains available when the user declines local network access and has internet. mDNS remains optional as in ADR 0001; the QR code primary URL stays tunnel when active, otherwise LAN IP.

**Spike (G11)**: verify Android 16/17 permission behaviour, target SDK requirements from Google Play, multicast lock requirements for `mdns-sd`, cleartext policy for a host-configured HTTP Invidious instance (prefer HTTPS), and QR LAN join with permission granted and denied.

### D8 — Proposed mobile go/no-go gates G8–G11

These gates are proposed for addition to [docs/m0-gates.md](../m0-gates.md) once this ADR is accepted (the register is a shared M0 document and is not edited by this branch). They follow the same rules as G1–G7: a gate is never passed without dated evidence; all four are **pending** because the current Linux aarch64 headless environment has no Android SDK/Studio, no macOS/Xcode and no physical devices.

| ID | Gate | Owner | Method / evidence | Pass threshold | Fallback if failed | Status | Next action |
|---|---|---|---|---|---|---|---|
| G8 | Android playback through cpal/AAudio to Bluetooth with screen on and off, including parity of audio pipeline | 004-playback-engine + mobile shell | On at least two physical Android devices (one near API 26 minimum and one on the current Android release) connected to a Bluetooth speaker: decode Opus/AAC/FLAC; play 30 min with screen on and 30 min with screen locked; run fades (1.5 s in, 2 s out), static loudness gain and Auto-DJ transitions; force route changes and audio-focus interruptions (call/notification); record xruns/dropouts, audio-thread CPU, battery/thermal state, and compare loudness/BeatGrid/transition golden vectors with desktop outputs. | No audible dropouts over 30 min screen-off Bluetooth playback; Opus/AAC/FLAC pass; audio-thread CPU <= 25% of one core average (aligned with G2); fades and static gain match golden renders; interruption/route change recovers with safety fade within 2 s and no blast; loudness/Auto-DJ outputs match desktop golden vectors within the tolerance defined in 003/004 specs. | Change only the implementation behind the `party-audio` interface (for example Android native audio bridge or libmpv backend) and re-run G8; the feature set must not be reduced. If no implementation passes on Android, escalate to the project owner as a parity blocker. | `pending` | Provision an Android build machine (Android Studio, SDK, NDK, Java, Rust Android targets), two physical devices and a Bluetooth speaker; build the spike harness in 004-playback-engine/mobile shell and record raw logs plus hardware/OS in the evidence log. |
| G9 | Background party continuation: Android foreground service (guest server, OpenTunnel, playback, mDNS alive while locked) and desktop minimised/tray continuation | mobile shell + 005-guest-web + 006-opentunnel + lan-discovery + 004-playback-engine | Android: start a 2 h simulated party, lock the screen, run with foreground service + notification, guests join by QR over LAN and (in a second run) OpenTunnel, propose and vote throughout; repeat on charger and battery; inspect service state, process survival, mDNS, tunnel teardown and guest event delivery. Desktop: run the same 2 h party with the Host window minimised/hidden to tray and display sleep prevented by keep-awake; verify playback, guest server, tunnel and mDNS continue and explicit Quit tears down. | Android: guest server, playback, OpenTunnel and mDNS remain alive for the full 2 h with screen locked on both charger and battery runs on target devices; no OS kill; >= 99.9% event delivery; reconnect within 5 s after a short network drop; tunnel/LAN endpoints refuse connections within 10 s of party end; foreground-service notification is visible and stops the party. Desktop: same 2 h continuation when minimised/tray; explicit Quit tears down all endpoints within 10 s. | Fix the implementation (foreground-service type/notification/OEM guidance/native bridge; desktop tray handling) and re-run. If an OS limit prevents the required background behaviour, escalate to the project owner; an emergency powered screen-on mode may be documented for diagnosis but does not pass or replace the gate. | `pending` | Add native Android foreground service + notification spike and desktop tray/minimised spike; provision devices, charger, LAN and tunnel; run the 2 h harness and attach logs/metrics. |
| G10 | Shared provider strategy decision, provider parity, on-device analysis/cache/kiosk parity | 003-media-resolver + product owner | Evaluate options A and B from D5 on the same >= 30-track corpus (YouTube + SoundCloud, no cookies/accounts) on desktop and Android with the identical shared provider set; measure resolve success and p95 latency, Invidious self-hosted health/fallback, SoundCloud OAuth 2.1 PKCE login/refresh/single-use refresh handling/token storage/revocation/offline behaviour; run loudness, BeatGrid, Auto-DJ, cache/prefetch/cache-only and read-only kiosk display on both platforms; record the owner decision as an ADR amendment. | One parity-safe strategy (A or B) selected and recorded; >= 90% of corpus resolves on first attempt on both desktop and Android with the same provider strategy; p95 resolve-to-first-audio <= 15 s; zero cookie/account use (SoundCloud OAuth is the authorised API path); unauthenticated/invalid provider requests rejected; offline cache-only playback works for cached tracks on both; loudness/BeatGrid/Auto-DJ golden parity; kiosk display feature works on both; cross-platform feature matrix 100% covered. | If option A misses coverage, evaluate option B; if neither meets the threshold, the project owner decides scope before provider work is accepted. Desktop-only `yt-dlp` is not an acceptable fallback. | `pending` | Build the G1-style corpus harness and OAuth/Invidious test accounts in 003-media-resolver; provision Android build machine and devices; run both candidates and record results plus the decision amendment. |
| G11 | Android local network permission, mDNS, QR LAN join and host ingress while backgrounded | lan-discovery + 005-guest-web + mobile shell | On a physical Android device targeting API 37 (Android 17) plus a device near API 26: request and grant/deny `ACCESS_LOCAL_NETWORK`, notification and multicast-related permissions; advertise `_partyplayer._tcp.local.` and resolve from another LAN host; host receives guest HTTP/WS connections via QR LAN IP with screen on and locked; verify denial path and OpenTunnel fallback. | After one runtime grant, mDNS advertises and resolves on LAN within 3 s with TXT only `v=1,id,name`; QR LAN join reaches the guest server and exchanges a session while the Host screen is locked; denial shows clear preflight guidance and OpenTunnel join still works; no crash or silent failure on API 26 or API 37 permission models. | Rework permission onboarding/preflight and multicast handling; if LAN permission is denied, keep OpenTunnel join as the documented path (OS user choice, not a feature difference); `.local` remains optional and hidden on failure. | `pending` | Provision API 37 target/device (or emulator for permission flow plus physical device for LAN), a LAN peer and tunnel; implement lan-discovery on Android and run the script, recording per-device results. Post-MVP iOS repeats this gate on iOS (deferred). |

**Gate dependencies**: G8 and G9 require the Tauri Android shell and native bridge spike; G10 requires the provider harness; G11 requires `lan-discovery` and the guest server on Android. G2/G3/G4/G6/G7 remain pending in the M0 register and their desktop evidence still applies; Android counterparts are covered by G8–G11.

## Consequences

- **Positive**:
  - The phone connected to a Bluetooth speaker is a complete, standalone Master; no second computer is required.
  - Desktop and Android expose exactly the same feature set, so guest UX, fairness, audio rules and docs stay single-track.
  - Single-device authority keeps the trust boundary simple; there is no Master–Resolver protocol, pairing or second attack surface.
  - Offline cache/prefetch/cache-only remains available on the Master itself.
- **Negative / accepted costs**:
  - Android must implement without downloaded executables: native loudness/BeatGrid analysis, embedded model data, API provider clients with OAuth PKCE and secure token storage, plus a native foreground service and JNI audio wiring. This is significant native work (G8–G11).
  - No `yt-dlp` on Android creates a hard provider-strategy decision (D5): either API-only shared providers on both platforms (retiring or demoting desktop `yt-dlp` provider role) or an embedded cross-platform extractor on both. The split baseline is not parity-safe; the decision is a gating risk for provider-dependent specs.
  - Android background execution, local network permissions and OEM battery policies can kill or isolate the party; G9/G11 must pass with evidence and fallbacks may not remove features.
  - Mobile CPU/thermal/battery budgets must be measured; analysis and prefetch scheduling may need to be conservative without reducing features or audio quality.
  - The current environment cannot build or test Android; mobile work needs Android SDK/Studio tooling, physical devices and a Bluetooth speaker, and desktop tray tests need a real desktop session.
  - iOS is deferred: the app will not be available on iOS in the MVP, and App Review 2.5.2/5.2.3 constraints remain documented for a post-MVP decision.
  - Constitution amendment required before acceptance: platform scope becomes desktop + Android (iOS deferred); Principle IV must state that the managed executable toolchain applies only where the OS permits it (desktop) while Android uses embedded/signed code and data with verified/API-based media paths; parity and background continuation become explicit constraints. Governance follows the constitution's amendment process with project-owner approval.
- **Trade-offs accepted**: larger Android native surface and slower provider coverage on Android are accepted in exchange for standalone phone operation and identical features; desktop all-in-one remains the reference implementation and CI/development platform.

## Deferred iOS

iOS is **not** an MVP target. Reasons: Guideline 2.5.2 prohibits downloading and executing code that changes app features (ruling out the managed toolchain and any runtime-downloaded runtime), Guideline 5.2.3 creates App Review risk for third-party media downloading, and background execution requires purpose-bound background audio mode plus native `AVAudioSession` work. These constraints are catalogued in [docs/mobile-constraints.md](../mobile-constraints.md) so a post-MVP iOS decision starts from verified facts. Any iOS work requires a new or amended ADR covering platform compliance, provider strategy and local-network/background behaviour.

## Alternatives considered

1. **Keep desktop-only Master (ADR 0001 status quo)**: rejected because the product owner states the Master is often a phone connected to a Bluetooth speaker. Desktop remains a supported Master, not the only one.
2. **Resolver companion split (Master/Player + Resolver)**: considered and rejected for the MVP. It would solve toolchain placement and offload analysis, but adds a second device, pairing/discovery/auth protocol, network dependency and support burden for every party, and conflicts with the owner's "no Resolver companion in the MVP" decision. Revisit only via a new ADR if on-device mobile budgets prove unworkable.
3. **Run managed `yt-dlp`/Deno/FFmpeg as-is on Android**: rejected: Android 10+ W^X forbids executing downloaded files from app home, the Linux glibc binaries are not Android bionic executables, and the manifest has no mobile targets (D3).
4. **Ship desktop `yt-dlp` + Android API-only providers (option C)**: rejected under strict parity because it gives desktop capabilities Android lacks; only an explicit owner decision to relax parity could revive it. Recorded in D5 as not parity-safe.
5. **Bundled native binaries inside the APK (jniLibs/native libs)**: not a drop-in fix; Android code must be NDK/bionic-compatible and embedded in the APK. Only relevant if option B (embedded cross-platform extractor) is chosen, and still subject to G10 coverage/compliance spikes.
6. **Phone as a pure remote control for a desktop player**: rejected; it does not deliver the phone-to-Bluetooth-speaker Master scenario.
7. **iOS in the MVP**: deferred, see above.
8. **PWA or native guest app**: unchanged from ADR 0001; guests stay zero-install browsers.

## Review triggers

- Any of G8–G11 fails and requires an implementation change, scope escalation or documented limitation.
- Owner decision on provider strategy (D5) or any change to the shared provider set, OAuth scopes, or Invidious policy.
- Any proposal to ship a desktop-only or Android-only feature, or to relax strict parity (requires explicit owner-approved ADR amendment).
- Change of Android `minSdk`/target SDK, foreground-service type strategy, local-network permission model, or Tauri mobile lifecycle APIs.
- Change of audio backend (cpal/rodio/libmpv/native bridge) or background-audio mechanism.
- A post-MVP iOS proposal, or changes to App Review Guidelines 2.5.2/2.5.4/5.2.3.
- Constitution amendment outcome (platform scope, Principle IV wording, parity/background constraints).
- Evidence that the desktop tray/background behaviour or keep-awake fails on a supported desktop OS.

## Open questions

| Question | Next action | Owner / gate |
|---|---|---|
| Which shared provider strategy is adopted: A (API-only on both) or B (embedded cross-platform extractor)? | Run both prototypes against the G1-style corpus on desktop and Android; record the decision and its consequences for `party-toolchain` as an ADR amendment. | Product owner + 003-media-resolver / G10 |
| If option A is chosen, what is the role of desktop `party-toolchain` (retired from party flows, or opt-in experimental add-on)? | Decide together with the provider-strategy amendment; ensure no desktop-only capability remains in the default party flow. | Product owner / G10 |
| Exact Android `minSdk`/target SDK and Tauri mobile shell baseline (cpal AAudio requires API 26+; Android 17/API 37 local network permission applies to targetSdk 37+) | Build the Tauri Android shell spike, verify Tauri and cpal requirements against official docs, and record the supported range in the mobile shell spec. | Mobile shell / G8, G11 |
| Foreground-service type strategy when a party is active but audio is paused or between tracks, and Google Play policy compliance | Inspect Android 14–17 foreground-service type requirements and Play policy; prototype the service lifecycle on devices and record verified manifest/permissions. | Mobile shell / G9 |
| Android kiosk presentation mechanism (external display/cast/in-app read-only mode) | Prototype the read-only kiosk display on Android in the mobile shell spec and verify parity with desktop kiosk behaviour. | 007-kiosk-display / G10 |
| SoundCloud OAuth redirect strategy for desktop and Android (loopback/custom URI), token storage and single-use refresh-token concurrency | Implement provider auth spike, verify redirect/token/refresh behaviour against SoundCloud documentation on both platforms, and store tokens in OS secure storage. | 003-media-resolver / G10 |
| Invidious self-hosted default guidance (HTTPS vs HTTP LAN, certificate handling) and fallback UX | Document supported Invidious configurations in the media provider spec (003-media-resolver) and test health-check/fallback plus cleartext policy in G10. | 003-media-resolver / G10 |
| Cache byte budgets and eviction policy for desktop and Android Masters (prefetch 2 tracks, cache-only mode) | Define explicit byte budgets per platform in the cache spec and verify LRU/eviction plus cache-only behaviour on both platforms. | 003-media-resolver / G10 |
| Desktop tray/background implementation details per OS (window close semantics, tray menu, single instance) | Implement and test 2 h minimised/tray continuation on Linux, Windows and macOS desktops in G9. | Mobile/desktop shell / G9 |

## References

- [Constitution v1.0.0](../../.specify/memory/constitution.md)
- [ADR 0001: Foundation Architecture Decisions](0001-foundation-decisions.md)
- [Architecture](../architecture.md)
- [M0 go/no-go gates](../m0-gates.md)
- [Mobile constraints catalogue](../mobile-constraints.md)
- [Toolchain manager spec](../../specs/002-toolchain-manager/spec.md)
- [Android 10 behavior changes for apps targeting API 29+](https://developer.android.com/about/versions/10/behavior-changes-10)
- [Android 10 behavior changes for all apps](https://developer.android.com/about/versions/10/behavior-changes-all)
- [Android foreground services overview](https://developer.android.com/develop/background-work/services/fgs)
- [Android foreground service types](https://developer.android.com/develop/background-work/services/fgs/service-types)
- [Android foreground service launch restrictions](https://developer.android.com/develop/background-work/services/fgs/launch)
- [Android background execution limits](https://developer.android.com/about/versions/oreo/background)
- [Android Doze and App Standby](https://developer.android.com/training/monitoring-device-state/doze-standby)
- [Android notification runtime permission](https://developer.android.com/develop/ui/views/notifications/notification-permission)
- [Android local network permission](https://developer.android.com/privacy-and-security/local-network-permission)
- [Android app-specific storage](https://developer.android.com/training/data-storage/app-specific)
- [Android Bluetooth permissions](https://developer.android.com/develop/connectivity/bluetooth/bt-permissions)
- [Android network security configuration](https://developer.android.com/privacy-and-security/security-config)
- [Apple App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/)
- [Apple AVAudioSession](https://developer.apple.com/documentation/avfaudio/avaudiosession)
- [Apple UIBackgroundModes](https://developer.apple.com/documentation/bundleresources/information-property-list/uibackgroundmodes)
- [Apple local network privacy (TN3179)](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy)
- [cpal README (platform backends, Android JNI init)](https://github.com/RustAudio/cpal)
- [rodio v0.23.0 Cargo.toml (cpal 0.18.2 dependency)](https://github.com/RustAudio/rodio/blob/v0.23.0/Cargo.toml)
- [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/)
- [Tauri 2 develop (mobile dev commands)](https://v2.tauri.app/develop/)
- [Tauri 2.13 announcement (`RunEvent::ActivityRequested`)](https://v2.tauri.app/blog/tauri-2.13/)
- [SoundCloud API guide (OAuth 2.1 with PKCE)](https://developers.soundcloud.com/docs)
- [Invidious documentation](https://docs.invidious.io/)
- [yt-dlp releases](https://github.com/yt-dlp/yt-dlp/releases)
