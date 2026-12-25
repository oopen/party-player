# Linux arm64 build (M0 Master app)

**Date**: 2026-12-25 · **Host**: Fedora 45 aarch64 · **Target**: `aarch64-unknown-linux-gnu`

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
- Tauri bundles targeted: `rpm` and `deb` (no AppImage in this first build).
- Tauri Linux prerequisites follow the official guide: WebKitGTK 4.1, GTK 3, libsoup 3,
  librsvg, OpenSSL, `pkg-config`, a C compiler and Rust stable.

## Produced artifacts

Copied to `dist/linux-arm64/` (git-ignored):

| Artifact | Size | Notes |
|---|---|---|
| `party-player-master` | 38 MiB | ELF 64-bit ARM aarch64 PIE, dynamically linked |
| `party-player-master_0.1.0_arm64.deb` | 14 MiB | Debian/Ubuntu arm64 package |
| `party-player-master-0.1.0-1.aarch64.rpm` | 14 MiB | Fedora/RHEL aarch64 package |
| `SHA256SUMS` | — | Checksums for all three files |

At build time the Tauri release compiled `tauri 2.13.1`, `wry 0.58.2`, `tao 0.38.0`,
`webkit2gtk 3.1.0`, `innertube-rs 0.15.0`, `rodio 0.23.0`, `cpal 0.18.2`, `symphonia 0.6.1`,
`opus-decoder 0.1.1`, `biquad 0.6.0`, `axum 0.8.9`, `mdns-sd 0.23.1`, `opentunnel 0.7.0`,
`party-core`, `party-node`, `party-media`, `party-audio`, `party-server`, `party-tunnel` and
`party-toolchain` for aarch64.

Current `SHA256SUMS` (2026-12-25, guest search + auto-play + kiosk QR slice):

```text
830f2d2d1cb7f95a31464fe409cedcb042863870833a2d373b2c4db1b6f7cd80  party-player-master
bdc14ecef72ad12b60f4a71185b89e8c1a98d9d8bf48452658664039669d7950  party-player-master_0.1.0_arm64.deb
06734f8e63d1af1598bc2c22ef07b8771feaa485074948af5ae2c1065b7d5494  party-player-master-0.1.0-1.aarch64.rpm
```

## Smoke check

- `timeout 8s ./dist/linux-arm64/party-player-master` on the host stayed alive until the
  timeout (exit 124, no panic/error output): the window process starts against the host's
  WebKitGTK 4.1 runtime.
- Frontend verified separately with `pnpm --dir apps/master check` (0 errors, 0 warnings) and
  `pnpm --dir apps/master build` (adapter-static SPA written to `apps/master/build`).

## Scope of this build

The Master console includes the fair-turn queue, lobby/moderation, skip voting, audit trail,
managed toolchain status, in-process YouTube search via `innertube-rs`, atomic audio cache
download and real playback through `party-audio` / `rodio` 0.23 (cpal):

- **Opus/WebM decoding** in pure Rust (`symphonia 0.6.1` demux + `opus-decoder 0.1.1`), with
  automatic fallback to AAC/M4A through Symphonia; "Play audio" now prefers the best audio
  stream (Opus, itag 251) and fades in over 1.5 s; "Fade out" stops over 1.5 s.
- **Auto-DJ execution primitives** in `party-audio`: `TransitionAutomation` + `DeckProcessor`
  (equal-power/raised-cosine gain envelopes, `biquad` low-shelf bass swap, low-pass filter
  sweep, downbeat cuts), offline `render_transition_pcm`, and two-deck
  `AudioPlayer::play_transition` driven by `party-core` `TransitionDecision`s (live rodio
  smoke-tested; cross-deck start jitter is millisecond-scale, documented in the crate).
- **Embedded guest web server** (`party-server`, axum): self-contained mobile guest page,
  invite token in URL fragment → `HttpOnly` session cookie, WebSocket snapshots and guest-safe
  actions (`join`, `submit_proposal`, `vote`), QR SVG, `_partyplayer._tcp.local.` mDNS.
- **Guest YouTube search** via the Master (`POST /api/search` bridged to `innertube-rs`):
  guests search and queue a result with its `source_id`; manual title fallback remains.
- **OpenTunnel remote access** (`party-tunnel`, embedded `opentunnel 0.7.0`): explicit host
  consent dialog, public HTTPS/WSS URL, stop button, teardown when the server stops.
- **Read-only kiosk window** (`/kiosk` route + "Party screen" button) now shows the invite QR
  when the guest server is running.
- **Auto-play**: the Master polls playback status and, when a YouTube track ends, starts the
  next turn/round automatically, resolves/downloads and plays it; a toggle disables it.
- **Tests**: `party-server` 43 tests, `party-audio` 25 default (+ Opus fixtures), plus live Opus
  decode of YouTube itag 251 (19.0 s, 48 kHz stereo, 912,648 frames, no panic) and rodio
  two-deck smoke.

Not part of this build yet: loudness/beat analysis feeding `BeatGrid` into Auto-DJ transitions
(planner currently falls back to timed fades without analysis), automatic overlap crossfade
between two queued tracks from the UI (engine exists), Android target, iOS.
