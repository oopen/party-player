# Android Audio Engine Research

**Date**: 2026-12-25 · **Branch**: `feature/android-audio-engine-research` · **Status**: Research (input to ADR and `004-playback-engine`; not itself an ADR)

**Context**: The Master app targets **desktop + Android**. Android Master is standalone via API
providers (host-configured Invidious, SoundCloud official API; no Resolver companion; `yt-dlp` and
FFmpeg binaries cannot execute on Android). Robust background operation (foreground service keeping
the guest server, tunnel and playback alive) is required from the MVP.

**Owner requirement — strict feature parity (new, binding for this document)**: every audio feature
of the desktop Master MUST also exist on the Android Master and vice versa. Only the **decoder** and
**output** implementations may differ per platform (`rodio`/`cpal` + Symphonia/libmpv on desktop;
AAudio via `cpal` + MediaCodec/bundled native Opus decoder on Android). Dual-deck playback, always-on
fades, all Auto-DJ Director candidates (`FadeOutIn`, `BeatAlignedFade`, `CrossfadeBarAligned`,
`BassSwapCrossfade`, `FilterSweepCrossfade`, `DownbeatCut`), bass swap and filter sweep biquads,
static loudness normalization with true-peak guard, hot-plug, prefetch, and background playback MUST
be present on both platforms with the same behaviour. Shared pure-Rust/cross-platform components are
strongly preferred so that DSP, beat analysis and loudness results stay identical. Parity acceptance
tests and real-device gates are release blockers.

Sources were read on 2026-12-25. Claims that could not be verified from official documentation or
source are explicitly marked **Spike** below. Versions and licences in section 1.1 were checked
against crates.io and upstream repositories.

---

## 1. Executive recommendation

1. **One shared audio core, two thin platform backends.**
   - Keep **all** audio behaviour in Rust crates shared by desktop and Android:
     - `party-audio`: `RenderCore` (dual-deck mixer, sample-accurate transport clock, fades,
       transition execution for all six Auto-DJ candidates, `biquad` 0.6.0 low-shelf/low-pass
       processing, static loudness gain and safety fades).
     - `party-media`: `beat-this` 1.1.0 (`rten` pure-Rust inference) for `BeatGrid`, and `ebur128`
       0.1.11 pure Rust for integrated loudness and true peak.
   - Define backend traits in `party-audio`:
     - `AudioOutput`: device enumeration/default, open/start/pause stream, callback clock/timestamps,
       xrun/error reporting, route/device-change notification.
     - `PcmDecoder`: probe/open, stream metadata, seek, decode to interleaved `f32` PCM in the
       shared pipeline.
   - Desktop backend: `cpal`/`rodio` output; Symphonia 0.6.1 decoder for AAC-LC/FLAC/WAV/PCM/MP4/
     WebM containers; libmpv2 7.0.1 fallback behind the same `PcmDecoder` trait (existing G2
     fallback).
   - Android backend: `cpal` 0.18.2 AAudio output; Symphonia 0.6.1 for AAC-LC/FLAC/WAV/PCM and
     container demuxing; Opus decoded either by **Android MediaCodec** (NDK `AMediaExtractor`/
     `AMediaCodec` via the `ndk` crate `media` bindings) or by a **bundled `libopus` through
     `symphonia-adapter-libopus` 0.3.0** — final choice by decoder spike (section 4.6). Both paths
     feed the same shared `RenderCore`; no libmpv/FFmpeg native library on Android unless the spike
     fails.
2. **Android lifecycle is owned by a native Kotlin foreground service, not by the Tauri Activity.**
   - A Tauri Android plugin (Kotlin `Plugin(activity)` + Rust JNI) starts a `mediaPlayback`
     foreground service **while the Activity is visible**, with a `MediaSession`/media-style
     notification, `AudioManager` audio-focus handling, and `AudioDeviceCallback` route handling.
   - The service calls into the Rust engine/server via JNI; Tauri documents that JNI calls from
     Kotlin into Rust work even when the WebView is suspended. The Tauri UI becomes a client that
     detaches/reattaches; Tao 0.38 adds `Event::ActivityRequested` for exactly the “foreground
     service kept the process alive, user relaunches the Activity” case.
3. **No executables on Android.** Android 10 removed execute permission for files in the app home
   directory (W^X); apps must load only binary code embedded in the APK. Hence `yt-dlp`/FFmpeg
   binaries are desktop-only tooling; Android decodes in-process (MediaCodec or bundled `.so`) and
   measures loudness in pure Rust (`ebur128`).
4. **Background playback is mandatory and lifecycle-sensitive.** Android 17 enforces that background
   audio/focus calls require a visible Activity or a foreground service that is not `SHORT_SERVICE`
   (and, for apps targeting API 37, an FGS with while-in-use capability started while the app was
   visible). If the requirements are not met, AAudio playback is silenced without an exception. The
   service MUST start in the foreground during the user-initiated “start party/play” action and stay
   alive through transient focus losses/buffering, stopping only on a permanent stop/loss.
5. **Parity is tested, not assumed.** Add golden-render parity fixtures (same PCM → same DSP output
   hashes/tolerances on desktop and Android), Director-decision parity, loudness parity, a
   codec-matrix gate, and a real-device background soak gate (screen locked ≥ 30 min, Bluetooth
   route change, incoming call/audio focus, guest skip vote via the guest server while locked,
   notification controls, Activity destroy/relaunch). A feature that fails parity on one platform
   must not ship on either platform (see section 9).

### 1.1 Verified versions, licences and platform data

| Component | Version | Licence (verified) | Key platform constraint |
|---|---|---|---|
| `cpal` | 0.18.2 (2026-08-16) | Apache-2.0 | Android default backend = AAudio; **minimum Android 8.0 / API 26**; MSRV 1.85; `realtime` feature requests AAudio low-latency mode; `ErrorKind::Xrun` reporting |
| `rodio` | 0.23.0 (2026-10-11) | MIT OR Apache-2.0 | Desktop playback layer over `cpal`; not required as the Android mixer |
| `symphonia` | 0.6.1 (2026-08-13) | MPL-2.0 | Pure Rust; AAC-LC, FLAC, PCM/WAV, MP4, MKV/WebM, OGG; **no Opus decoder** |
| `symphonia-adapter-libopus` | 0.3.0 | MIT OR Apache-2.0 (adapter), libopus under Opus BSD-style licence | Third-party adapter for Symphonia 0.6; bundles `libopus` by default; Android cross-compile **Spike** |
| `biquad` | 0.6.0 (2026-03-22) | MIT OR Apache-2.0 | `no_std`; no platform dependencies; edition 2024 |
| `beat-this` | 1.1.0 (2026-10-02) | MIT | Pure-Rust `rten` default; MSRV 1.89; models: mel ~270 KB, small ~10 MB, full ~83 MB; Android build **Spike** |
| `rten` | 0.27/0.28 line | MIT OR Apache-2.0 | Pure-Rust ONNX runtime dependency of `beat-this` |
| `ebur128` | 0.1.11 (2026-10-26) | MIT | Pure Rust port of `libebur128`; EBU TECH 3341/3342 modes; true-peak mode; MSRV 1.60 |
| AndroidX Media3 | 1.11.2 stable (2026-12-21) | Apache-2.0 | ExoPlayer/MediaSession; background playback via `MediaSessionService` |
| Android platform codecs | API 26+ | OS component | Opus decoder Android 5.0+, AAC-LC all versions, FLAC Android 3.1+, PCM/WAV; containers vary by extractor |
| FFmpeg (desktop tool/binaries; optional bundled libs) | 9.1 (toolchain manifest) | LGPL-2.1+ by default; GPL-2.0+ if built with `--enable-gpl` | Not executable on Android; bundling `.so` creates LGPL/GPL obligations and 16 KB alignment work |
| libmpv | desktop fallback (`libmpv2` 7.0.1) | GPL-2.0+ by default; LGPL-2.1+ only if built with `-Dgpl=false` | Not recommended on Android |
| libopus | upstream | BSD-style 3-clause + royalty-free patent grants | Small, bundlable `.so`; 16 KB alignment required if bundled |

Sources: [`cpal` README](https://github.com/RustAudio/cpal/blob/v0.18.2/README.md),
[crates.io `cpal`](https://crates.io/crates/cpal/0.18.2),
[Symphonia README](https://github.com/pdeljanov/Symphonia/blob/v0.6.1/README.md),
[crates.io `symphonia`](https://crates.io/crates/symphonia/0.6.1),
[`symphonia-adapter-libopus` docs](https://docs.rs/symphonia-adapter-libopus/latest/symphonia_adapter_libopus/),
[crates.io `biquad`](https://crates.io/crates/biquad/0.6.0),
[`beat-this` README](https://github.com/danigb/beat-this-rs/blob/main/README.md),
[crates.io `beat-this`](https://crates.io/crates/beat-this/1.1.0),
[crates.io `rten`](https://crates.io/crates/rten),
[crates.io `ebur128`](https://crates.io/crates/ebur128/0.1.11),
[ebur128 README](https://github.com/sdroege/ebur128/blob/master/README.md),
[Media3 releases](https://developer.android.com/jetpack/androidx/releases/media3),
[Media3 licence](https://github.com/androidx/media/blob/release/LICENSE),
[Android supported media formats](https://developer.android.com/media/platform/supported-formats),
[FFmpeg legal](https://ffmpeg.org/legal.html),
[mpv Copyright](https://github.com/mpv-player/mpv/blob/master/Copyright),
[libopus COPYING](https://github.com/xiph/opus/blob/main/COPYING).

---

## 2. Feature parity contract (desktop and Android MUST match)

Only the **decoder** and **audio output** implementation may be platform-specific. Everything in
the “Shared” column is compiled from the same Rust source for both targets; behaviour is verified
by the same fixtures.

| Audio feature | Desktop Master | Android Master | Shared implementation | Parity evidence required |
|---|---|---|---|---|
| Dual-deck playback | Yes | Yes | `party-audio` `RenderCore`, two decks, one transport clock | Golden render/mix tests, deck handoff test |
| Always-on fades (start 1.5 s, stop/end 2 s, safety ≥ 150 ms on pause/resume/skip/error/focus/route loss) | Yes | Yes | Same fade automation in `RenderCore`; master safety fade | Golden fade envelopes identical; device test verifies audible fade on skip/focus/route change |
| Auto-DJ candidates: `FadeOutIn`, `BeatAlignedFade`, `CrossfadeBarAligned`, `BassSwapCrossfade`, `FilterSweepCrossfade`, `DownbeatCut` | Yes | Yes | Same `party-core` Director and `party-audio` transition executor | Same Director decisions for identical queue/`BeatGrid`; golden render per candidate on both |
| Bass swap (~200 Hz low-shelf −12 dB) and filter sweep (20 kHz → ~1 kHz low-pass) | Yes | Yes | `biquad` 0.6.0 in shared `RenderCore` | Golden frequency/impulse responses + full transition renders |
| Static loudness normalization with true-peak guard (no dynamic compression, no lossy re-encode) | Yes | Yes | `ebur128` 0.1.11 in shared `party-media` analysis worker; static gain applied in `RenderCore` | Gain identical for identical PCM; cross-check vs FFmpeg `ebur128` | 
| Rhythm analysis (`BeatGrid`: beats, downbeats, BPM, cues) + timed-fade fallback | Yes | Yes | `beat-this` 1.1.0 + `rten`, fed PCM via streaming API; `BeatGrid` cached by audio hash | Accuracy/CPU gate on both; identical `BeatGrid` for identical PCM; low-confidence fallback |
| Prefetch next 2 tracks + bounded LRU cache | Yes | Yes | `party-media` cache and analysis workers; platform-independent LRU/SQLite index | Cache hit/miss and eviction tests; locked-screen prefetch check |
| Output hot-plug | Yes | Yes | `AudioOutput` trait contract; platform callbacks; safety fade + rebuild/continue | Desktop unplug and Android Bluetooth/wired route-change tests |
| Background playback with guest server/tunnel alive | Yes (process continues when window hidden/minimized; OS keep-awake) | Yes (foreground service) | Same Rust `party-node`/`party-server`/tunnel; Android FGS only keeps the process alive | Locked-screen ≥ 30 min soak with guest vote while locked (Android); hidden-window check (desktop) |
| Opus/WebM, AAC/M4A, FLAC, WAV playback | Yes | Yes | `PcmDecoder` trait; desktop Symphonia (+libmpv fallback), Android Symphonia + MediaCodec/libopus | Codec matrix gate on both; duration/loudness/beat-grid tolerances |
| Focus loss/duck, phone calls, Bluetooth connect/disconnect | Desktop equivalent handled by OS/output | Android audio focus + route callbacks | Platform adapter normalizes events into shared engine commands (`PauseFaded`, `ResumeFaded`, `Duck`/`Unduck`, `ReopenOutput`) | Real-device call/focus/route gate; engine state/audit logs match expected state machine |

**Parity rule**: there is no “Android lite” or “desktop-only” audio feature profile. If an Android
gate (e.g. beat analysis or Opus decode) fails, the feature must either be made to pass on Android
or be disabled on **both** platforms through an owner-approved spec change. Local fallbacks such as
`FadeOutIn` when analysis is missing/low-confidence remain allowed on both platforms because they
are part of the spec’s deterministic behaviour, not a platform capability gap.

---

## 3. `cpal` 0.18.2 on Android (AAudio backend)

### 3.1 Verified facts

- **Backend and minimum OS**: the official [`cpal` 0.18.2 README](https://github.com/RustAudio/cpal/blob/v0.18.2/README.md)
  lists Android with default backend **AAudio** (no optional Android backend) and minimum OS
  **Android 8.0 (API 26)**, MSRV 1.85. The crate is Apache-2.0. This means the Android Master build
  must set `minSdk >= 26`; if the Tauri Android template currently uses a lower `minSdk`, it must be
  raised as part of `004-playback-engine` (next action in section 10).
- **Formats and devices**: [`src/host/aaudio/mod.rs`](https://github.com/RustAudio/cpal/blob/v0.18.2/src/host/aaudio/mod.rs)
  supports `I16` and `F32` sample formats, sample rates from 5.5 kHz to 192 kHz, channel counts
  1/2/4/6/8, default device = `Device(None)` (let AAudio pick the primary device), and optional
  device selection by Android `AudioDeviceInfo.id` from JNI enumeration. Device names/types include
  Bluetooth A2DP/SCO/BLE, wired, USB, HDMI, speaker. `BufferSize::Default` uses AAudio’s dynamic
  callback size and `cpal` dynamically grows the buffer on xruns; `BufferSize::Fixed` sets both
  frames-per-callback and buffer capacity (`2 × size`).
- **Xruns**: `cpal` 0.18.2 reports AAudio xruns through the error callback as `ErrorKind::Xrun`
  ([CHANGELOG 0.18.2](https://github.com/RustAudio/cpal/blob/v0.18.2/CHANGELOG.md), source above).
  The `realtime` feature requests `AAUDIO_PERFORMANCE_MODE_LOW_LATENCY` and reports
  `ErrorKind::RealtimeDenied` if the mode was not granted (source + CHANGELOG 0.18.0).
- **Threading**: AAudio data callbacks run on AAudio’s high-priority callback thread; stream
  control (`play`/`pause`/close) must not be done from the callback and AAudio streams are not
  thread-safe for concurrent close/read/write. `cpal` wraps the stream in `Arc<Mutex<_>>` and
  `play()`/`pause()` wait for state changes with a 2 s timeout. Android’s AAudio guide warns that
  closing must be synchronized and that a disconnected stream must be stopped and closed from
  another thread to avoid deadlock ([AAudio guide](https://developer.android.com/ndk/guides/audio/aaudio/aaudio)).
- **Clock**: `cpal` 0.18.0 fixed AAudio playback/capture timestamps to account for audio pipeline
  buffer depth and added `StreamTrait::now()`/`buffer_size()`; 0.18.2 keeps timestamps monotonic
  across graph changes (CHANGELOG). Use the render sample position as the authoritative timeline for
  beat alignment; use output timestamps only for diagnostics/latency estimates.
- **AAudio capabilities it does not provide** (official AAudio guide): no device enumeration, **no
  automated routing between audio endpoints**, no file I/O, no compressed audio decoding, and a
  stream becomes `Disconnected` when its device is unplugged or is no longer primary. Error callbacks
  report disconnects (data callbacks do not receive an error code). Therefore hot-plug and route
  changes are **not** automatic in `cpal`; they require app-level detection and stream rebuild.

### 3.2 JNI / Activity context initialisation (`ndk_context`)

- `cpal`’s AAudio backend calls `ndk_context::android_context()` from
  [`java_interface/utils.rs`](https://github.com/RustAudio/cpal/blob/v0.18.2/src/host/aaudio/java_interface/utils.rs)
  and uses the `JavaVM`/`Context` to enumerate `AudioDeviceInfo` and read system properties.
- [`ndk-context` docs](https://docs.rs/ndk-context/latest/ndk_context/) state the context is
  initialised by the runtime (usually `ndk-glue`/`android-activity`) before `main`, **or by
  Java/Kotlin code when embedding in an existing Android project** (`initialize_android_context(vm,
  context)`). If it is not initialised, `ndk_context::android_context()` panics with “android
  context was not initialized”; this exact failure was reported with `cpal` embedded in an Android
  library ([cpal issue #720](https://github.com/RustAudio/cpal/issues/720)). The JNI_OnLoad snippet
  in that issue uses the `res` argument as the context, and follow-up comments report `res` being
  `0x0` — so **do not rely on the JNI_OnLoad `res` pointer**; initialise with an explicit
  `Application`/`Activity` context obtained from Kotlin.
- **Correction to an older claim**: the `cpal` 0.18.2 README does **not** contain an Android
  `ndk_context`/`cargo-apk` paragraph (it was present in older documentation; the 0.14 changelog
  records “use ndk-context instead” of `ndk-glue`). The requirement is verified from `cpal` source,
  `ndk-context` docs and issue #720, not from the 0.18.2 README.
- **Tauri 2.13.1 path**: `tauri` 2.13.1 (published 2026-12-12) depends on `tauri-runtime-wry`
  ~2.14.0, which depends on `tao ^0.38`
  ([crates.io deps](https://crates.io/crates/tauri/2.13.1)). The
  [tao 0.36.0 release notes](https://tauri.app/release/tao/v0.36.0/) state: “Tao now initializes
  `ndk-context` again. This happens in the first onActivityCreate call and uses an Application
  context instead of an Activity context.” Therefore a normal Tauri Android launch initialises
  `ndk_context` before Rust commands can call `cpal`. **Spike S1** must verify: (a) `cpal` works
  after Tao’s initialisation in a Tauri 2.13.1 app; (b) what happens if the foreground service
  outlives the Activity or the process is recreated without an Activity — in that case the service
  must initialise `ndk_context` with its own Application context (Kotlin can supply it) or delay
  `cpal` until initialised. Never call `cpal` from `JNI_OnLoad` before the context exists.

### 3.3 Tauri 2 integration options

| Option | How it works | Pros | Cons / risks | Verdict |
|---|---|---|---|---|
| **Native Kotlin plugin + Rust JNI** | Tauri plugin with Kotlin class extending `app.tauri.plugin.Plugin(activity)`, `@TauriPlugin`, `@Command`; Rust uses `PluginHandle::run_mobile_plugin`; Kotlin calls Rust `external fun` via JNI | Official Tauri mobile plugin model; gives access to `Activity`/`Application`, manifest, permissions (`@TauriPlugin(permissions=[...])`), plugin events, `POST_NOTIFICATIONS` request; JNI calls work when WebView suspended; `System.loadLibrary` loads the Rust cdylib ([Tauri mobile plugin guide](https://v2.tauri.app/develop/plugins/develop-mobile/)) | Two languages; native commands run on main thread, so long work must be dispatched; must keep JNI surface small | **Recommended**: Kotlin plugin hosts FGS, MediaSession/notification, audio focus, device callbacks; Rust owns DSP/output/decoder and party-node server |
| Pure Rust JNI from Activity | Only Rust `cdylib` + JNI exports; Rust tries to own everything | Fewer Kotlin files | Still needs Kotlin/Java for `Service`, manifest permissions, `AudioManager`, notifications, `AudioDeviceCallback`; Tauri Activity lifecycle only exposes limited hooks (`load`, `onNewIntent`); WebView/Activity suspension still needs a service | Rejected as sole approach; JNI bridge is still used inside option 1 |
| Third-party audio plugin (e.g. `tauri-plugin-native-audio`) | ExoPlayer + MediaSessionService wrapper | Fast demo | ExoPlayer owns playback/output; incompatible with shared dual-deck/biquad parity; external dependency not owned by party-player | Not adopted for MVP (may be inspected as reference only) |

Tauri’s mobile plugin guide also notes that **Android native commands are scheduled on the main
thread**; blocking work causes ANR. Playback start/stop, decoder setup and route rebuild must be
posted to engine/worker threads, with only short JNI calls on the main thread. The guide documents
`load` (plugin setup) and `onNewIntent` lifecycle hooks; there is no built-in Tauri media foreground
service, so the service must be part of our plugin and manifest.

### 3.4 Audio focus, Bluetooth routing, latency/underrun, background behaviour

- **Audio focus is not handled by `cpal`/AAudio.** The app must request focus through
  `AudioManager.requestAudioFocus(AudioFocusRequest)` (API 26+ matches our floor) using
  `AudioAttributes.USAGE_MEDIA` + `CONTENT_TYPE_MUSIC` ([Android audio focus guide](https://developer.android.com/media/optimize/audio-focus)).
  - Android 12+ enforces focus: the system fades out the previous app on focus loss and mutes media
    during incoming calls when the app uses `USAGE_MEDIA` and holds focus.
  - Android 15+ (target 35+) cannot request focus unless the app is the top app or runs a foreground
    service; otherwise `requestAudioFocus()` returns `AUDIOFOCUS_REQUEST_FAILED`.
  - Handle `AUDIOFOCUS_LOSS` (permanent: fade out, pause, stop FGS), `AUDIOFOCUS_LOSS_TRANSIENT`
    (e.g. call: fade out, remember resume intent, resume with fade-in on `AUDIOFOCUS_GAIN`),
    `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK` (system auto-duck on Android 8+; keep playback, do not add
    our own dynamic compressor — the constitution forbids dynamic compression in our audio chain),
    and `AUDIOFOCUS_GAIN` (restore gain/resume if appropriate). Request focus immediately before
    playing and abandon it when playback/party ends.
  - `setWillPauseWhenDucked(true)` + listener should be used only if the product wants pause instead
    of system ducking; default music behaviour is system automatic ducking (no callback).
- **Bluetooth A2DP / route changes**: AAudio attaches a stream to one device and reports
  `Disconnected` when the device is unplugged or no longer primary; it does not auto-route
  ([AAudio guide](https://developer.android.com/ndk/guides/audio/aaudio/aaudio)). Register
  `AudioManager.registerAudioDeviceCallback(AudioDeviceCallback, Handler)` (API 23+) in the service
  and react to `onAudioDevicesAdded`/`onAudioDevicesRemoved`
  ([AudioDeviceCallback](https://developer.android.com/reference/android/media/AudioDeviceCallback),
  [AudioManager](https://developer.android.com/reference/android/media/AudioManager#registerAudioDeviceCallback(android.media.AudioDeviceCallback,%20android.os.Handler))).
  On any output route change: ramp master gain down (safety fade), close old `cpal` stream, open a
  fresh stream on the new default device (or selected device id), resume at the same render sample
  position with fade-in, keep party/queue state. Note that `AudioDeviceCallback` can fire after the
  old stream has already disconnected, so an audible gap is possible; the contract is **no hard
  cut/click, preserved state, prompt recovery**, verified in gate A4. Bluetooth A2DP also adds
  codec/transport latency and may not support AAudio’s low-latency fast path; do not measure beat
  alignment against wall-clock time.
- **Latency/underrun**: for party music, low interactive latency is not the goal; reliability is.
  Android’s AAudio guide recommends `AAUDIO_PERFORMANCE_MODE_POWER_SAVING` (larger buffers) for
  music playback and continuous buffer tuning when xruns occur. `cpal`’s default (`BufferSize::Default`,
  no `realtime` feature) leaves AAudio in `NONE` mode and grows the buffer automatically on xruns;
  enabling `realtime` requests `LOW_LATENCY`, which can increase power/CPU use and may be rejected
  (`RealtimeDenied`). **Recommendation**: start with `BufferSize::Default`, `realtime` off, AAudio
  preferred sample rate (48 kHz or device `PROPERTY_OUTPUT_SAMPLE_RATE`; resample in the shared
  pipeline), and benchmark `realtime` as an option in Spike S1. Watch `ErrorKind::Xrun` counts via
  the error callback and expose them to Party Doctor. Do not allocate, lock, do file I/O, JNI calls
  or decode inside the AAudio callback.
- **Background playback**:
  - Foreground service type `mediaPlayback` requires manifest permissions `FOREGROUND_SERVICE` and
    `FOREGROUND_SERVICE_MEDIA_PLAYBACK` and `android:foregroundServiceType="mediaPlayback"`
    ([FGS types](https://developer.android.com/develop/background-work/services/fgs/service-types),
    [Media3 background playback](https://developer.android.com/media/media3/session/background-playback)).
    Apps targeting Android 14+ must declare FGS types in Play Console policy → App content.
  - Apps targeting Android 12+ cannot start a foreground service from the background except for
    exemptions (transition from visible Activity, notification action, etc.)
    ([FGS bg-start restrictions](https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start)).
    Start the service from the visible Host UI before the party/playback begins, or via a
    notification/media-button action.
  - Android 15+ forbids starting `mediaPlayback` FGS from `BOOT_COMPLETED`; not needed here.
  - **Android 17 background audio hardening** ([official page](https://developer.android.com/about/versions/17/changes/bg-audio)):
    all apps on Android 17 that interact with audio in the background must have a visible Activity or
    a non-`SHORT_SERVICE` foreground service; apps targeting API 37 additionally need an FGS with
    while-in-use (WIU) capability started from a user-initiated foreground action. Failure mode is
    **silent**: AAudio writes/playback are suppressed or return errors, focus returns
    `AUDIOFOCUS_REQUEST_FAILED`, with no exception. The same page explicitly recommends Media3
    `MediaSessionService` and says to keep the `mediaPlayback` FGS alive through transient failures
    of < 10 minutes and stop it on permanent end/loss. Test with
    `adb shell cmd audio set-enable-hardening throw` (or `enable`) and `adb dumpsys audio`.
  - Android 13+ requires `POST_NOTIFICATIONS` runtime permission for ordinary notifications, but
    **media session notifications are exempt**; a FGS still must post its notification
    ([notification permission guide](https://developer.android.com/develop/ui/views/notifications/notification-permission)).
    Request `POST_NOTIFICATIONS` in-context via Tauri plugin permissions; gate notification controls
    on the MediaSession path.

---

## 4. Android playback and decoding options

Android API providers deliver audio files (WebM/Opus, M4A/AAC; plus cached/local FLAC/WAV), so
playback and analysis both need PCM decode. `yt-dlp`/FFmpeg cannot be executed. Options:

### 4.1 (a) Rust Symphonia 0.6.1

- Pure Rust, MPL-2.0, supports containers OGG, WAV, MKV/WebM, ISO/MP4 and codecs AAC-LC, FLAC,
  PCM, ALAC, MP3, Vorbis; default features include `opt-simd-neon` on ARM
  ([docs.rs 0.6.1](https://docs.rs/symphonia/0.6.1/symphonia/),
  [README](https://github.com/pdeljanov/Symphonia/blob/v0.6.1/README.md)).
- **Documented gap**: Opus is absent from the supported codec table in docs.rs and is marked `-`
  (“in work or not started”) in the README, with no published `symphonia-codec-opus` release in the
  0.6.1 crate features. AAC-LC is “Great”, FLAC “Excellent”, MKV/WebM demuxer “Good”, MP4 “Great”.
  So Symphonia alone cannot decode YouTube/Invidious Opus/WebM; it needs an Opus decoder or
  MediaCodec fallback.
- `symphonia-adapter-libopus` 0.3.0 (third-party, MIT/Apache, compatible with Symphonia 0.6)
  registers an `OpusDecoder` and by default **compiles and bundles libopus**; it is explicitly
  described by its docs as a stopgap because Symphonia lacks native Opus. Cross-compiling
  `opusic-sys`/libopus for Android and producing 16 KB-aligned `.so` is a **Spike S2** item.
- Advantage: same decoder source on desktop and Android for AAC/FLAC/WAV/WebM demux, no OEM
  codec differences, no FFmpeg/LGPL. Risk: AAC-LC/FLAC decode CPU vs hardware MediaCodec; Opus
  adapter is third-party.

### 4.2 (b) Android MediaCodec / NDK `AMediaCodec` or Media3/ExoPlayer

- **Platform MediaCodec**: Android’s supported-format table lists Opus decoder from Android 5.0+,
  AAC-LC all versions, FLAC decoder from Android 3.1+, PCM/WAVE, with Opus in Ogg/MP4/MKV
  containers; direct `MediaCodec` use can access any codec the device exposes
  ([supported formats](https://developer.android.com/media/platform/supported-formats)). The NDK
  `AMediaExtractor` + `AMediaCodec` API is available from API 21; the `ndk` crate 0.9 exposes it
  behind the `media` feature ([NDK media reference](https://developer.android.com/ndk/reference/group/media),
  [`ndk::media`](https://docs.rs/ndk/latest/ndk/media/index.html)). Decoded PCM can be fed into the
  shared `RenderCore`; control/state stays in Rust. No codec binaries in the APK; no LGPL/GPL
  obligation. Risks: OEM decoder behavior/availability, CSD/format-change/seek handling, sync vs
  async mode, hardware decoder failures need fallback, and JNI/NDK complexity. **Spike S2** must
  measure Opus/AAC/FLAC/WAV matrices on at least two OEM devices.
- **Media3/ExoPlayer**: Media3 1.11.2 (Apache-2.0) supports progressive MP4/M4A, WebM, Ogg containing
  Opus/Vorbis/FLAC, WAV, FLAC via its FLAC library or platform MediaCodec, and optionally software
  decoder extensions including Opus, FLAC and FFmpeg
  ([Media3 supported formats](https://developer.android.com/media/media3/exoplayer/supported-formats)).
  Its `MediaSessionService` gives background playback, automatic media notification, media buttons
  and controller integration ([Media3 background playback](https://developer.android.com/media/media3/session/background-playback)).
  **However**, ExoPlayer owns the decode → audio sink pipeline and exposes one player output; it is
  not a dual-deck mixer and does not expose arbitrary decoded PCM for our shared biquad crossfades.
  Using ExoPlayer as the playback engine would fork audio behaviour from desktop and violate the
  parity contract. Use Media3 only for the **session/notification layer** (e.g. a
  `MediaSessionService` with a custom `SimpleBasePlayer` adapter forwarding transport commands to
  the Rust engine — **Spike S1**) or use the platform `MediaSession` + `MediaStyle` notification
  inside our FGS. Do not use Media3's FFmpeg extension by default (LGPL/GPL build + native lib
  packaging).

### 4.3 (c) Bundled native libraries vs executing binaries; licensing and store packaging

- **Executing binaries is not possible for a Play-distributed Android app targeting Android 10+**:
  Android 10 removed execute permission for files in the app home directory; “apps should load only
  the binary code that’s embedded within an app’s APK file” and untrusted apps cannot `execve()`
  files in the app home ([Android 10 behavior change](https://developer.android.com/about/versions/10/behavior-changes-10)).
  This applies to `yt-dlp`, `ffmpeg`, `ffprobe` and Deno binaries. Native code must be `.so`
  libraries inside the APK loaded by the linker.
- **Bundling native libraries**:
  - `libopus` (BSD-style, royalty-free patent grants; see
    [COPYING](https://github.com/xiph/opus/blob/main/COPYING)) is small and permissively licensed;
    bundled by `symphonia-adapter-libopus` by default. Good fallback for Opus/WebM.
  - **FFmpeg libs** are LGPL-2.1+ by default, or GPL-2.0+ if built with `--enable-gpl`. FFmpeg’s
    compliance checklist requires no `--enable-gpl`/`--enable-nonfree`, dynamic linking, distribution
    of exact corresponding source, build configure line, notices in app/about/EULA, no
    anti-reverse-engineering clause, etc. ([FFmpeg legal](https://ffmpeg.org/legal.html)). Static
    linking LGPL into a single Rust `.so` is harder to satisfy than dynamic `.so` linking; legal
    review is required before any FFmpeg bundling.
  - **libmpv** is GPL-2.0+ by default; LGPL-2.1+ only if built without GPL-only files (`-Dgpl=false`)
    and with the documented feature reductions ([mpv Copyright](https://github.com/mpv-player/mpv/blob/master/Copyright)).
    Large dependency for an audio-only need; keep libmpv as desktop fallback only.
  - **16 KB page sizes**: all apps targeting Android 15 (API 35)+ must support 16 KB memory pages on
    64-bit devices on Google Play; starting 2027-02-01 updates without 16 KB support cannot be
    released. Prebuilt `.so` files must be rebuilt 16 KB-aligned; NDK r28+/AGP 8.5.1+ default to
    16 KB alignment, older NDK needs `-Wl,-z,max-page-size=16384` (and `common-page-size`)
    ([Android 16 KB page guide](https://developer.android.com/guide/practices/page-sizes)).
    Tauri’s plugin guide also documents the `max-page-size=16384` rustflag for older NDKs
    ([Tauri mobile plugins](https://v2.tauri.app/develop/plugins/develop-mobile/)). Plan for
    `arm64-v8a` and `x86_64` libs and validate with APK Analyzer, `check_elf_alignment.sh`, and
    `zipalign -c -P 16 -v 4`.
  - **Store policy**: Google Play requires FGS type declarations in Play Console for apps targeting
    Android 14+; `mediaPlayback` is a standard type. There is no Play-wide ban on LGPL/GPL code,
    but licence obligations remain; permissive pure-Rust + platform MediaCodec + BSD libopus avoids
    the issue. Third-party notices must be surfaced per Constitution Principle VIII.

### 4.4 Comparison

| Option | Opus/WebM | AAC/M4A | FLAC/WAV | Extra native code / size | Licence / packaging burden | Fit with shared `RenderCore` |
|---|---|---|---|---|---|---|
| Symphonia 0.6.1 alone | **No** | Yes (AAC-LC) | Yes | None | MPL-2.0 (file-level copyleft, fine) | Excellent |
| Symphonia + `symphonia-adapter-libopus` | Yes (bundled libopus) | Yes | Yes | Small libopus `.so` (~hundreds of KB, 16 KB align) | MIT/Apache adapter + BSD libopus; notices | Excellent; desktop could use same adapter if desired |
| MediaCodec/NDK (Opus only or all) | Yes (platform decoder; OEM-dependent) | Yes | Yes (FLAC API 27+ for ExoPlayer extractor path; platform decoder 3.1+) | None in APK | None beyond OS | Good (PCM into shared core); more JNI/NDK edge cases |
| Media3/ExoPlayer engine | Yes | Yes | Yes | Optional extensions | Apache-2.0 (+ LGPL/GPL for FFmpeg extension) | **Poor** for dual-deck/biquad parity; good for session/notification |
| libmpv / FFmpeg libs in APK | Yes | Yes | Yes | Large (several–tens of MB per ABI) | GPL/LGPL compliance, source disclosure, notices, 16 KB rebuild | Works only if it feeds PCM into shared core; disproportionate |

### 4.5 Recommended decoder architecture

```text
party-audio
  RenderCore (pure Rust, shared desktop+Android)
    ├─ Deck A/B, transport clock, fades, Auto-DJ transitions, biquad filters, static gain
    ├─ AudioOutput trait ── desktop: cpal/rodio   Android: cpal AAudio
    └─ PcmDecoder trait ── desktop: Symphonia (+ libmpv fallback)
                         Android: Symphonia (AAC-LC/FLAC/WAV/PCM/MP4/WebM demux)
                                  + Opus: MediaCodec (preferred default) OR bundled libopus adapter
```

- **Keep Symphonia 0.6.1 as the shared base decoder for AAC-LC, FLAC, WAV/PCM and container
  demuxing.** It is already the desktop choice and pure Rust, so behaviour matches on both.
- **Android Opus strategy — Spike S2 decides between two equivalent backends**:
  1. **MediaCodec Opus (proposed primary)**: `AMediaExtractor` parses WebM/Ogg/MP4 and `AMediaCodec`
     decodes `audio/opus` to PCM; queried at startup, with fallback if the codec is missing or
     fails. Advantages: platform codec, no bundled library, official API.
  2. **Bundled libopus via `symphonia-adapter-libopus` (proposed fallback and candidate primary)**:
     guarantees identical decoder across all Android devices and matches the desktop/libs approach;
     only adds a small BSD-licensed `.so`.
  The spike compares format coverage, CPU, startup/seek latency, memory, crash/OEM behaviour and
  16 KB packaging. If MediaCodec is unreliable on OEM devices, invert the default to bundled libopus.
  If Symphonia AAC/FLAC decode is too slow on low-end phones, add MediaCodec as a general decoder
  backend behind the same trait (still only a decoder difference).
- **Media3 is not the playback engine.** It may back the notification/session adapter (`Spike S1`)
  if the custom `Player` adapter is simpler and more robust than a hand-rolled platform
  `MediaSession` + `MediaStyle` notification.
- **No FFmpeg/libmpv native libs on Android** unless both Opus paths and Symphonia fail; in that
  case use LGPL-only FFmpeg audio libs dynamically linked with full compliance review, or revert to
  a desktop-only Opus fallback decision (which would conflict with parity and require owner
  approval).

### 4.6 Spike S2 (decoder bake-off) definition

- Build a Rust test binary/library for `aarch64-linux-android` (and `x86_64-linux-android` emulator)
  that decodes the same fixture set (WebM/Opus, M4A/AAC, FLAC, WAV, 44.1/48 kHz, stereo, including
  long tracks) through: (1) Symphonia AAC/FLAC/WAV; (2) MediaCodec opus/aac/flac; (3) bundled
  libopus adapter.
- Record per variant: first-PCM latency, seek latency, decode CPU (% of one core), memory, output
  alignment/length vs reference, failures on ≥ 2 OEM devices/API 26+ and latest API, APK size
  increment, 16 KB alignment result, licence notice text.
- Exit criterion: chosen Android Opus path decodes all fixture tracks Opus/WebM with zero failures
  and ≤ 25 % of one core during 10-minute playback (combined with DSP/output budget), and the
  fallback path is wired behind `PcmDecoder` with an automated test. Next action: implement fixture
  corpus under `party-sim`/`party-media` tests and run on the Android test device set (section 9).

---

## 5. `beat-this` 1.1.0 on Android (beat/downbeat analysis)

### 5.1 Verified facts

- `beat-this` 1.1.0 (MIT, MSRV 1.89, published 2026-10-02) is a Rust port of Beat This!; default
  inference uses **`rten`, a pure-Rust ONNX runtime** with no system libraries; an optional `ort`
  backend requires `libonnxruntime` at runtime (do not use on Android).
  Default crate features include `decode`, `serde`, `cli`; library users are told to disable default
  features and enable only what they need.
  [README](https://github.com/danigb/beat-this-rs/blob/main/README.md),
  [docs.rs 1.1.0](https://docs.rs/beat-this/1.1.0/beat_this/),
  [crates.io](https://crates.io/crates/beat-this/1.1.0).
- **Models** (from README and repository): `mel_spectrogram.onnx` ~270 KB; `beat_this_small.onnx`
  ~10 MB (committed, always available); full-accuracy FP32 `beat_this.onnx` ~83 MB (download from
  GitHub Releases with checksum verification; not bundled in the crate). The small model has ≥ 0.99
  MIR F-measure vs Python reference in the committed parity test; full model reports 1.0 on the
  fixture — real-corpus accuracy still governed by G3.
- **PCM input / streaming API**: `BeatThis::stream(48_000)` + `BeatStream::push(&[f32])` accepts
  mono PCM chunks of any size and returns the same analysis bit-identically; peak memory is
  O(chunk) + mel spectrogram (~92–94 MB per hour of audio; README example: 60 min of 48 kHz audio
  peaks at 620 MiB with the **full** model on M4 Pro; 1.0.0's non-streaming `analyze_audio` was
  reported ~5.5 GiB). Use `BeatStream`, not whole-track buffering.
- **No official Android support/benchmark claim was found.** README benchmarks are on Apple M4
  (e.g. 4:32 track: 4.6 s with rten; 13:48: 12.1 s), runtime dominated by beat inference and linear
  in duration. Pure Rust/rten with no system libraries suggests portability, but compiling
  `beat-this` + `rten` for `aarch64-linux-android`, running it, and measuring phone CPU/thermal/
  memory is a **Spike gate S3**.
- **Decoding gap**: `beat-this`’s own `decode` feature uses Symphonia for WAV/MP3/FLAC/OGG; it does
  not decode Opus. Since Android providers deliver WebM/Opus and M4A/AAC, analysis MUST receive PCM
  decoded by the playback decoder path (MediaCodec/libopus/Symphonia) through `BeatStream`, not via
  `beat-this::load_audio` on Android. Compile `beat-this` with `default-features = false` (no
  `decode`, no `cli`).

### 5.2 CPU, thermal and memory concerns

- An 83 MB FP32 transformer plus `rten` activations and mel state is a significant phone workload;
  full-track inference can take tens of seconds on a phone and cause thermal throttling, battery
  drain and audio underruns if scheduled carelessly. Prefer the **small model** as the Android
  default if gate G3 accuracy holds (same `BeatGrid` thresholds on both platforms); use full model
  only if accuracy requires it and measurement shows acceptable memory/thermal behaviour.
- Run analysis on a worker thread with background priority (set via Kotlin
  `Process.setThreadPriority(THREAD_PRIORITY_BACKGROUND)` or Rust/Android nice equivalent), never on
  the AAudio callback thread or main thread. Analyze one track at a time; bound queue to prefetched
  tracks (next 2) + current track. Free `BeatStream` after each track; consider an isolated
  `:analysis` process only if memory pressure from the model threatens playback (measure first).
- **Caching**: cache `BeatGrid` keyed by audio content hash (as architecture specifies) in SQLite
  and/or `<cache>/analysis/`; store analyzer/model/version in the cache record; repeated analysis
  must hit cache. Cache load must be async relative to playback; if `BeatGrid` is missing, stale,
  low-confidence, or not ready at transition time, Director MUST fall back to `FadeOutIn` (both
  platforms).
- **Model delivery on Android**: since binaries cannot execute, the toolchain manager’s Android
  role is limited to **models/assets**: bundle the small mel+beat models in the APK (≈10.3 MB) or
  download the full model to app storage with a pinned SHA-256 in the app-owned manifest; record
  licence/notices; verify checksum; no `yt-dlp`/Deno/FFmpeg artifacts for Android. Update
  `002-toolchain-manager` for an Android target that manages model assets only.
- **Fallback and parity**: if Android beat-this fails accuracy/CPU/thermal/underrun gates, the
  existing G3 fallback (beat-only mode, then timed `FadeOutIn`) would remove beat-aligned features on
  Android and break strict parity. Next action: treat Android G3 as a release blocker; if it fails,
  either (a) both platforms drop the affected candidates through an owner-approved spec change, or
  (b) adopt an approved cross-platform alternative. Spike S3 must produce dated evidence on the
  target phone before `004-playback-engine` enables beat-aligned transitions on Android.

---

## 6. Loudness normalization without an FFmpeg binary

Constitution Principle V requires static gain from measured integrated loudness with a true-peak
guard, no dynamic compression, no lossy re-encode. On Android there is no FFmpeg binary and
`libavfilter` would require bundled LGPL/GPL libraries.

### 6.1 Options

| Option | Assessment |
|---|---|
| **`ebur128` 0.1.11 (MIT, published 2026-10-26) — recommended** | Pure Rust port of `libebur128`; implements M/S/I modes, LRA, sample peak and **true peak scanning**; supports all sample rates by recalculating filter coefficients; README claims EBU TECH 3341/3342 compliance and comparable performance to the C library. API: `EbuR128::new(channels, rate, Mode::I \| Mode::TRUE_PEAK)`, `add_frames_f32`, `loudness_global()` → LUFS, `true_peak(ch)` → linear (dBTP = 20·log10). True-peak implementation oversamples 4× below 96 kHz, 2× below 192 kHz; docs warn the algorithm is implementation-defined and may change across versions → pin version and include it in cache keys. [README](https://github.com/sdroege/ebur128/blob/master/README.md), [docs.rs](https://docs.rs/ebur128/0.1.11/ebur128/), [crates.io](https://crates.io/crates/ebur128/0.1.11) |
| `symphonia` + custom EBU R128 | Pure Rust but re-implements K-weighting/gating/true-peak and risks divergence; no advantage over `ebur128`, which is already pure Rust. Reject unless `ebur128` fails a specifically documented gate. |
| Linked `libavfilter` (`ebur128` filter) | Desktop FFmpeg 9.1 already has the filter and is useful as an oracle, but on Android it means bundling FFmpeg libs (LGPL/GPL, size, dynamic linking/source obligations, 16 KB alignment) solely for measurement. Reject for Android; keep FFmpeg `ebur128` on desktop as reference only. |

### 6.2 Recommended implementation

- Put loudness measurement in shared `party-media` using **`ebur128` 0.1.11 on both platforms** so
  the measured integrated loudness and true peak are identical for identical PCM. Decode through
  the same `PcmDecoder`/analysis worker pipeline used for `BeatGrid` (so WebM/Opus and M4A/AAC are
  measured without any ffmpeg binary).
- Use a single analyser instance with `Mode::I | Mode::TRUE_PEAK`; feed interleaved f32 frames; at
  end compute:
  - `gain_db = target_lufs − integrated_lufs`,
  - true-peak guard: clamp gain so `true_peak_dbtp + gain_db ≤ ceiling_dbtp` (use the target LUFS,
    ceiling and silence threshold frozen in `004-playback-engine`; if not yet frozen, freeze them
    in the spec before implementation),
  - reject/ignore measurements below the silence gate (no gain boost on silence).
- Apply the resulting gain as a **constant linear multiplier** in the shared `RenderCore` deck path
  (never a time-varying normalizer). Store `integrated_lufs`, `true_peak_dbtp`, computed gain,
  analyzer version and audio hash in the cache; key cache by audio hash + analyzer version.
- **Golden tests**: add fixtures verified against FFmpeg 9.1 `ebur128` (desktop oracle) and check
  `ebur128` crate results on desktop and Android within tolerance (proposed: integrated loudness
  Δ ≤ 0.1 LU for identical PCM, true-peak guard never exceeded, gain identical for identical PCM;
  cross-decoder PCM Opus/AAC may differ slightly so allow Δ ≤ 0.3 LU and verify ceiling).
- **Spike S3** measures `ebur128` CPU/memory on Android for full-track analysis (typically much
  cheaper than `beat-this`) and verifies no playback underrun when measuring while playing. If
  `ebur128` fails true-peak accuracy or performance, the next action is to document the failing
  fixture and evaluate linking LGPL FFmpeg `libavfilter` dynamically with full compliance and 16 KB
  packaging, or an owner-approved pure-Rust R128 implementation.

---

## 7. Dual-deck, biquad DSP, threads, buffering and storage

### 7.1 Shared DSP and dual-deck

- `biquad` 0.6.0 is pure Rust, `no_std`, edition 2024, MIT OR Apache-2.0, with no platform-specific
  code; it compiles unchanged for Android. Use it for `BassSwapCrossfade` (~200 Hz low-shelf,
  −12 dB) and `FilterSweepCrossfade` (low-pass sweep 20 kHz → ~1 kHz), plus any other filter in the
  existing Director; coefficients and state live in `party-audio` and are covered by golden renders.
- Both decks are mixed in `RenderCore` from decoded PCM rings. All fades, crossfades, cuts, static
  gain and biquad automation are computed per sample/block on the **render sample clock**, so bar
  alignment and `DownbeatCut` timing do not depend on wall-clock jitter, output latency or Bluetooth
  delay. `BeatGrid` beat/downbeat timestamps map to sample offsets at the track sample rate.
- Resampling (if source rate ≠ output device rate) belongs in the shared decode/ingest pipeline, not
  an Android-only path, so filters and loudness see the same signal on both platforms. Prefer
  requesting the device’s optimal sample rate (48 kHz/44.1 kHz; Android `PROPERTY_OUTPUT_SAMPLE_RATE`)
  and resample source PCM identically with a shared pure-Rust resampler (evaluate `rubato`, already
  used by `beat-this`; pin version/licence in implementation).

### 7.2 Threading and AAudio performance

- **AAudio callback thread**: only lock-free rendering: pull frames from bounded SPSC rings, run
  deck mixing/fades/biquad/gain, write output, update atomics for position/xrun. No allocation, no
  blocking lock, no JNI, no file I/O, no logging, no decode. Use `cpal::ErrorKind::Xrun` callbacks to
  increment counters; never call stream control from the callback.
- **Decoder threads** (one per deck, background priority): decode ahead into bounded PCM rings
  (~2–4 s per deck) and never let the callback observe an empty ring silently; on underrun apply the
  built-in safety fade/zero fill and surface an error metric. Prefetch next 2 tracks in
  `party-media`; decoded PCM rings are separate from the on-disk cache.
- **Analysis workers**: `beat-this` and `ebur128` run off the audio thread with background priority;
  bound concurrency; cancel work for tracks removed from queue; never block transition start.
- **Priority choice**: start with `cpal` + AAudio default (`BufferSize::Default`, `realtime`
  feature off) and rely on AAudio dynamic buffer tuning on xruns; benchmark `realtime` on/off in
  S1. Android’s AAudio guide notes `POWER_SAVING`/larger buffers suit music playback, whereas
  `LOW_LATENCY` suits interactive apps. Target: zero xruns over 10-minute and 30-minute runs and
  audio-thread CPU ≤ 25 % of one core (mirroring G2 on Android; freeze threshold in
  `004-playback-engine`).
- **Hot-plug**: platform adapter emits `OutputRouteChanged`/`OutputRemoved`; shared engine fades
  master gain to zero in ≥ 150 ms, output backend closes old stream, opens new default stream,
  resumes from the persisted render sample position with fade-in. If the old stream already
  disconnected, silence + state preservation + fast rebuild is acceptable (no click); test gates
  check state continuity and total gap.

### 7.3 Buffering, prefetch, LRU cache, Android storage and scoped storage

- Keep the architecture’s cache model: bounded LRU for audio, artwork and analysis; SQLite WAL
  index keyed by audio hash; prefetch next 2 candidates; cache-only mode plays only cached audio.
  On Android, prefetch must also work while the screen is locked (service process, not Activity).
- **Android storage mapping** (verified from
  [Android app-specific storage guide](https://developer.android.com/training/data-storage/app-specific)):
  - App-specific **internal** storage (`Context.filesDir`, `Context.cacheDir`) needs **no storage
    permissions**, is inaccessible to other apps and encrypted on Android 10+; use `filesDir` for
    SQLite WAL, settings, logs, pinned full models and persistent party state; use `cacheDir` for
    audio/artwork/analysis caches.
  - Internal/cache storage may be small and `cacheDir` files may be deleted by the system under low
    storage; always re-check cache entries and treat them as disposable. Query free space /
    `StorageManager.getAllocatableBytes()`; enforce the configured LRU budget; pin currently playing
    and next-2 prefetched tracks so eviction never deletes active playback.
  - If a larger audio cache is needed, app-specific **external** storage (`getExternalFilesDir()` /
    `externalCacheDir`) requires no storage permission and is scoped to the app on Android 10+
    (other apps cannot access app-specific external dirs); removable volume availability must be
    checked. Prefer internal for DB/state, external app-specific for large disposable audio cache if
    internal quota is insufficient (**Spike S1** measures available `cacheDir` quota on test
    devices).
  - Shared storage/media collections (for importing arbitrary user audio files) require scoped
    storage APIs (`MediaStore` or Storage Access Framework document picker with persistable URI
    permission); no broad storage permission. This is only relevant if local-file import is part of
    Android Master’s MVP scope; API providers write into app-specific cache directly via the Rust
    HTTP client. Next action: if local-file proposals are in scope for Android, add SAF picker
    flow to `003-media-resolver`; otherwise document cache-only/API-only scope.
  - Map the architecture’s `<app-data-dir>` to `filesDir` and `<cache>` to `cacheDir` (or external
    app-specific equivalent) via the Kotlin plugin and pass resolved paths to Rust at service
    start; do not hardcode paths. No storage runtime permissions are needed for API-provider
    playback.

---

## 8. Background service, audio focus, routing and Tauri lifecycle

### 8.1 Service architecture (Android)

```mermaid
flowchart TB
    subgraph TAURI["Tauri Activity / WebView (foreground only)"]
        UI["Host UI (Svelte)"]
        PL["Tauri Android plugin (Kotlin)"]
        UI -->|"Tauri IPC / plugin commands"| PL
    end
    subgraph AND["Android native service (foreground, mediaPlayback)"]
        FGS["PlaybackService (FGS + MediaSession + notification)"]
        AF["AudioFocus + AudioDeviceCallback + route state machine"]
        BR["JNI bridge (Kotlin <-> Rust)"]
        FGS --> AF
        FGS --> BR
    end
    subgraph RUST["Rust process (shared core)"]
        NODE["party-node (party state, guest server, tunnel, SQLite WAL)"]
        AUDIO["party-audio RenderCore + cpal AAudio output"]
        MEDIA["party-media decoders, prefetch, beat-this, ebur128"]
        NODE --> AUDIO
        NODE --> MEDIA
        AUDIO --> MEDIA
    end
    PL -->|"startService (while visible)"| FGS
    BR <-->|"JNI control/state"| NODE
    BR <-->|"JNI control/state"| AUDIO
    FGS -.->|"media buttons / notification"| AUDIO
```

- Service started from the Host UI’s explicit play/start-party action **while the Activity is
  visible** (Android 12+ FGS start restriction; Android 17 WIU requirement). It calls
  `startForeground(id, notification, FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)` with a MediaStyle/
  Media3 notification showing current track, play/pause and stop (host-device controls only; guest
  commands still go through `party-server` → `party-node`).
- Service owns: `AudioManager` focus request/listener, `AudioDeviceCallback`, MediaSession (or
  Media3 `MediaSessionService` with a custom `Player` adapter), notification updates, wake/route
  state; it uses `applicationContext`, not the Activity, so Activity destruction does not stop the
  party. Rust `party-node`, `party-server` (axum guest listener) and tunnel run in the same process
  and remain alive because the process is a foreground service; SQLite persistence is unchanged.
- On service stop/party end/notification Stop: fade out (≥ 150 ms safety), stop playback, release
  focus, abandon session, stop foreground and service. On permanent focus loss: same without
  restart; on transient loss: fade out/pause but keep service alive for resume (Android 17 guidance
  allows keeping `mediaPlayback` FGS through transient interruptions < 10 min).

### 8.2 Audio focus / phone call / route state machine (adapter → shared engine)

| Android event | Service action | Shared engine command | Resume rule |
|---|---|---|---|
| Play requested from Host UI or media button | Request focus (`AUDIOFOCUS_GAIN`, `USAGE_MEDIA`, `CONTENT_TYPE_MUSIC`); start/keep FGS | `PlayFaded` | Only if focus granted |
| `AUDIOFOCUS_LOSS_TRANSIENT` (call, another app) | Keep FGS (temporary) | `PauseFaded` (safety fade ≥ 150 ms), remember `was_playing` | Resume with fade on `AUDIOFOCUS_GAIN` if `was_playing` |
| `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK` | Rely on system auto-duck (Android 8+) or pause if configured; do not add dynamic compression | None (system mixes ducked); or `PauseFaded` if pause policy chosen | Restore on gain if paused |
| `AUDIOFOCUS_LOSS` (permanent) | Fade out, pause, stop FGS/abandon focus | `StopFaded`/`PauseFaded` | Require explicit user action (Host UI/notification play) |
| `AUDIOFOCUS_GAIN` | Restore focus state | `ResumeFaded` if pending | Fade in |
| Incoming phone call | System mutes media during call when `USAGE_MEDIA` + focus; focus listener also fires transient loss | `PauseFaded` | Resume after call only if `was_playing` |
| `AudioDeviceCallback` add/remove (A2DP, wired, speaker) | Determine new default output; rebuild stream | `OutputRouteChanged` → safety fade, reopen, resume at same render sample | Resume automatically if was playing; retain state |
| AAudio error callback / xrun / disconnect | Log metric, surface in Party Doctor; if disconnected/error rebuild output | `OutputError`/`ReopenOutput` with safety fade | Continue if route exists; otherwise retry/backoff |
| Activity destroyed/swiped away (FGS active) | Service keeps running; Tao 0.38 `Event::ActivityRequested`/`with_activity_id` handles relaunch | None; UI reconnects to engine state | Party keeps playing |
| Process killed by OS (FGS failure/crash) | No auto-blast on restart | SQLite WAL recovery to paused, consistent state | Host explicitly resumes |

- Note: `AudioFocusRequest.Builder` API 26+ matches minSdk 26; use `setAcceptsDelayedFocusGain` if
  needed and handle `AUDIOFOCUS_REQUEST_FAILED`/`DELAYED` explicitly.
- `ACTION_AUDIO_BECOMING_NOISY` broadcast is also available as a hint on output changes
  ([AudioManager](https://developer.android.com/reference/android/media/AudioManager)); the
  `AudioDeviceCallback` is the primary mechanism.
- **Tauri mobile lifecycle**: Tauri plugin `load` runs when plugin loads; `onNewIntent` handles
  relaunch intents. Kotlin plugin commands execute on the main thread; keep them short and dispatch
  to workers. Tauri’s guide explicitly states JNI allows plugins to call shared Rust code “even when
  the application WebView is suspended”. Tao 0.38 release notes add `Event::ActivityRequested` when
  Android creates an Activity not attached to a window (e.g. relaunch while a foreground service
  kept the process alive) and `WindowBuilderExtAndroid::with_activity_id` to attach to it
  ([tao 0.38.0](https://tauri.app/release/tao/v0.38.0/)). Spike S1/S4 must confirm this behaviour in
  the actual Tauri 2.13.1 project, including reattaching the Svelte UI and resubscribing to party
  state.
- **Tauri/Android build details**: set `minSdk = 26`; declare `FOREGROUND_SERVICE`,
  `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, service with `foregroundServiceType="mediaPlayback"`,
  MediaSession/notification metadata, `POST_NOTIFICATIONS` request (media session notifications are
  exempt but requesting permission is still recommended for other notifications); declare FGS types
  in Play Console; ensure 16 KB native alignment (Tauri guide rustflag if NDK < 28; build with NDK
  r28+ preferred).

---

## 9. Real-device and parity test gates

All gates are release blockers for Android Master (and parity gates apply to both platforms). Each
gate records date, device/OS/API/build, command/script path, raw metrics/logs and verdict in the
gate register; proposed thresholds are to be frozen in `004-playback-engine` before results are
inspected. A failed gate activates its documented fallback (section 10.3).

| Gate | Scope | Method | Pass threshold | Fallback / next action |
|---|---|---|---|---|
| **A1 AAudio smoke + xrun** | Android output | 10-min playback of Opus/AAC/FLAC/WAV through dual-deck with 1.5 s fade-in, 2 s fade-out, static gain; log `ErrorKind::Xrun`, CPU, RSS, buffer size; test API 26 device if available + latest (Android 15/16/17 class) | 0 xruns; audio-thread CPU ≤ 25 % of one core; no crash/disconnect | Toggle `realtime`, buffer size, sample rate; if cpal AAudio fails, switch `AudioOutput` backend to direct `ndk::audio` AAudio/Oboe wrapper (output-only difference allowed) |
| **A2 Locked-screen soak** | Background playback, guest server, tunnel, Auto-DJ | Start party in foreground, lock screen 30+ min; guest phone votes skip via LAN (and tunnel if enabled) while locked; prefetch/analysis active; collect battery/thermal/underrun/CPU; screen on & relaunch Activity at end | Continuous playback ≥ 30 min with no dropouts; vote passes and fade+advance executes while locked; guest WebSocket/tunnel remain connected; UI reattaches with correct state; no ANR/process death | Tune FGS/notification/wakelock policy; fix service lifecycle/JNI; if OEM kills FGS, document vendor battery settings and test on another OEM |
| **A3 Focus + phone call** | Audio focus, calls, Android 17 | Trigger focus loss from another player, notification duck, incoming call (SIM/VoIP test if available), permanent loss; run with `adb shell cmd audio set-enable-hardening throw` on Android 17+ | Always fade ≥ 150 ms, state restored correctly, no playback after permanent loss, focus request succeeds when FGS active, no `AudioHardening` failures in logcat/dumpsys | Fix focus state machine/attributes/FGS start timing; never resume on permanent loss |
| **A4 Bluetooth/route hot-plug** | A2DP, wired, speaker, route changes | Connect BT speaker before play, disconnect/reconnect while playing; unplug wired headset; change default output; run on ≥ 2 OEMs | No hard cut/click; safety fade, stream rebuild, playback continues at preserved position, correct route reported; gap bounded (target ≤ 1 s, record actual) | Improve pre-fade on route callback / pre-buffer; fallback pause-with-fade if rebuild fails; document device-specific gap |
| **A5 Codec matrix parity** | Opus/WebM, AAC/M4A, FLAC, WAV | Decode/play fixture tracks on desktop and Android via each backend; compare duration, rendered loudness, BeatGrid within tolerance, no failures; measure start latency/CPU | All four formats play on both; no dropouts; Opus highest-risk passes; lossless formats bit-exact; lossy PCM differences within tolerance | Decoder fallback (MediaCodec ↔ bundled libopus ↔ Symphonia); no platform-specific feature removal |
| **A6 beat-this Android** | Analysis accuracy, CPU, thermal, memory | Compile `beat-this` 1.1.0/rten for aarch64; run small (10 MB) and full (83 MB) models on labelled ≥ 20 track corpus on target phone; measure analysis wall time, peak memory, app CPU, thermal throttling during 30-min repeated analysis, cache hits | Beat F1 ≥ 0.90, downbeat F1 ≥ 0.80 (±70 ms); median analysis ≤ 25 % track duration; no playback underrun while analyzing; repeated analysis hits cache; memory safe on test device | Small model default if accuracy holds; if fail → G3 fallback on both platforms with owner approval; never Android-only disable |
| **A7 Loudness parity/true peak** | `ebur128` shared | Run `ebur128` on fixture PCM on desktop and Android; compare to FFmpeg 9.1 `ebur128` oracle; verify true-peak guard ceiling on hot tracks | Integrated Δ ≤ 0.1 LU vs oracle for same PCM (cross-decoder ≤ 0.3 LU), gain identical for identical PCM, true-peak guard never exceeded, static gain only | Pin analyzer version/algorithm; if true peak/accuracy fails, evaluate LGPL `libavfilter` dynamic fallback with compliance review or pure-Rust fix |
| **A8 Transition/DSP parity** | All 6 candidates + biquad + fades | Render identical PCM/`BeatGrid` fixture through `RenderCore` on desktop and Android instrumentation; hash PCM outputs; verify Director decision JSON identical for scenario snapshots | All candidates present and produce matching renders (bit-identical for same PCM/f32 target, else tight tolerance); Director decisions identical; 150 ms safety fade verified | Fix shared code; never patch DSP per platform |
| **A9 Packaging/security** | APK/AAB, 16 KB, W^X, licences, FGS policy | `zipalign -c -P 16 -v 4`, `check_elf_alignment.sh`, APK Analyzer; inspect no executable binaries; `dumpsys` FGS type; notice list | 16 KB aligned `arm64-v8a`/`x86_64`; no `execve` of downloaded binaries; FGS declared; third-party notices complete | Rebuild prebuilt `.so` with NDK r28+/flags, upgrade AGP; remove non-compliant artifacts |
| **A10 Service/process lifecycle** | Tauri plugin + service, Activity destroy/relaunch, crash recovery | Start party, destroy/swipe Activity while playing, relaunch; kill process (no FGS? forced-stop) and reopen; verify `ndk_context`, engine recovery, paused SQLite state | Playback survives Activity destruction; relaunch reattaches UI and state; after process death party recovers paused/no auto-blast; `cpal` init no panic | Initialise `ndk_context` from service Application context; fix Tao/Tauri integration; verify `minSdk 26` |

Additional tests: prefetch/cache LRU and eviction pinned-track checks; cache-only mode; 16 KB emulator
run (`adb shell getconf PAGE_SIZE` = 16384); Android 17 `adb shell cmd audio set-enable-hardening
throw` + `adb dumpsys audio`; permission denial (notifications) does not break FGS/media session.

---

## 10. Concrete recommendation, spike plan and impact

### 10.1 Recommended architecture (decision for ADR / `004-playback-engine`)

1. **`party-audio` becomes platform-neutral at its core.**
   - Move all mixer/DSP/transport/fade/transition logic into a pure `RenderCore` (no `cpal`, no
     `rodio`, no Android types). It consumes `PcmSource` frames and produces f32 stereo frames.
   - Introduce traits:
     ```rust
     pub trait AudioOutput: Send {
         fn default_config(&self) -> Result<OutputConfig, AudioError>;
         fn open(&mut self, cfg: &OutputConfig) -> Result<(), AudioError>;
         fn start(&mut self) -> Result<(), AudioError>;
         fn pause(&mut self) -> Result<(), AudioError>;
         fn clock(&self) -> OutputClock;              // timestamps / frames rendered
         fn drain_events(&mut self) -> Vec<OutputEvent>; // Xrun, RouteLost, RouteChanged, Error
         fn enumerate_devices(&self) -> Result<Vec<OutputDevice>, AudioError>;
     }
     pub trait PcmDecoder: Send {
         fn probe(path: &Path) -> Result<MediaInfo, DecodeError>;
         fn open(path: &Path, opts: DecodeOptions) -> Result<Box<dyn PcmStream>, DecodeError>;
     }
     ```
     (Names/signatures are indicative; exact API frozen in `004-playback-engine`.)
   - `Engine<O: AudioOutput, D: PcmDecoder>` owns two decks, transition queue, analysis results
     (from `party-media`), prefetch handoff and event/audit emission. Platform selection happens at
     composition root (`party-node`) via `cfg(target_os = "android")`.
2. **Desktop backend** stays `cpal`/`rodio` + Symphonia 0.6.1, with libmpv2 7.0.1 fallback behind
   `PcmDecoder` if G2 fails (existing decision). Desktop keeps FFmpeg `ebur128` only as test oracle;
   the production loudness path moves to shared `ebur128` for parity.
3. **Android backend**:
   - `AudioOutput = CpalAaudioOutput` (`cpal` 0.18.2 with AAudio, `BufferSize::Default`, no
     `realtime` initially, route callbacks injected by Kotlin plugin).
   - `PcmDecoder = AndroidDecoder` composed of `SymphoniaDecoder` for AAC-LC/FLAC/WAV/PCM/MP4/
     WebM demux + Opus decoder chosen by Spike S2 (default `MediaCodecOpusDecoder` via NDK
     `AMediaExtractor`/`AMediaCodec`, fallback `LibOpusDecoder` via bundled libopus adapter).
   - `AndroidAudioService` Tauri plugin (Kotlin) owns FGS `mediaPlayback`, `MediaSession`/Media3
     session adapter, notification, `AudioManager` focus, `AudioDeviceCallback`, permission
     requests, and the JNI control bridge. Service uses `applicationContext`; Rust engine and
     `party-node`/`party-server`/tunnel live in the process; UI attaches/detaches.
4. **Shared analysis/loudness**: `beat-this` 1.1.0 + `rten` using `BeatStream` fed from the same
   decoder pipeline (no `decode`/`cli` features); `ebur128` 0.1.11 for loudness/true peak. Models:
   small (10 MB) bundled/verified; full (83 MB) optional verified download if S3 passes. Cache
   `BeatGrid`/loudness keyed by audio hash + analyzer/model version.
5. **No executables or FFmpeg/libmpv libs on Android** for MVP. `yt-dlp`/Deno/FFmpeg toolchain stays
   desktop-only; Android `002-toolchain-manager` target manages model assets only. Revisit only if
   S2/S3 fail and the owner approves a licensed native fallback.
6. **Minimum SDK 26**, 16 KB-aligned native libs, FGS `mediaPlayback` declarations and Play Console
   policy entry, licence notices for any bundled libopus/model files.

### 10.2 Spike plan (ordered, concrete)

| Step | Deliverable | Method / exit criterion | Fallback if failed |
|---|---|---|---|
| **S0 – Refactor gate** | `party-audio` `RenderCore` + `AudioOutput`/`PcmDecoder` traits + shared golden fixtures; `party-media` loudness switched to `ebur128` with FFmpeg oracle test; `beat-this` stream path fed PCM | `cargo test --workspace`; golden renders for all 6 candidates/fades/biquads on desktop; identical Director snapshots | Fix shared core before any Android integration (no platform-specific DSP) |
| **S1 – Android audio I/O + Tauri service** | Tauri 2.13.1 Android app with Kotlin plugin, FGS mediaPlayback + MediaSession notification + focus + device callback, JNI bridge, `cpal` AAudio playback; `minSdk 26`; test Activity destroy/relaunch (Tao 0.38 `ActivityRequested`) | A1, A3, A4, A10 pass on device(s); record xruns/CPU/route gap/focus; confirm `ndk_context` works after Tao init and service-owned init | Direct `ndk::audio` AAudio output backend behind `AudioOutput`; platform `MediaSession` + custom notification if Media3 `SimpleBasePlayer` adapter is too complex; initialise `ndk_context` in service |
| **S2 – Decoder bake-off** | Fixture harness + Android decoder implementations (MediaCodec Opus/AAC/FLAC, Symphonia + bundled libopus) measured on ≥ 2 OEM devices; APK 16 KB/alignment size report | Section 4.6 exit criteria; chosen default + tested fallback wired behind `PcmDecoder`; A5/A9 evidence | If MediaCodec fails → bundled libopus primary; if libopus adapter build fails → MediaCodec primary; if both fail → evaluate LGPL FFmpeg libs with compliance review + owner approval |
| **S3 – Analysis/loudness on device** | `beat-this` (small and full) + `ebur128` compiled/run on Android; labelled corpus; thermal/CPU/memory report; model delivery manifest | A6/A7 pass; `BeatGrid`/gain cached; no underrun while analyzing; record Android numbers alongside desktop G3 | Small model default if accuracy passes; if G3 fails → owner decision: both-platform timed-fade profile or alternative analyzer; never Android-only gap |
| **S4 – Background soak/parity** | Automated/manual harness for locked screen 30+ min, guest vote while locked, tunnel, BT route change, phone call, Android 17 hardening (`set-enable-hardening throw`), swipe Activity + relaunch; parity suite run on desktop and Android | A2, A4, A8, A10 + full parity matrix pass; evidence recorded in gate register and ADR | Fix lifecycle/route/focus; document vendor-specific battery kill and test on another OEM; block release until pass |

### 10.3 Impact on `party-audio`, `party-node`, `apps/master` and existing specs

- **New/changed code layout (target)**:
  - `crates/party-audio/src/core/` — pure `RenderCore`, deck, fades, transition executor, biquad
    chains, static gain (shared).
  - `crates/party-audio/src/output/{mod.rs, cpal.rs}` — `AudioOutput` trait, desktop `cpal`/`rodio`
    adapter, Android AAudio adapter (same crate, cfg-selected).
  - `crates/party-audio/src/decode/{mod.rs, symphonia.rs, libmpv.rs, android.rs}` — `PcmDecoder`
    trait; desktop Symphonia/libmpv; Android Symphonia + MediaCodec/libopus.
  - `crates/party-audio/src/android/` or `crates/party-node` JNI exports — thin JNI functions for
    the Kotlin plugin (control/state only, no PCM copies if decoder stays native).
  - `apps/master/src-tauri/` Tauri plugin `android-audio` (Kotlin `PlaybackService`,
    `MediaSession`/notification, focus, route callbacks, permissions, JNI bridge; Rust plugin crate
    exposing commands/events).
  - `crates/party-media`: loudness module using `ebur128`; analysis using `beat-this` `BeatStream`
    with PCM from decoder abstraction; Android model manifest/assets.
- **Existing specs/docs to update (not edited in this research branch; next actions for owning
  specs)**:
  - `docs/architecture.md`: platform scope “desktop Master” → desktop + Android Master; audio
    section: shared `RenderCore`, backend traits, Android AAudio/MediaCodec/libopus, FGS/background
    requirement, parity rule; storage layout mapping to `filesDir`/`cacheDir`; add Android to
    component diagram/decoder notes.
  - `.specify/memory/constitution.md` (owner amendment required): Platform scope line currently says
    “desktop Master (Linux, Windows, macOS). No native guest app in the MVP.” Add Android Master and
    strict parity/background requirement without weakening principles (owner approval required; not
    changed here).
  - `specs/002-toolchain-manager`: add Android target that manages **model assets only** (no
    binaries), APK bundled native lib notices, pinned model checksums, no yt-dlp/Deno/FFmpeg for
    Android; update target mapping (`android/aarch64`, `android/x86_64`) semantics.
  - `specs/003-media-resolver`: Android providers (host-configured Invidious, SoundCloud official
    API), cache paths via app-specific storage, PCM decode abstraction for analysis, `beat-this`
    stream input, `ebur128` loudness, model delivery, Android prefetch/cache-only behaviour.
  - `specs/004-playback-engine`: backend traits/platform modules, shared DSP/parity acceptance
    tests, Android FGS service/JNI plugin, audio focus/route/hot-plug state machine, minSdk 26,
    16 KB packaging, G2/G3 Android extensions, real-device gates A1–A10, fallback decisions from
    section 10.3.
  - `specs/release-hardening`: Android real-device soak (A2/A4/A9/A10), Play Console FGS
    declaration, 16 KB alignment, licence/notices (libopus/models/MPL), backup/restore and
    low-storage behaviour.
  - `docs/m0-gates.md`: extend G2 (audio decode/fades/CPU/xrun) and G3 (beat-this accuracy/CPU/
    thermal/caching) with Android target hardware evidence; do not mark passed without dated
    evidence.
- **Owner decision points**: (1) Android `minSdk` raise to 26; (2) approval of bundled `libopus`
  `.so` and model sizes in APK (small 10 MB bundled; full 83 MB optional download); (3) whether
  local-file import is in Android MVP scope (SAF flow) or API/cache-only; (4) constitutional
  platform-scope amendment and ADR recording these choices.

---

## 11. Open uncertainties (must be resolved by spiked evidence, not assumed)

1. `cpal` 0.18.2 AAudio inside Tauri 2.13.1/tao 0.38: context init order, service restarting without
   Activity, and whether `cpal` needs any changes for route-change notifications. **Spike S1/A10.**
2. `cpal` AAudio hot-plug rebuild behaviour (old stream close/state wait timeouts, gap length,
   A2DP quirks per OEM). **Spike S1/A4.**
3. `cpal` `realtime` feature vs default on real phones for 30-min playback (power/thermal/xruns).
   **Spike S1/A1/A2.**
4. MediaCodec Opus/AAC/FLAC availability and stability across API 26+ OEM devices; NDK media
   bindings coverage; `AMediaExtractor` WebM/Opus + M4A/AAC handling. **Spike S2/A5.**
5. `symphonia-adapter-libopus` 0.3.0 cross-compilation to Android/NDK, 16 KB alignment, output
   correctness vs libopus reference. **Spike S2/A5/A9.**
6. `beat-this` 1.1.0/rten compilation and performance/thermal/memory on Android; small vs full
   model accuracy on the real G3 corpus. **Spike S3/A6.**
7. `ebur128` 0.1.11 true-peak agreement with FFmpeg 9.1 oracle and CPU on phone. **Spike S3/A7.**
8. Media3 `MediaSessionService` with a custom `SimpleBasePlayer` adapter vs platform `MediaSession`
   + `MediaStyle` notification in a custom FGS (notification/Bluetooth media buttons/Android 17
   best practice vs complexity). **Spike S1/S4.**
9. Tauri/tao 0.38 ActivityRequested/relaunch flow and `ndk_context` with FGS-owned process.
   **Spike S1/A10.**
10. Play Store/legal review of bundling libopus/models and FGS Play Console declaration.
    **Action in release-hardening; legal review before Play submission.**
11. Android 17 background audio hardening on real Android 17 device with `set-enable-hardening
    throw`; vendor battery management killing FGS. **Spike S4/A2/A3.**

---

## 12. Source index (all accessed 2026-12-25)

**cpal / Tauri / Tao**
- cpal 0.18.2 README: https://github.com/RustAudio/cpal/blob/v0.18.2/README.md
- cpal AAudio backend source: https://github.com/RustAudio/cpal/blob/v0.18.2/src/host/aaudio/mod.rs
- cpal AAudio JNI helpers: https://github.com/RustAudio/cpal/blob/v0.18.2/src/host/aaudio/java_interface/utils.rs
- cpal CHANGELOG: https://github.com/RustAudio/cpal/blob/v0.18.2/CHANGELOG.md
- cpal crates.io: https://crates.io/crates/cpal/0.18.2
- cpal issue #720: https://github.com/RustAudio/cpal/issues/720
- ndk-context docs: https://docs.rs/ndk-context/latest/ndk_context/
- Tauri 2.13.1 dependencies: https://crates.io/crates/tauri/2.13.1
- Tauri mobile plugin development: https://v2.tauri.app/develop/plugins/develop-mobile/
- Tao 0.36.0 release notes: https://tauri.app/release/tao/v0.36.0/
- Tao 0.38.0 release notes: https://tauri.app/release/tao/v0.38.0/

**Android platform**
- AAudio guide: https://developer.android.com/ndk/guides/audio/aaudio/aaudio
- Audio latency guide: https://developer.android.com/ndk/guides/audio/audio-latency
- Supported media formats: https://developer.android.com/media/platform/supported-formats
- NDK media APIs (`AMediaCodec`, `AMediaExtractor`): https://developer.android.com/ndk/reference/group/media
- Android 10 W^X / execute permission change: https://developer.android.com/about/versions/10/behavior-changes-10
- 16 KB page size guide: https://developer.android.com/guide/practices/page-sizes
- Foreground service types: https://developer.android.com/develop/background-work/services/fgs/service-types
- FGS background-start restrictions: https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start
- Android 17 background audio hardening: https://developer.android.com/about/versions/17/changes/bg-audio
- Audio focus guide: https://developer.android.com/media/optimize/audio-focus
- AudioDeviceCallback: https://developer.android.com/reference/android/media/AudioDeviceCallback
- AudioManager: https://developer.android.com/reference/android/media/AudioManager
- Notification permission (media session exemption): https://developer.android.com/develop/ui/views/notifications/notification-permission
- App-specific storage / scoped storage: https://developer.android.com/training/data-storage/app-specific

**Playback / decoding / Media3**
- Symphonia 0.6.1 README: https://github.com/pdeljanov/Symphonia/blob/v0.6.1/README.md
- Symphonia 0.6.1 docs: https://docs.rs/symphonia/0.6.1/symphonia/
- Symphonia crates.io: https://crates.io/crates/symphonia/0.6.1
- symphonia-adapter-libopus docs: https://docs.rs/symphonia-adapter-libopus/latest/symphonia_adapter_libopus/
- ndk crate 0.9 media module: https://docs.rs/ndk/latest/ndk/media/index.html
- Media3 releases/version: https://developer.android.com/jetpack/androidx/releases/media3
- Media3 ExoPlayer supported formats: https://developer.android.com/media/media3/exoplayer/supported-formats
- Media3 background playback (MediaSessionService): https://developer.android.com/media/media3/session/background-playback
- Media3 licence: https://github.com/androidx/media/blob/release/LICENSE
- FFmpeg legal/licence: https://ffmpeg.org/legal.html
- mpv Copyright: https://github.com/mpv-player/mpv/blob/master/Copyright
- libopus COPYING: https://github.com/xiph/opus/blob/main/COPYING

**Analysis / DSP / loudness**
- beat-this README (models, stream, benchmarks): https://github.com/danigb/beat-this-rs/blob/main/README.md
- beat-this 1.1.0 docs: https://docs.rs/beat-this/1.1.0/beat_this/
- beat-this crates.io: https://crates.io/crates/beat-this/1.1.0
- rten crates.io: https://crates.io/crates/rten
- ebur128 README: https://github.com/sdroege/ebur128/blob/master/README.md
- ebur128 0.1.11 docs (Mode, true_peak): https://docs.rs/ebur128/0.1.11/ebur128/ and https://docs.rs/ebur128/0.1.11/ebur128/struct.Mode.html
- ebur128 crates.io: https://crates.io/crates/ebur128/0.1.11
- biquad 0.6.0 crates.io: https://crates.io/crates/biquad/0.6.0
- rodio 0.23.0 crates.io: https://crates.io/crates/rodio/0.23.0
