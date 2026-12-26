# Linux arm64 build (M0 Master app)

**Date**: 2026-12-26 · **Host**: Fedora 45 aarch64 · **Target**: `aarch64-unknown-linux-gnu`

The host ships WebKitGTK runtime libraries but not the `-devel` packages required to link Tauri,
and passwordless `sudo` is unavailable. Builds therefore run in a rootless Podman container
based on `fedora:45` with the Tauri Linux prerequisites installed.

## Reproduce

Use [`scripts/build-linux-arm64.sh`](../scripts/build-linux-arm64.sh), or manually:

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
| `party-player-master` | 39.2 MiB (41,098,440 B) | ELF 64-bit ARM aarch64 PIE, dynamically linked |
| `party-player-master_0.1.0_arm64.deb` | 14.3 MiB (14,983,458 B) | Debian/Ubuntu arm64 package |
| `party-player-master-0.1.0-1.aarch64.rpm` | 14.3 MiB (14,988,395 B) | Fedora/RHEL aarch64 package |
| `SHA256SUMS` | — | Checksums for all three files |

At build time the Tauri release compiled `tauri 2.13.1`, `innertube-rs 0.15.0`,
`rsoundcloud 0.2.6`, `rodio 0.23.0`, `cpal 0.18.2`, `symphonia 0.6.1`, `opus-decoder 0.1.1`,
`biquad 0.6.0`, `axum 0.8.9`, `mdns-sd 0.23.1`, `opentunnel 0.7.0`, `party-core`, `party-node`,
`party-media`, `party-audio`, `party-server` and `party-tunnel` for aarch64. `party-toolchain`
is no longer linked into the Master app.

Current `SHA256SUMS` (2026-12-26, zero-option runtime + auto-play + redesign + SoundCloud):

```text
a54fbf31e8553c42ef9e7861472b3b7bce9c74b4e0a7011ac52e60b73b0c1caf  party-player-master
7ccd62524c3a6589c7e8bb62161deb5f8451e1de50b55e44d1ec3d1da5441c18  party-player-master_0.1.0_arm64.deb
6ff9ee88d106858d99eba3e6057dc598ee2dc2eb147d6be361a1b3f1171fd2e6  party-player-master-0.1.0-1.aarch64.rpm
```

## Smoke check

- `./dist/linux-arm64/party-player-master` launched on the host stayed alive for 8 s with no
  stderr output. It auto-started the guest server on `0.0.0.0:37495`: `GET /` returned HTTP 200
  with the embedded guest page (`<title>Party Player</title>`), the page contains
  `Search music` and no longer contains `Or add manually`, and unauthenticated
  `POST /api/search` returned HTTP 401 as expected.
- Startup cache cleanup verified with a dummy `.smoke-test.part` in the audio cache: stderr
  logged `removed 1 orphaned partial download(s) from cache` and the file was gone.
- Real OpenTunnel roundtrip on the host: `TunnelManager::new(OpenTunnelProvider::new())` opened
  a public `https://…opentunnel.xyz` route to a loopback HTTP server; `curl` reached the local
  server on the first attempt (`hello-tunnel`) and `TunnelManager::stop()` cleaned up the route.
- Live provider probes (run sequentially): `innertube_live` downloaded Opus/WebM itag 251
  (5,216,064 bytes, SHA-256 `f8093d5e...c0518c3b8`) and AAC/M4A itag 140 (5,186,748 bytes);
  `innertube_matrix_live` downloaded 8/8 diverse official music videos; the ignored
  `live_alternate_clients` probe downloaded via the VISIONOS fallback client; `soundcloud_anon_live`
  searched, resolved, downloaded with segment progress, reused cache, and cancelled a download
  with `MediaError::Cancelled` leaving no partial file.
- `cargo test --workspace`: **288 passed, 0 failed, 5 ignored** (offline workspace tests;
  ignored tests are the live provider probes). `cargo clippy --workspace --all-targets -- -D warnings`:
  clean; Tauri crate `cargo clippy --all-targets -- -D warnings`: clean.
- Frontend: `pnpm --dir apps/master check` (0 errors, 0 warnings) and
  `pnpm --dir apps/master build` (adapter-static SPA written to `apps/master/build`).

## Scope of this build

On launch the Master app starts the party automatically without any activation screen:

- **Automatic runtime**: embedded guest web server (`party-server`, axum), QR invite with
  LAN URL, `_partyplayer._tcp.local.` mDNS advertisement, and an OpenTunnel route
  (`party-tunnel`, embedded `opentunnel 0.7.0`, random route name, torn down on stop/exit).
  Tunnel failures are non-blocking and surfaced as a friendly notice while LAN joining keeps
  working. The host can Stop party / Start party from the header or Settings.
- **Automatic playback controller**: when the queue receives a proposal, the first round/turn
  starts automatically; track end, host Skip, or a passed skip vote advances to the next
  turn/round and starts audio without manual Start round / Next turn buttons. Failed
  resolution/download/playback skips to the next track and shows a friendly notice; stale
  downloads are discarded if the track changed.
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
  at startup. While a track plays, the oldest pending proposal is prefetched; if it becomes
  current while prefetch is still running, playback waits for that prefetch instead of
  downloading twice. The UI shows `Preparing… N%` (or downloaded MB) while preparing.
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
  AAC/M4A/MP3 via Symphonia/rodio 0.23; 1.5 s fade-in, automatic 2.0 s tail fade-out (with
  duration hint for fragmented MP4/AAC where the decoder reports no total duration), skip fade,
  pause/resume, volume; Auto-DJ transition automation/DSP primitives remain in `party-audio`.
- **Guest page** (self-contained inline HTML/CSS/JS, mobile-first): silent invite exchange,
  one-field nickname join, open lobby by default, search across YouTube and SoundCloud with
  source labels, image-free result rows, one-tap Queue, manual fallback collapsed, now playing,
  queue position, skip-vote card, member chips, reconnect and friendly errors.
- **Host console / kiosk**: single-screen afterparty UI with QR invite, now playing hero with
  source badge and elapsed time, up next, members and moderation, Settings sheet (playback,
  party rules, access status/public link, moderation, diagnostics), Stop/Start party, toasts,
  and a read-only big-screen kiosk window with QR.
- **Lobby**: open by default (instant join/propose), approval-required and closed available in
  Settings; host can kick an approved member (removes their turn/proposals, clears current
  playback if theirs, logs audit event).
- **Tests**: Rust workspace tests, `svelte-check` (0 errors/warnings), Tauri release build,
  live YouTube and SoundCloud probes.

Not part of this build yet: loudness/beat analysis feeding `BeatGrid` into automatic overlap
crossfades (Auto-DJ engine and planner exist; automatic playback uses timed fades), Android
target, iOS. SoundCloud uses an unofficial API whose client id/endpoints may change; encrypted
HLS variants are not decrypted.
