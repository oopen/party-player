# Development setup

Party Player is developed on Linux primarily; Windows is supported for the desktop
release matrix. Android builds use the local or CI Android SDK/NDK toolchain.

The root [`justfile`](../../justfile) is the single entry point for every project
command. Do not invoke `cargo`, `pnpm`, `node` or low-level build scripts directly; use
`just --list` to discover recipes.

## Required tools

| Tool | Version / source |
| --- | --- |
| Git | any recent version |
| Just | 1.60+ (<https://just.systems/manual/>) |
| Rust | pinned by [`rust-toolchain.toml`](../../rust-toolchain.toml) (1.101.0) |
| Node.js | 26.15.1 LTS (minimum 22.17) |
| pnpm | pinned by `packageManager` in [`package.json`](../../package.json) (12.31.0) |
| C/C++ toolchain, pkg-config | required for Tauri and native dependencies |
| Linux Tauri libraries | GTK3, WebKit2GTK 4.1, libsoup 3, JavaScriptCore, librsvg, OpenSSL, ALSA |

Install missing host prerequisites with:

```bash
just env-doctor      # diagnose missing tools and packages
just env-linux-deps  # Debian/Ubuntu apt-get or Fedora dnf
```

`just env-linux-deps` installs packages with `sudo` when needed. On Fedora hosts where
only `alsa.pc` is missing, `scripts/host-env.sh` can bootstrap ALSA development metadata
into a user cache without root; `just env-host` runs it explicitly and Rust recipes load
it automatically.

## Quick start

```bash
just env-doctor       # check prerequisites
just env-js           # install JavaScript workspace dependencies
just dev-native       # run the Tauri Master with incremental Cargo + Vite HMR
```

Dev builds keep the realtime audio crates optimized (`profile.dev.package` overrides in
the root `Cargo.toml`) so local playback remains glitch-free on ARM SBCs even without a
release build.

Other day-to-day commands:

```bash
just check-all        # fmt, clippy, JS checks, docs, versions, offline tests
just test-all         # Rust and JavaScript tests
just build-web        # build the SvelteKit frontend
just build-tauri-debug
just build-linux      # Linux arm64 release bundles in the cached Podman builder
```

Build details for Android, Podman and Tauri are in [build.md](build.md); tests are in
[testing.md](testing.md). The audited stable version matrix lives in [versions.md](versions.md).

## JavaScript workspace

`pnpm-workspace.yaml` includes `apps/*` and `packages/*`. `just env-js` runs
`pnpm install --frozen-lockfile`; `apps/master` is the SvelteKit + Tauri Master app.
`just check-js` runs Prettier and `svelte-check`; `just build-web` builds the static
bundle consumed by Tauri.

## Android toolchain

The Android SDK is expected under `ANDROID_HOME` (default `$HOME/Android/Sdk`). The
repository scripts prepare JDK 21, command-line tools, build-tools/platforms, NDK and
the Gradle cache under the user toolchain cache when missing:

```bash
just env-android
just env-android-targets                 # install the four Rust Android targets
just build-android-debug                 # arm64-v8a debug APK
just build-android-release-debug-sign    # optimized release APK signed with debug key
just build-android-release armv7       # release APK, signed if a keystore is configured
just build-android-all                   # all four release ABIs
```

`ANDROID_USER_HOME`, `ANDROID_HOME`, `NDK_HOME`, `JAVA_HOME` and `PARTY_TOOLCHAIN_CACHE`
can be overridden in the environment. Outputs are written to `dist/android/` with a
`SHA256SUMS` file.

## Local signing material

Signing keys, keystores and passwords never belong in the repository. Local release
recipes accept an explicit directory containing the signing files:

```bash
just keys_dir=/path/to/private/signing-material build-android-release
# or
PARTY_KEYS_DIR=/path/to/private/signing-material just release-build-desktop ...
```

The helper validates directory/file permissions when `stat` is available and never
prints the path or stores it in the repository. Password environment variables
(`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`,
`ANDROID_KEY_PASSWORD`) must be exported separately for a local signed build. CI injects
them from GitHub Actions secrets; see [release-ci.md](release-ci.md).

## Toolchain pinning

- Rust: `rust-toolchain.toml` (`1.101.0`).
- Node/pnpm: `package.json`, `pnpm-lock.yaml` and workflow environment values.
- Linux release builder: pinned image digest in [`Containerfile`](../../Containerfile).
- Java/Android: versions managed by `scripts/android-env.sh`.

After changing a version pin, run `just check-versions` (application manifests) and the
relevant `just` checks. Keep `docs/developer/release-ci.md` and workflow environment
values aligned.
