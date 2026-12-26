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

## Produced artifacts

Copied to `dist/linux-arm64/` (git-ignored):

| Artifact | Size | Notes |
|---|---|---|
| `party-player-master` | 40.2 MiB (42,116,912 B) | ELF 64-bit ARM aarch64 PIE, dynamically linked |
| `party-player-master_0.1.0_arm64.deb` | 14.6 MiB (15,342,546 B) | Debian/Ubuntu arm64 package |
| `party-player-master-0.1.0-1.aarch64.rpm` | 14.6 MiB (15,347,178 B) | Fedora/RHEL aarch64 package |
| `SHA256SUMS` | — | Checksums for all three files |

At build time the Tauri release compiled `tauri 2.13.1`, `innertube-rs 0.15.0`,
`rsoundcloud 0.2.6`, `rodio 0.23.0`, `cpal 0.18.2`, `symphonia 0.6.1`, `opus-decoder 0.1.1`,
`biquad 0.6.0`, `axum 0.8.9`, `mdns-sd 0.23.1`, `opentunnel 0.7.0`, `party-core`, `party-node`,
`party-media`, `party-audio`, `party-server` and `party-tunnel` for aarch64. `party-toolchain`
is no longer linked into the Master app.

Current `SHA256SUMS` (2026-12-26, MVP v2: fair queue, progressive playback, search/thumbnails, TV screen, audio reliability):

```text
bfab10b1aa6f6544205530c9c40b829fc3b1ce37ad08e60478a71a3f5cc6f5e4  party-player-master
ceccb3aa99a304c295c6a2bbb7c5a45806bc03fdc4e7cf0b43031483a87f0fae  party-player-master_0.1.0_arm64.deb
acae11cefa5d96e458a29d5b9521021f198af2c8b6fdf758479df3a1775da8f7  party-player-master-0.1.0-1.aarch64.rpm
```

## Smoke check

- `./dist/linux-arm64/party-player-master` launched on the host stayed alive with no crash:
  it auto-started the guest server on `0.0.0.0:<port>`; `GET /` returned HTTP 200 with the
  embedded guest page (search suggestions, infinite scroll, thumbnails, no `Or add manually`),
  `GET /screen` returned HTTP 200 with the embedded read-only TV page, and
  `GET /api/thumbnail/youtube/A2VpR8HahKc` returned HTTP 200 `image/jpeg` (proxied and cached
  live from YouTube). Unauthenticated `POST /api/search` and `/api/suggest` return HTTP 401.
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
- `cargo test --workspace`: **314 passed, 0 failed, 7 ignored** (offline workspace tests;
  ignored tests are the live provider/streaming probes). `cargo clippy --workspace --all-targets -- -D warnings`:
  clean; Tauri crate `cargo clippy --all-targets -- -D warnings`: clean.
- `party-audio` with `--features rodio --lib`: **48 passed, 0 failed, 2 ignored** (buffered
  decoding, seek, waveform, streaming reader-backed WebM/WAV tests). Live progressive checks:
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
  when active, with a one-click switch to the LAN invite link/QR. The embedded read-only
  `/screen` page can be cast to a TV; kiosk window remains available. The host can Stop party /
  Start party from the header or Settings.
- **Dynamic least-played fair queue**: pending tracks are re-ranked on every add, remove and
  completion by `played_count` ascending, then least-recently completed, then stable join
  order and submission order. Only normal track completion increments `played_count` (host
  skips, passed skip votes and failures do not). The Host is a normal approved participant
  with the same fair priority and its own played count, while retaining all moderation powers
  and never being kickable.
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
- **Search UX (Master + guest)**: larger thumbnails served through the validated same-origin
  `/api/thumbnail/{provider}/{source_id}` proxy and cached on disk; autocomplete suggestions
  while typing (`/api/suggest`); cursor pagination with infinite scroll; Master "Add music"
  search sheet can queue tracks for the Host.
- **Audio pipeline**: one persistent `MixerDeviceSink` shared by all tracks (no device reopen
  per track), explicit larger cpal buffer plus XRUN error counter, producer-thread buffered PCM
  decoding with ~0.5 s prebuffer so the audio callback never decodes or blocks, real position,
  duration, `AudioPlayer::seek`, and normalized waveform peaks (120 bins, sidecar-cached).
  UI removes expensive backdrop blurs/continuous decorative animations and throttles playback
  events/polling to reduce CPU.
- **Guest page & TV screen**: mobile-first page with instant join, search suggestions and
  infinite-scroll thumbnails, queue, skip vote, now-playing artwork, and a companion
  self-contained read-only `/screen` TV page showing now playing, real progress, QR and queue.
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
- **Audio**: pure-Rust Opus/WebM decode (`symphonia 0.6.1` + `opus-decoder 0.1.1`) and
  AAC/M4A/MP3 via Symphonia/rodio 0.23; persistent shared `MixerDeviceSink`, producer-thread
  buffered decoding (~0.5 s prebuffer), larger cpal buffer with XRUN diagnostics, real
  progress/duration/seek, normalized 120-bin waveform peaks, 1.5 s fade-in, automatic 2.0 s
  tail fade-out (with duration hint for fragmented MP4/AAC where the decoder reports no total
  duration), skip fade, pause/resume, volume; Auto-DJ transition automation/DSP primitives
  remain in `party-audio`. Reader-backed growing-file streaming supports Opus/WebM and
  AAC/fMP4/MP3 with complete-file fallback.
- **Search and thumbnails**: both Master and guest search use provider pagination cursors,
  debounced autocomplete suggestions, lazy-loaded larger thumbnails through the cached
  same-origin `/api/thumbnail/{provider}/{source_id}` proxy (HTTPS host allowlist and source-id
  validation), and infinite scroll. Only real search results can be queued; manual titles are
  rejected server-side.
- **Guest page** (self-contained inline HTML/CSS/JS, mobile-first): silent invite exchange,
  one-field nickname join, open lobby by default, search across YouTube and SoundCloud with
  thumbnails, suggestions, infinite scroll and source labels, one-tap Queue, now-playing
  artwork, queue position, skip-vote card, member chips, reconnect and friendly errors.
- **TV screen**: `/screen` read-only page (token in fragment, same session exchange) showing
  now playing artwork/title, real progress/duration, audio state, public/LAN join QR and URL,
  fair up-next queue with played counts, and room members.
- **Host console / kiosk**: single-screen afterparty UI with public OpenTunnel QR/link by
  default plus LAN toggle and TV screen link copy, now-playing hero with thumbnail, waveform
  click-to-seek, range slider and elapsed/total time, prominent Skip and Open skip vote, Add
  music search sheet (suggestions, thumbnails, infinite scroll, Add to queue), fair up-next
  queue with played counts, members with played counts and moderation, Settings sheet
  (playback, party rules, access status/public link, moderation, diagnostics), Stop/Start
  party, toasts, and a read-only big-screen kiosk window with QR.
- **CPU/performance**: no large CSS blurs/backdrop filters or continuous decorative animations
  in the Master UI, transform-only indeterminate progress, 500 ms backend monitor with ~900 ms
  playback event throttling, timer/polling reductions, and persistent Podman debug builder
  (`scripts/dev-linux-arm64.sh`) with `--debug --no-bundle` for fast dev builds.
- **Lobby**: open by default (instant join/propose), approval-required and closed available in
  Settings; host can kick an approved member (removes their turn/proposals, clears current
  playback if theirs, logs audit event).
- **Tests**: Rust workspace tests, `svelte-check` (0 errors/warnings), Tauri release build,
  live YouTube and SoundCloud probes.

Not part of this build yet: loudness/beat analysis feeding `BeatGrid` into automatic overlap
crossfades (Auto-DJ engine and planner exist; automatic playback uses timed fades), Android
target, iOS. SoundCloud uses an unofficial API whose client id/endpoints may change; encrypted
HLS variants are not decrypted.
