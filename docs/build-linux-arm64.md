# Linux arm64 build (M0 Master app)

**Date**: 2026-12-26 · **Host**: Fedora 45 aarch64 · **Target**: `aarch64-unknown-linux-gnu`

The host ships WebKitGTK runtime libraries but not the `-devel` packages required to link Tauri,
and passwordless `sudo` is unavailable. Builds therefore run in a rootless Podman container
based on `fedora:45` with the Tauri Linux prerequisites installed.

## Reproduce

Fast iteration: [`scripts/dev-linux-arm64.sh`](../scripts/dev-linux-arm64.sh) (or
`just dev-linux`) creates/reuses a persistent `party-builder` Podman container and runs
`pnpm tauri build --debug --no-bundle` (debug binary only, no rpm/deb). Release bundles use
[`scripts/build-linux-arm64.sh`](../scripts/build-linux-arm64.sh) (`just release-linux`), which
reuses the same persistent container and installs `rpm-build`/`dpkg` when needed. Manually:

```bash
podman run --rm --security-opt label=disable \
  -v "$PWD":/workspace -w /workspace/apps/master docker.io/library/fedora:45 bash -lc '
    dnf install -y --setopt=install_weak_deps=False \
      gcc gcc-c++ make cmake pkgconf-pkg-config webkit2gtk4.1-devel gtk3-devel \
      libsoup3-devel javascriptcoregtk4.1-devel librsvg2-devel openssl-devel \
      alsa-lib-devel curl tar xz file rpm-build dpkg nodejs npm patchelf which
    curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
    export PATH=/root/.cargo/bin:$PATH
    npm install -g pnpm@12.30.1
    pnpm install --frozen-lockfile
    pnpm tauri build
  '
```

Notes:

- SELinux blocks a plain bind mount; use `--security-opt label=disable` (or `:Z` on the volume).
- Node 22.23.4 (Fedora package) satisfies SvelteKit's `>=22.17` engine requirement.
- Tauri bundles targeted: `rpm` and `deb` (no AppImage yet).
- Tauri Linux prerequisites follow the official guide: WebKitGTK 4.1, GTK 3, libsoup 3,
  librsvg, OpenSSL, `pkg-config`, a C compiler and Rust stable.
- MPRIS2 desktop media controls use `souvlaki` with its pure-Rust `zbus` backend (no C D-Bus
  development packages are required); they are skipped non-fatally when no session bus is available.

## Produced artifacts

005 sliding rounds + Auto-DJ build (2026-12-26 16:16), copied to `dist/linux-arm64/` (git-ignored):

| Artifact | Size | Notes |
|---|---|---|
| `party-player-master` | 52.3 MiB (54,884,376 B) | ELF 64-bit ARM aarch64 PIE, dynamically linked (includes local ONNX runtime/models support) |
| `party-player-master_0.1.0_arm64.deb` | 18.9 MiB (19,841,654 B) | Debian/Ubuntu arm64 package |
| `party-player-master-0.1.0-1.aarch64.rpm` | 18.9 MiB (19,846,322 B) | Fedora/RHEL aarch64 package |
| `SHA256SUMS` | — | Checksums for all three files |

At build time the Tauri release compiled `tauri 2.13.1`, `innertube-rs 0.15.0`,
`rsoundcloud 0.2.6`, `rodio 0.23.0`, `cpal 0.18.2`, `symphonia 0.6.1`, `opus-decoder 0.1.1`,
`souvlaki 0.9.3` (zbus MPRIS2), `biquad 0.6.0`, `axum 0.8.9`, `mdns-sd 0.23.1`,
`opentunnel 0.7.0`, `party-core`, `party-node`, `party-media`, `party-audio`, `party-server` and
`party-tunnel` for aarch64. `party-toolchain` is no longer linked into the Master app.

Current `SHA256SUMS` — 005 build (2026-12-26: sliding rounds + BPM/style anchored ordering +
cascade, Up next round separators, local Beat This!/PANNs ONNX analysis + DSP + ReccoBeats default,
Auto-DJ Smart cuts 60 s/40 %, plus all prior 003/004 fixes and responsive Master):

```text
44a16fe8a86696ad72660db4c82bbd12cf7efeac5c7678020aca1460f4ecd36f  party-player-master
a592b45e52157bf218e531f1889bc5a2c9a1830808d65499520d8a2f217a7618  party-player-master_0.1.0_arm64.deb
1df793d6ab9988080c2461662550b68f9fcd0a50fd6e2cd01cb42720601146aa  party-player-master-0.1.0-1.aarch64.rpm
```

## Smoke check

- `./dist/linux-arm64/party-player-master` launched on the host stayed alive with no crash:
  it auto-started the guest server on an ephemeral `0.0.0.0:<port>` (observed `38371` in the
  005 build smoke run).
  - `GET /` -> HTTP 200, `content-type: text/html; charset=utf-8`,
    `cross-origin-resource-policy: same-origin`, 127,957 B; body contains the embedded guest page
    (`join-form`, `/ws`, **Show TV screen**, full-page search, `truncateProposalTitle`,
    `MAX_PROPOSAL_TITLE_CHARS = 120`) with no `Or add manually`; its 81,609 B inline script
    passed `node --check`.
  - `GET /screen` -> HTTP 200, `content-type: text/html; charset=utf-8`,
    `cross-origin-resource-policy: same-origin`, 33,119 B; body contains the read-only screen
    markers `[hidden] { display: none !important; }` and `fullscreen`; its 20,553 B inline script
    passed `node --check`.
  - `GET /api/thumbnail/youtube/A2VpR8HahKc` -> HTTP 200, `content-type: image/jpeg`,
    `cross-origin-resource-policy: cross-origin`, 81,613 B (1280x720 JPEG, SHA-256
    `20e24b423845b7619634c571fac030e59870dc35b0013e8115019bdd8095b713`).
  - Unauthenticated `POST /api/search` and `POST /api/suggest` -> HTTP 401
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
- `cargo test --workspace`: **331 passed, 0 failed, 7 ignored** (offline workspace tests,
  including unlimited pending queue/re-rank additions, host pending-proposal removal, in-memory
  history/replay snapshot coverage, join ack/queue/rejection, CORP headers, title length
  boundary, JS syntax checks and lock-free seek tests; ignored tests are the live
  provider/streaming probes). `cargo clippy --workspace --all-targets -- -D warnings`: clean;
  Tauri crate `cargo clippy --all-targets -- -D warnings`: clean; Tauri lib unit tests
  **2 passed** (waveform peak validation + `.waveform.v3` cache validation/regeneration).
- `party-audio` with `--features rodio --lib`: **51 passed, 0 failed, 2 ignored** (buffered
  decoding, lock-free seek responsiveness/stale cancellation, waveform decoded duration,
  streaming reader-backed WebM/WAV tests). Live progressive checks:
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
  working. The host console and TV/kiosk show the public OpenTunnel invite link/QR by default
  when active, with a one-click switch to the LAN invite QR. In Master, the Invite card is
  sticky at the bottom of the left sidebar with a large borderless QR, Share/Copy link and
  Public/LAN toggle (the raw URL is not displayed); **Share** exposes the runtime
  (Start/Restart/Stop with confirmations), network status, LAN + OpenTunnel TV screen links
  with QR/copy and the kiosk window.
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
  downbeats and falls back to plain fades when analysis or the next cached track is unavailable.
  Local `party-analysis` runs Beat This! (small ONNX, MIT) + PANNs MobileNetV2 AudioSet ONNX
  (CC BY 4.0) via pure-Rust `rten` with SHA-256 model downloads and `.analysis.v1` sidecars; DSP
  and keyless ReccoBeats enrichment (enabled by default, cached/circuit-broken) provide graceful
  fallback. No audio uploads and no time-stretch.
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
- **Presence & Room**: real online presence through guest HTTP/WS heartbeat, host pinned, a Ping
  action sends a lightweight toast to the guest; pending joins, join policy and moderation are
  consolidated in Room; TV/kiosk render compact presence.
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
  and infinite scroll. Only real search results can be queued; manual titles are rejected
  server-side. Master suggestions and guest `/api/suggest` autocomplete are covered by
  regression guards.
- **Guest page** (self-contained inline HTML/CSS/JS, mobile-first): silent invite exchange,
  one-field nickname join with queued WS actions and direct server acknowledgement, open lobby
  by default, 3 tabs (Search / Queue / Room), fixed now-playing + Skip bar, sticky search with
  suggestions, provider filters, hi-res thumbnails and infinite scroll, one-tap Queue, skip vote
  details, simplified member/presence list with TV link, reconnect banner, safe areas,
  remembered nickname, swipe-down sheet and optional haptics. First screen links to **Show TV
  screen**.
- **TV screen**: `/screen` read-only page with robust session/token handling (`#token`,
  `#t=token`, reuses an existing session) showing artwork backdrop/thumbnail/title, real
  progress and duration with waveform/linear fallback, audio state, public/LAN join QR and URL,
  fair up-next queue with played counts, compact room presence, fullscreen toggle and
  auto-hidden cursor.
- **Host console / kiosk**: responsive desktop + mobile console with four theme-grouped
  workspaces (**Search, Share, Room, Settings**) where Search is home. Desktop (≥1024 px) keeps
  the 3-column layout; below 1024 px the top bar wraps search full-width, a bottom workspace nav
  replaces the sidebar, Up next / History open as a slide-over from the header badge, Invite is
  embedded in Share, and the sticky-bottom Now Playing dock keeps full-height artwork with
  wrapping controls and responsive waveform height. Desktop center column: scrollable search
  results with a sticky-bottom Now Playing dock — current artwork backdrop (dark overlay, no
  blur), full-height larger artwork, expanded-size waveform, times, Play/Pause, **Skip** only,
  volume popover and expand button; expand opens an accessible modal with large artwork, large
  waveform, Play/Pause, Skip and volume. Right column: full-height **Up next / History** tabs
  with queue duration/fairness tooltip, per-track host remove button and replayable history
  entries. Left sidebar: navigation plus a sticky-bottom Invite card with a large borderless QR
  (no displayed URL), Share/Copy link and Public/LAN toggle. Share keeps runtime
  Start/Restart/Stop (with confirmations), network status, LAN/OpenTunnel TV screen links with
  QR/copy and the kiosk window; Room consolidates pending joins, join policy, presence/Ping and
  moderation; Settings holds volume, Auto-DJ info, audio diagnostics, activity log and
  app/version details. Keyboard shortcuts (Space, S, Ctrl/Cmd+K, /, Esc, M), aria-live
  announcements, local search history, add/dedupe feedback and unified loading/empty/error
  states are included. Tauri window minimum is 360×480 with `viewport-fit=cover` and safe-area
  padding; no horizontal overflow at 320 px. Kiosk has artwork backdrop, waveform states,
  fullscreen and cursor auto-hide; read-only TV/kiosk and toasts remain available.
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
- **Tests**: Rust workspace tests (**331 passed / 7 ignored**), rodio library tests (**51
  passed / 2 ignored**), Tauri lib tests (**2 passed**), `svelte-check` (0 errors/warnings),
  `vite build`, release build and final smoke (guest/TV pages, thumbnail CORP, unauth
  401s, node `--check`, MPRIS), live waveform probe (1225.01 s decoded duration / 128 peaks),
  plus live YouTube/SoundCloud probes.

Not part of this build yet: loudness/beat analysis feeding `BeatGrid` into automatic overlap
crossfades (Auto-DJ engine and planner exist; automatic playback uses timed fades), Android
target (media-control abstraction is ready for it), iOS. Native Chromecast / DLNA casting is
explicitly out of scope. SoundCloud uses an unofficial API whose client id/endpoints may change;
encrypted HLS variants are not decrypted.
