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
| `party-player-master` | 30 MiB | ELF 64-bit ARM aarch64 PIE, dynamically linked |
| `party-player-master_0.1.0_arm64.deb` | 11 MiB | Debian/Ubuntu arm64 package |
| `party-player-master-0.1.0-1.aarch64.rpm` | 11 MiB | Fedora/RHEL aarch64 package |
| `SHA256SUMS` | — | Checksums for all three files |

At build time the Tauri release compiled `tauri 2.13.1`, `wry 0.58.2`, `tao 0.38.0`,
`webkit2gtk 3.1.0`, `innertube-rs 0.15.0`, `rodio 0.23.0`, `cpal 0.18.2`, `party-core`,
`party-node`, `party-media`, `party-audio` and `party-toolchain` for aarch64.

Current `SHA256SUMS` (2026-12-25, audio playback slice):

```text
5e011ae7cc5eff24d3de4bad6ae8860feeb916e3c5df645d3efba7d450d4443e  party-player-master
284a03728a56a1c2011e1fa52b8267b27d461d7aa07e4f43eaec756330d9ad52  party-player-master_0.1.0_arm64.deb
6e2f51d18939077c4a3f50e659297108429f733e1eb117627b3dd727e5aafbc1  party-player-master-0.1.0-1.aarch64.rpm
```

## Smoke check

- `timeout 8s ./dist/linux-arm64/party-player-master` on the host stayed alive until the
  timeout (exit 124, no panic/error output): the window process starts against the host's
  WebKitGTK 4.1 runtime.
- Frontend verified separately with `pnpm --dir apps/master check` (0 errors, 0 warnings) and
  `pnpm --dir apps/master build` (adapter-static SPA written to `apps/master/build`).

## Scope of this build

The Master console includes the fair-turn queue, lobby/moderation, skip voting, audit trail,
Auto-DJ planning library, managed toolchain status, in-process YouTube search via
`innertube-rs` (results queued with provider `youtube` + video id), local audio cache download
and real playback through `party-audio` / `rodio` 0.23 (cpal): the "Play audio" action resolves
an AAC/M4A stream (`itag 140`), downloads it atomically into the app cache, and plays it with a
1.5 s fade-in; "Fade out" stops over 1.5 s; "Next turn" and host skip fade out the active track.
Live probe: search returned 5 videos; `A2VpR8HahKc` resolved to `audio/mp4` itag 140 and
downloaded 5,186,748 bytes (SHA-256 `56ade8bf…a12478`).

Not part of this build yet: embedded guest web server + QR, OpenTunnel, mDNS, kiosk, full
Auto-DJ transition execution, Opus/WebM decoding (AAC/M4A is used for playback until libmpv or
a native Opus decoder is added), loudness/beat analysis, Android target.
