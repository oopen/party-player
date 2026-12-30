# Build

All builds are invoked through the root [`justfile`](../../justfile). The underlying
scripts remain internal implementation details.

## Native development build

```bash
just env-doctor
just dev-native
```

`just dev-native` runs Tauri development mode with incremental Cargo compilation and
Vite HMR. It loads `scripts/host-env.sh`, which finds system ALSA or bootstraps cached
`alsa-lib-devel` metadata without root. The pinned Rust toolchain comes from
`rust-toolchain.toml`.

To build the frontend or a debug Tauri binary without running the app:

```bash
just build-web
just build-tauri-debug
```

`build-web` builds the Master SvelteKit SPA into `apps/master/build` and the embedded
Guest/TV Vite apps into `build/guest` (`build-master` / `build-guest` build each half).
`party-server/build.rs` embeds `build/guest` at compile time, so a fresh checkout must run
`just build-web` (or build/download the Guest artifact in CI) before Rust checks/tests or
Tauri builds. `just check-web-build` validates strict CSP/asset graph/PWA files and gzip
budgets for both outputs. `build-tauri-debug` runs `tauri build --debug --no-bundle --ci`
and writes under the workspace `target/`; set `PARTY_PREBUILT_WEB=1` to reuse existing
Master + Guest outputs.

## Linux arm64 release bundles in a container

`just build-linux` uses rootless Podman and the pinned image in
[`Containerfile`](../../Containerfile) (`fedora:45` by digest with Rust, pnpm, Tauri
libraries, sccache and build tools). Persistent named volumes keep Cargo, rustup, pnpm,
sccache, target and container `node_modules` caches across rebuilds.

The script produces the binary, `.deb` and `.rpm` under `dist/linux-arm64/` with a
`SHA256SUMS` file. The GitHub release matrix produces the published Linux artifacts
(standalone binary + signed AppImage) on Ubuntu runners; see
[release-ci.md](release-ci.md).

`just dev-linux` builds only a debug binary in the same persistent container.

## Tauri desktop releases

`release-build-desktop` builds one target and bundle type:

```bash
just release-build-desktop linux-amd64 x86_64-unknown-linux-gnu appimage
just release-build-desktop windows-x64 x86_64-pc-windows-msvc nsis
```

Signing variables (`TAURI_SIGNING_PRIVATE_KEY` and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) are read from the environment. For local builds
you can pass a private directory explicitly with `keys_dir`; the key content is loaded
for the build only and never stored in the repository.

After a build, `release-stage-desktop` copies the binary, bundle and updater `.sig` into
`staging/<name>/` with the release suffix. `release-build-android` and
`release-stage-android` do the equivalent for APKs.

## Android

Android toolchains are prepared by `scripts/android-env.sh` and cached under the user
toolchain cache. `just env-android` prepares and prints `JAVA_HOME`, `ANDROID_HOME`,
`NDK_HOME` and `GRADLE_USER_HOME`.

Common builds:

```bash
just build-android-debug                    # arm64-v8a debug-signed APK
just build-android-release armv7            # release APK, signed if keystore is configured
just build-android-release-debug-sign       # optimized local test APK, debug-signed
just build-android-all                      # all four release ABIs
```

Outputs land in `dist/android/` with a `SHA256SUMS` file. Release signing reads
`ANDROID_KEYSTORE_PATH`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` and
`ANDROID_KEY_PASSWORD`; CI also supports `ANDROID_KEYSTORE_BASE64` and decodes it to a
temporary file. When no keystore is configured, a release build is unsigned locally and
the release workflow falls back to debug signing with a warning.

`build-android-apk.sh` supports `--aab` internally, but published releases use APKs.
The four release ABIs are `arm64-v8a` (`aarch64`), `armeabi-v7a` (`armv7`), `x86_64`
and `x86` (`i686`).

## Icons and assets

```bash
just assets-icons
```

Regenerates desktop PNG/ICO/ICNS icons and Android legacy/adaptive/monochrome resources
from the SVG sources in `apps/master/src-tauri` and syncs the Android resources. It also
keeps standard `256x256.png` and `512x512.png` hicolor sizes for Linux bundles and the
runtime desktop icon registration.

On Linux the release binary registers `app.partyplayer.master.desktop` and the hicolor
PNG/SVG icons in the user's XDG data directory on launch (skipped in debug builds; set
`PARTY_PLAYER_NO_DESKTOP_INTEGRATION=1` to opt out). This associates the Wayland app id
with the desktop entry so docks/taskbars show the Party Player icon even when running a
raw AppImage or standalone binary.

## Local signing arguments

`just` exposes an optional `keys_dir` variable (also readable from `PARTY_KEYS_DIR`),
with no default value. Pass the directory explicitly for local signed builds:

```bash
just keys_dir="/path/to/private/signing" build-android-release
```

The helper checks directory/file permissions and prepares signing environment variables;
passwords remain in environment variables and are never read from committed files.

## Cleanup

```bash
just clean-dist     # generated Master/Guest frontend, staging, release-assets, Wiki build
just clean-build    # cargo clean
just clean-android  # Android build outputs
just clean-all
```

Destructive recipes ask for confirmation.
