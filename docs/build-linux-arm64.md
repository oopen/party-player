# Linux arm64 build (M0 Master app)

**Date**: 2026-12-26 · **Host**: Fedora 45 aarch64 · **Target**: `aarch64-unknown-linux-gnu`

## Primary workflow: native host development (008)

The host now provides GTK3/WebKit2GTK4.1/libsoup3/JavaScriptCore/librsvg/OpenSSL development
packages; only `alsa.pc` is missing. Daily development should therefore run natively on the host
with incremental Cargo and Vite HMR (no container overhead):

```bash
scripts/host-env.sh        # detects ALSA; otherwise bootstraps cached alsa-lib-devel sysroot
scripts/dev-native.sh      # Tauri dev with incremental Cargo + Vite HMR
```

`scripts/host-env.sh` downloads `alsa-lib-devel` once with `dnf download` and extracts it into
`~/.cache/party-player/alsa-sysroot` (no root, no global installs), or uses system ALSA when
available. `scripts/dev-native.sh` uses the pinned root `rust-toolchain.toml` (Rust 1.101.0) and
can wrap cargo with `sccache` when present. The workspace now has one root `Cargo.lock` and one
root `target/` directory (the Tauri crate is a workspace member).

## Cached clean Podman release builds (008)

Release bundles keep using a clean rootless-Podman environment, but the builder image is pinned
by digest in [`Containerfile`](../Containerfile) (`fedora:45`, Rust 1.101.0, pnpm 12.30.1,
sccache and all Tauri OS prerequisites preinstalled). Builds reuse persistent named volumes and
never delete them:

- `party-cargo-registry`, `party-cargo-git` — Cargo downloads
- `party-rustup` — pinned Rust toolchain cache
- `party-pnpm-store` — pnpm content-addressable store
- `party-sccache` — compiler cache
- `party-cargo-target` — root Cargo target directory
- `party-node-modules`, `party-master-node-modules` — container-local node_modules

```bash
scripts/build-linux-arm64.sh   # release binary + deb/rpm -> dist/linux-arm64/ + SHA256SUMS
scripts/dev-linux-arm64.sh     # fast debug binary in the same persistent container
```

Recreating/removing the `party-builder` container preserves all named volumes; a warm second
build skips the system/Rust/pnpm downloads and reuses compiled dependencies.

Verified locally on 2026-12-26: the cold `scripts/build-linux-arm64.sh` run (pinned image build
plus release compilation) took `real 718.92s` and compiled 505 crates. After
`podman rm -f party-builder` (all 8 named volumes remained), the script recreated the container
and rebuilt in `real 99.96s` with only `party-player-master` recompiled (1 crate, no dependency
downloads), producing `dist/linux-arm64/{party-player-master,*.deb,*.rpm}` and a verified
`SHA256SUMS`.

## Android local builds (008)

The local Android SDK is completed once under `$HOME/Android/Sdk` (command-line tools 19.0,
platform-tools, platforms/build-tools 36/37.0) with a cached JDK 21 LTS under
`~/.cache/party-player/toolchains` and Gradle cache under `~/.cache/party-player/gradle`.
The existing arm64 NDK r31-beta1 is used by default; CI/local hosts without it bootstrap pinned
stable NDK `28.2.13676358` through `sdkmanager`.

```bash
scripts/android-env.sh                         # prepare/export JAVA_HOME, ANDROID_HOME, NDK_HOME
scripts/build-android-apk.sh --debug           # debug-signed installable APK (arm64) -> dist/android/
scripts/build-android-apk.sh --release         # release (signed if keystore env is set; else unsigned)
scripts/build-android-apk.sh --release --debug-sign  # optimized release signed with local debug key for testing
```

Scripts support `--target aarch64|armv7|i686|x86_64`, `--all-targets` and `--aab`. Release
signing uses temporary `gen/android/keystore.properties` generated from `ANDROID_KEYSTORE_PATH`,
`ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`; keystores/secrets are
never committed.

App and executable icons come from `src-tauri/app-icon*.svg` + `app-icon.json`; regenerate all
desktop PNG/ICO/ICNS/Windows Store assets and Android legacy/adaptive/monochrome resources, then
sync `gen/android/app/src/main/res`, with `scripts/generate-app-icons.sh` (`just icons`).

## Legacy container notes

The earlier rootless Podman notes remain useful for understanding the environment: the host
originally shipped WebKitGTK runtime libraries without the `-devel` packages required to link
Tauri, and passwordless `sudo` was unavailable, so builds ran in a `fedora:45` Podman container.
The behaviors below still apply:

- SELinux blocks a plain bind mount; use `--security-opt label=disable` (or `:Z` on the volume).
- Node 22.23.4+ satisfies SvelteKit's `>=22.17` engine requirement.
- Tauri bundles targeted: `rpm` and `deb` (no AppImage yet).
- Tauri Linux prerequisites follow the official guide: WebKitGTK 4.1, GTK 3, libsoup 3,
  librsvg, OpenSSL, `pkg-config`, a C compiler and Rust 1.101.0.
- MPRIS2 desktop media controls use `souvlaki` with its pure-Rust `zbus` backend (no C D-Bus
  development packages are required); they are skipped non-fatally when no session bus is available.

## Produced artifacts

007 anticipatory analysis + real Auto-DJ transitions build (2026-12-26 17:21), copied to
`dist/linux-arm64/` (git-ignored):

| Artifact | Size | Notes |
|---|---|---|
| `party-player-master` | 52.7 MiB (55,307,544 B) | ELF 64-bit ARM aarch64 PIE, dynamically linked (includes local ONNX runtime/models support) |
| `party-player-master_0.1.0_arm64.deb` | 19.0 MiB (19,949,422 B) | Debian/Ubuntu arm64 package |
| `party-player-master-0.1.0-1.aarch64.rpm` | 19.0 MiB (19,954,070 B) | Fedora/RHEL aarch64 package |
| `SHA256SUMS` | — | Checksums for all three files |

At build time the Tauri release compiled `tauri 2.13.1`, `innertube-rs 0.15.0`,
`rsoundcloud 0.2.6`, `rodio 0.23.0`, `cpal 0.18.2`, `symphonia 0.6.1`, `opus-decoder 0.1.1`,
`rubato 3.0.0`, `souvlaki 0.9.3` (zbus MPRIS2), `biquad 0.6.0`, `axum 0.8.9`, `mdns-sd 0.23.1`,
`opentunnel 0.7.0`, `party-core`, `party-node`, `party-media`, `party-audio`, `party-analysis`,
`party-server` and `party-tunnel` for aarch64. `party-toolchain` is no longer linked into the
Master app.

Current `SHA256SUMS` — 007 build (2026-12-26: anticipatory multi-track prefetch independent from
playback, startup model warmup, local analysis ahead of metadata, real dual-deck Auto-DJ tail
transitions with cut/crossfade/effects and seamless chained promotion of incoming tracks,
Smart/Smooth/Off profile behavior, `party://insights` cache/analysis/BPM/style/transition badges
in Master, plus all prior 003/004/005/006 features):

```text
b04d8013ee18a8c6c15dc915bc42ddd495a00c8ccba010747b6068046847094d  party-player-master
b15d78dea241e6a7959aa99bc64483fb3d7c736638cd4537f6a16aed7478725b  party-player-master_0.1.0_arm64.deb
e1e1b390aeaf32f8a7029133eba48ca9240184bf0c72e7f48f0272d9924481e7  party-player-master-0.1.0-1.aarch64.rpm
```

## Smoke check

- `./dist/linux-arm64/party-player-master` launched on the host stayed alive with no crash:
  it auto-started the guest server on an ephemeral `0.0.0.0:<port>` (observed `34033` in the
  007 build smoke run).
  - `GET /` -> HTTP 200, `content-type: text/html; charset=utf-8`,
    `cross-origin-resource-policy: same-origin`, 137,509 B; body contains the WebSocket-first
    guest page (`bindThumbImage`, `queue-round`, `/ws`, round/badge UI, **Show TV screen**,
    full-page search, `truncateProposalTitle`, `MAX_PROPOSAL_TITLE_CHARS = 120`) with no Ping
    message handler; its inline script passed `node --check`.
  - `GET /screen` -> HTTP 200, `content-type: text/html; charset=utf-8`,
    `cross-origin-resource-policy: same-origin`, 77,908 B; body contains the unified kiosk-style
    party screen (`new WebSocket`, `route-tunnel`, `copy-invite-btn`, `share-invite-btn`,
    `data:image/svg+xml`, fullscreen/cursor auto-hide) with no raw invite URL printout and no
    Ping; its inline script passed `node --check`.
  - `GET /api/thumbnail/youtube/A2VpR8HahKc` -> HTTP 200, `content-type: image/jpeg`,
    `cross-origin-resource-policy: cross-origin`, `cache-control: public, max-age=86400`,
    81,613 B (1280x720 JPEG, SHA-256
    `20e24b423845b7619634c571fac030e59870dc35b0013e8115019bdd8095b713`) — verified in 006
    smoke (JPEG size/hash unchanged from cached 005 smoke; new headers confirmed).
  - Unauthenticated `POST /api/search`, `POST /api/suggest` and `GET /api/invite` -> HTTP 401
    `{"ok":false,"error":"unauthorized"}`.
- MPRIS2 verified under `dbus-run-session`: `busctl --user list` showed
  `org.mpris.MediaPlayer2.partyplayer` owned by `party-player-master`, and `busctl --user
  introspect org.mpris.MediaPlayer2.partyplayer /org/mpris/MediaPlayer2` exposed
  `org.mpris.MediaPlayer2` (`Identity="Party Player"`, `CanQuit=true`, `CanRaise=true`) and
  `org.mpris.MediaPlayer2.Player` (Play/Pause/PlayPause/Next/Previous/Seek/SetPosition,
  `PlaybackStatus="Stopped"`, `CanControl=true`, `CanSeek=true`, writable `Volume=1`).
  Without a session bus the service is skipped non-fatally. The launched binary stopped cleanly
  on `SIGTERM` (no lingering process or listening port).
- Startup cache cleanup verified with a dummy `.part` in the audio cache: stderr logged
  `removed 1 orphaned partial download(s) from cache` and the file was gone.
- Real OpenTunnel roundtrip on the host: `TunnelManager::new(OpenTunnelProvider::new())` opened
  a public `https://…opentunnel.xyz` route to a loopback HTTP server; `curl` reached the local
  server on the first attempt (`hello-tunnel`) and `TunnelManager::stop()` cleaned up the route.
- Live provider probes (run sequentially): `innertube_live` downloaded Opus/WebM itag 251
  (5,216,064 bytes, SHA-256 `f8093d5e...c0518c3b8`) and AAC/M4A itag 140 (5,186,748 bytes);
  `innertube_matrix_live` downloaded 8/8 diverse official music videos; the ignored
  `live_alternate_clients` probe downloaded via the VISIONOS fallback client; `soundcloud_anon_live`
  searched, resolved, downloaded with segment progress, reused cache, and cancelled a download
  with `MediaError::Cancelled` leaving no partial file.
- Live waveform probe (release, cached 20,654,701 B No Logo Live Session WebM `_ZSe6FsON7Q`):
  `analyze_waveform_with_duration` produced **128/128 non-zero peaks, max 1.000, decoded
  duration 1225.01 s** in 822,097 ms; the vendored `opus-decoder` patch avoids the debug
   shift-overflow panic on the long live Opus stream.
- `cargo test --workspace`: **328 passed, 0 failed, 8 ignored** (offline workspace tests,
  including realtime WS snapshot/playback/presence/invite broadcasts, presence 60 s grace
  expiry, Ping removal, `/api/invite` auth + tunnel QR, thumbnail CORP/cache headers, unified
  screen markers, Opus WebM fixture analysis regression, JS syntax checks and lock-free seek
  tests; ignored tests are the live provider/streaming probes + local ONNX probe).
  `cargo clippy --workspace --all-targets -- -D warnings`: clean; Tauri crate `cargo clippy
  --all-targets -- -D warnings`: clean; Tauri lib unit tests **4 passed** (waveform peak
  validation + `.waveform.v3` cache validation/regeneration + loopback party-screen URL +
  Smart/Smooth/Off Auto-DJ plan and intro-cut).
- `party-audio` with `--features rodio --lib`: **53 passed, 0 failed, 2 ignored** (buffered
  decoding, lock-free seek responsiveness/stale cancellation, waveform decoded duration,
  streaming reader-backed WebM/WAV tests, dynamic automation source + attach/promote/chained
  tail transition tests). Live progressive checks:
  SoundCloud HLS fMP4/AAC and YouTube WebM/Opus both decoded samples from the growing file before
  download completion; `streaming_live` verified byte publishing and cancellation cleanup;
  `innertube_live` and `soundcloud_anon_live` passed (Opus 5,216,064 B SHA-256 `f8093d5e...c0518c3b8`,
  AAC 5,186,748 B, SoundCloud "Get Lucky" 3,005,996 B `.m4a`).
- Frontend: `pnpm --dir apps/master check` (0 errors, 0 warnings) and
  `pnpm --dir apps/master build` (adapter-static SPA written to `apps/master/build`).

## Scope of this build

On launch the Master app starts the party automatically without any activation screen:

- **Automatic runtime**: embedded guest web server (`party-server`, axum), QR invite with
  LAN URL, `_partyplayer._tcp.local.` mDNS advertisement, and an OpenTunnel route
  (`party-tunnel`, embedded `opentunnel 0.7.0`, random route name, torn down on stop/exit).
  Tunnel failures are non-blocking and surfaced as a friendly notice while LAN joining keeps
  working. The host console and unified party screen show the OpenTunnel invite link/QR by
  default when active, with a one-click switch to the LAN invite QR (LAN/Tunnel selector). In
  Master, the Invite card is sticky at the bottom of the left sidebar with a large borderless
  QR, Share/Copy link and LAN/Tunnel toggle (the raw URL is not displayed); **Share** exposes
  the runtime (Start/Restart/Stop with confirmations), network status, LAN + OpenTunnel TV
  screen links with QR/copy and opens the unified `/screen` party-screen window.
- **Sliding fair rounds, ordering & analysis**: pending titles are grouped into sliding rounds
  with one title per participant per round and unlimited pending additions across rounds. A late
  participant joins the active round before future rounds; host removal frees the slot. Titles in
  each round are ordered by BPM/style/energy/cut cost with an anchored chain from the previous
  round's last title and cascading re-sorts; Up next shows `Round N` separators and BPM/style
  badges. A new `party-analysis` crate runs local **Beat This! ONNX** (beats/downbeats/BPM) and
  **PANNs MobileNetV2 AudioSet ONNX** (style probabilities/tags) via pure-Rust `rten`, with DSP
  fallback, SHA-256-verified model downloads to app cache and `.analysis.v1` sidecars. Keyless
  **ReccoBeats** enrichment is enabled by default, cached and circuit-broken, and toggleable in
  Settings. The analysis worker prioritizes the current track then pending rounds. Host moderation
  can remove pending tracks with an audit entry; lifetime `played_count` remains statistics only.
  An in-memory playback history (newest-first, up to 50 entries) powers the History tab with
  one-click Replay reusing cached audio/analysis.
- **Automatic playback controller**: when the queue receives a proposal, the first turn starts
  automatically; track end, host Skip, or a passed skip vote advances to the next ranked turn
  and starts audio without manual Start round / Next turn buttons. The next ranked pending
  track is prefetched while the current track plays. Failed resolution/download/playback skips
  to the next track and shows a friendly notice; stale downloads are discarded if the track
  changed.
- **Progressive playback**: when a track is not cached yet, SoundCloud (HLS fMP4/AAC or MP3)
  and YouTube (Opus/WebM) downloads start playing from a growing temporary cache file as soon
  as enough bytes are available, while the download continues in parallel; the completed file
  is then published atomically to the cache and wave-form peaks are computed. Any decoder
  unable to stream falls back to the complete-file download path. Orphaned `.part` files are
  removed on startup and the audio cache is pruned to 2 GiB.
- **Search UX (Master + guest)**: high-resolution thumbnails everywhere with fallback, served
  through the validated `/api/thumbnail/{provider}/{source_id}` proxy and cached on disk with
  cache v2. That route alone returns `Cross-Origin-Resource-Policy: cross-origin` so the Tauri
  WebView can load loopback artwork while other routes stay `same-origin`; `TrackThumb` and
  `NowPlayingBackdrop` key load state by `src` without an effect-reset race. Autocomplete
  suggestions while typing (`/api/suggest` in guest, `searchMusicSuggestions` in Master);
  provider filters; cursor pagination with infinite scroll; local recent-search history in
  Master. Master has an always-visible top search input (no hidden modal) and can queue tracks
  for the Host with Added/Queued/dedupe feedback.
- **Audio pipeline**: one persistent `MixerDeviceSink` shared by all tracks (no device reopen
  per track), explicit larger cpal buffer plus XRUN error counter, producer-thread buffered PCM
  decoding with ~0.5 s prebuffer so the audio callback never decodes or blocks, real position,
  duration, and non-blocking `AudioPlayer::seek`: decoder open/seek/prebuffer run outside the
  active mutex with a generation token so stale seeks are discarded and status/stop stay
  responsive; streaming tracks report `seekable=false` until the completed file is relinked.
  Waveform analysis returns 128 normalized peaks plus the decoded duration fallback; sidecars
  are `.waveform.v3` JSON metadata validated against file size/peaks and regenerated when stale,
  with a local patch in `vendor/opus-decoder` for an upstream debug shift-overflow panic.
  UI removes expensive backdrop blurs/continuous decorative animations and throttles playback
  events/polling to reduce CPU.
- **Auto-DJ & analysis**: `Off / Smooth / Smart` (Smart default) with persisted Settings and
  ReccoBeats toggle; Smart allows intro/outro cuts up to `min(60 s, 40 % duration)` on trusted
  downbeats and attaches real dual-deck tail transitions to the playing track (bar/bass-swap/
  filter-sweep crossfade, downbeat cut or beat-aligned/plain fades); Smooth uses fades/crossfades
  only without cuts/effects, Off keeps standard single-track fades. When both current and next
  tracks are cached/analyzed, the transition is scheduled early with exact cues/timings, the
  incoming deck starts at `incoming_play_at_secs` with its intro cut, the outgoing deck stops at
  `outgoing_end_secs`, and the incoming deck is promoted to normal playback so every following
  transition chains without restarting audio. Missing readiness or queue changes cancel/fallback
  to plain fades safely. Prefetch runs independently from playback state and downloads pending
  tracks round-by-round in queue order (prioritizing current startup); models warm at startup and
  cached audio is analyzed locally before ReccoBeats metadata. Local `party-analysis` runs Beat
  This! (small ONNX, MIT) + PANNs MobileNetV2 AudioSet ONNX (CC BY 4.0) via pure-Rust `rten` with
  SHA-256 model downloads and `.analysis.v1` sidecars; DSP and keyless ReccoBeats enrichment
  (enabled by default, cached/circuit-broken) provide graceful fallback. Audio is decoded once
  per analysis: WebM/Ogg Opus via `party-audio` streaming decoder + bounded resampling (32 kHz /
  22.05 kHz), MP3/AAC/M4A via Symphonia; the analysis worker recovers poisoned mutexes and turns
  panics into per-track errors, and PANNs samples at most 8 evenly spaced 10 s windows with
  cooperative pauses to keep CPU/battery usage bounded on ARM devices. No audio uploads and no
  time-stretch.
- **Track insights**: Tauri emits `party://insights` (`TrackInsightDto`) with per-track cache
  state/progress, analysis state/source/confidence, BPM/style and the active transition
  plan/style/reasons; Master Up next, Now Playing dock and the expanded modal show live badges.
- **Skip voting**: a guest Skip click is an automatic **Yes** vote (opens or joins the vote) and
  Keep is **No**; absence counts as keep. Passing requires a strict majority of eligible voters
  (`yes > eligible/2`), with one final vote per member and one motion per track. The host keeps
  the direct Skip override in Master; Master no longer shows separate Vote/Yes/Keep controls.
  A passed skip cancels any active download and does not increment `played_count`; the grace
  window is preserved.
- **Guest client**: simplified 3-tab app (**Search / Queue / Room**) with a fixed
  now-playing + Skip bar and a thumbnail-backed player sheet. Search is a full-page scrollable
  search with sticky input, suggestions, provider filters, thumbnails and infinite scroll;
  Queue shows the fair queue and skip vote details; Room shows simplified members/presence and
  the TV link. Join actions are queued until the WebSocket is OPEN, the server sends a direct
  `joined` acknowledgement (participant id, display name, pending, role) before the snapshot,
  duplicate joins are idempotent, and `/api/me` recovers identity on timeout/reconnect without
  any display-name matching. Mobile polish: reconnect banner, safe-area insets, remembered
  nickname, swipe-down/tap sheet dismissal and optional haptics. Embedded guest/TV scripts are
  checked with `node --check` in server integration tests.
- **TV/party screen**: `/screen` is a self-contained read-only page with robust token/session
  handling (`#token`, `#t=token`, reuses an existing guest session), artwork backdrop, real
  progress with waveform/linear fallback, join QR/URL, queue and compact presence, plus a
  fullscreen toggle and auto-hidden cursor. It is reachable from the guest join first screen
  via **Show TV screen** and from Master **Share** (LAN + OpenTunnel links with QR/copy plus the
  kiosk window). Native Chromecast/DLNA casting is explicitly out of scope.
- **Presence & Room**: live presence through guest WebSocket connections and HTTP activity,
  pushed over `party://presence` and the guest/screen WebSocket. The host is pinned and has no
  Ping action (Ping removed end-to-end); a disconnected guest immediately becomes offline, stays
  visible for a 60 s grace period, then disappears from Room/presence without losing their
  session or queued titles, and reappears on reconnect. Pending joins, join policy and moderation
  are consolidated in Room; the party screen renders compact presence.
- **YouTube with session downloads**: search, stream resolution, and audio download/playback
  use the in-process `innertube-rs 0.15.0` session HTTP client (the cause of the old HTTP 403
  was downloading with a separate HTTP client). Downloads are streamed size-capped, SHA-256
  hashed and atomic, trying Opus/WebM (itag 251) first then AAC/M4A. On HTTP 403 the downloader
  retries the default client (3 attempts with a short backoff and fresh URL), tries the legacy
  YouTube.js range-query/stream-header request style, then falls back across `VISIONOS`,
  `ANDROID_VR` and `iOS` clients with their matching media User-Agent and top audio formats.
  Failures log a bounded diagnostic with provider, source id, title, client/itag and status.
- **Manual entries removed from guest queue**: the guest page no longer exposes an "add
  manually" form and the server rejects any proposal without a `source_id`, so unplayable
  `manual` items can no longer enter the party queue.
- **SoundCloud cancellation, progress and prefetch**: HLS downloads report segment progress via
  `download_audio_with_progress`, support cooperative cancellation (skip, stop, kick, track
  change) with temporary `.part` cleanup, and orphaned `.part` files are removed from the cache
  at startup. While a track plays, the next fair-ranked pending track is prefetched; if it
  becomes current while prefetch is still running, playback waits for that prefetch instead of
  downloading twice. Tracks not yet cached start from their growing download file (progressive
  playback) with complete-file fallback. The UI shows `Preparing… N%` (or downloaded MB) while
  preparing.
- **Audio output**: rodio sinks disable the `Dropping DeviceSink` log message via
  `.log_on_drop(false)`.
- **Default SoundCloud without authentication**: the `SoundCloudAnonProvider` is backed by
  [`rsoundcloud`](https://github.com/barthofu/rsoundcloud) 0.2.6 (MIT, internal v2 API, public
  web client id discovered automatically). It searches tracks and downloads unencrypted HLS
  streams in-process (fMP4/AAC `init.mp4` + `.m4s` concatenated into `.m4a`, or MP3 segments
  concatenated into `.mp3`), bounded and SHA-256 verified, with local cache and duration sidecar.
  Live probe searched, downloaded and cached "Get Lucky" (3,005,996 bytes, `.m4a`). Encrypted or
  unavailable tracks are skipped/filtered. The official OAuth 2.1 + PKCE `SoundCloudProvider`
  remains available in `party-media` for hosts with approved developer credentials, and is not
  required by the app.
- **No yt-dlp / Deno toolchain in the product**: `party-toolchain` remains an experimental
  crate in the workspace but is not a dependency of the Master app and has no UI card.
- **Audio**: pure-Rust Opus/WebM decode (`symphonia 0.6.1` + patched local `opus-decoder
  0.1.1`) and AAC/M4A/MP3 via Symphonia/rodio 0.23; persistent shared `MixerDeviceSink`,
  producer-thread buffered decoding (~0.5 s prebuffer), larger cpal buffer with XRUN
  diagnostics, real progress/duration/non-blocking seek, normalized 128-bin waveform peaks with
  decoded duration fallback, 1.5 s fade-in, automatic 2.0 s tail fade-out (with duration hint
  for fragmented MP4/AAC where the decoder reports no total duration), skip fade, pause/resume,
  volume; Auto-DJ transition automation/DSP primitives remain in `party-audio`. Reader-backed
  growing-file streaming supports Opus/WebM and AAC/fMP4/MP3 with complete-file fallback.
- **Search and thumbnails**: both Master and guest search use provider pagination cursors,
  debounced autocomplete suggestions, lazy-loaded larger thumbnails through the cached
  `/api/thumbnail/{provider}/{source_id}` proxy (HTTPS host allowlist and source-id validation),
  and infinite scroll. Successful thumbnail responses carry
  `Cross-Origin-Resource-Policy: cross-origin` + `Cache-Control: public, max-age=86400`; guest
  and screen thumbnails fade in over fallbacks (never `hidden` while lazy-loading) and keyed DOM
  rows reuse loaded images. Only real search results can be queued; manual titles are rejected
  server-side. Master suggestions and guest `/api/suggest` autocomplete are covered by
  regression guards.
- **Guest page** (self-contained inline HTML/CSS/JS, mobile-first, WebSocket-first): silent
  invite exchange, one-field nickname join with queued WS actions and direct server
  acknowledgement, open lobby by default, 3 tabs (Search / Queue / Room), fixed now-playing +
  Skip bar, sticky search with suggestions, provider filters, hi-res thumbnails (fade-in over
  fallback, no hidden+lazy trap) and infinite scroll, one-tap Queue, skip vote details, live
  room presence with TV link, reconnect banner, safe areas, remembered nickname, swipe-down
  sheet and optional haptics. The authenticated `/ws` stream pushes `snapshot`, `playback`,
  `presence` and `invite`; REST is used only for bootstrap/session/search and fallback while
  disconnected. Queue groups titles under `Round N · current` separators with BPM/style badges
  and keyed DOM rows avoid flicker. First screen links to **Show TV screen**.
- **Unified party screen**: the single read-only `/screen` page (no separate Svelte `/kiosk`
  route; Master opens the loopback `/screen#token` URL) mirrors the Master kiosk presentation:
  artwork backdrop/title/waveform/progress/skip pill, round-grouped Up next with BPM/style
  badges and thumbnails, compact live presence, clock, fullscreen toggle and auto-hidden cursor.
  It is WebSocket-driven (`snapshot`/`playback`/`presence`/`invite`) with session reuse
  (`#token`, `#t=token`) and shows a large borderless QR, LAN/Tunnel selector, Copy and Share
  buttons without displaying the raw URL.
- **Host console**: responsive desktop + mobile console with four theme-grouped workspaces
  (**Search, Share, Room, Settings**) where Search is home. Desktop (≥1024 px) keeps the
  3-column layout; below 1024 px the top bar wraps search full-width, a bottom workspace nav
  replaces the sidebar, Up next / History open as a slide-over from the header badge, Invite is
  embedded in Share, and the sticky-bottom Now Playing dock keeps full-height artwork with
  wrapping controls and responsive waveform height. Desktop center column: scrollable search
  results with a sticky-bottom Now Playing dock — current artwork backdrop (dark overlay, no
  blur), full-height larger artwork, expanded-size waveform, times, Play/Pause, **Skip** only,
  volume popover and expand button; expand opens an accessible modal with large artwork, large
  waveform, Play/Pause, Skip and volume. Right column: full-height **Up next / History** tabs
  with queue duration/fairness tooltip, per-track host remove button and replayable history
  entries. Left sidebar: navigation plus a sticky-bottom Invite card with a large borderless QR
  (no displayed URL), Share/Copy link and LAN/Tunnel toggle. Share keeps runtime
  Start/Restart/Stop (with confirmations), network status, LAN/OpenTunnel TV screen links with
  QR/copy and opens the unified party-screen window; Room consolidates pending joins, join
  policy and moderation (no Ping: the host is pinned with no remote action, and disconnected
  guests disappear after 60 s); Settings holds volume, Auto-DJ info, audio diagnostics, activity
  log and app/version details. Keyboard shortcuts (Space, S, Ctrl/Cmd+K, /, Esc, M), aria-live
  announcements, local search history, add/dedupe feedback and unified loading/empty/error
  states are included. Tauri window minimum is 360×480 with `viewport-fit=cover` and safe-area
  padding; no horizontal overflow at 320 px. The party screen has artwork backdrop, waveform
  states, fullscreen and cursor auto-hide; read-only screen and toasts remain available.
- **System integration**: Linux MPRIS2 via `souvlaki 0.9.3` (pure-Rust `zbus` backend, MIT)
  publishes metadata/artwork, playback status/position/volume and routes play/pause/toggle/
  next/previous/seek/volume to host actions; unavailable D-Bus is non-fatal. The abstraction is
  ready for Android media controls later.
- **CPU/performance**: no large CSS blurs/backdrop filters or continuous decorative animations
  in the Master UI, transform-only indeterminate progress, 500 ms backend monitor with ~900 ms
  playback event throttling, timer/polling reductions, and persistent Podman debug builder
  (`scripts/dev-linux-arm64.sh`) with `--debug --no-bundle` for fast dev builds.
- **Lobby**: open by default (instant join/propose), approval-required and closed available in
  Room; host can kick an approved member (removes their turn/proposals, clears current
  playback if theirs, logs audit event).
- **Tests**: Rust workspace tests (**328 passed / 8 ignored**), rodio library tests (**53
  passed / 2 ignored**), Tauri lib tests (**4 passed**), `svelte-check` (0 errors/warnings),
  `vite build`, release build and final smoke (guest/screen pages, thumbnail CORP/cache,
  `/api/invite` 401, node `--check`, MPRIS), local ONNX probe on Opus WebM fixture (BPM 130.4,
  beats/downbeats, models loaded), live waveform probe (1225.01 s decoded duration / 128 peaks),
  plus prior live YouTube/SoundCloud probes.

Not part of this build yet: loudness/beat analysis feeding `BeatGrid` into automatic overlap
crossfades (Auto-DJ engine and planner exist; automatic playback uses timed fades), Android
target (media-control abstraction is ready for it), iOS. Native Chromecast / DLNA casting is
explicitly out of scope. SoundCloud uses an unofficial API whose client id/endpoints may change;
encrypted HLS variants are not decrypted.
