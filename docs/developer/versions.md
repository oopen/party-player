# Stable component versions

Party Player uses stable releases for every runtime, toolchain and library component.
Alpha, beta, release-candidate and nightly builds are not adopted by default. The audited
matrix below is the reference for local development, CI and releases; update it in the
same change as any version bump.

## Policy

- Pin toolchains and sensitive dependencies in the repository (`rust-toolchain.toml`,
  `packageManager`, `Cargo.toml`, `pnpm-lock.yaml`, `Cargo.lock`, workflow environment
  variables, `Containerfile` and the Android toolchain script).
- Keep lockfiles committed and install with frozen lockfiles in CI.
- Prefer latest stable releases. Tauri 3 alpha and other prerelease lines are intentionally
  excluded until they become stable and a dedicated Spec Kit feature validates the upgrade.
- Dependabot proposes updates against `develop`; after a version bump run
  `just check-all`, `just test-all`, `just build-web` and the relevant release dry checks.
- Provider-specific crates known to have strict API coupling remain exact-pinned
  (`innertube-rs`, `rsoundcloud`, `opentunnel`, `symphonia`, `url`, `opus-decoder`,
  `biquad`, `chrono`) until a feature spec validates a newer release.
- `vendor/opus-decoder` stays on stable `0.1.1` with the documented local debug-build fix.

## Core toolchain

| Component | Stable version | Pinned in |
| --- | --- | --- |
| Rust | 1.101.0 | `rust-toolchain.toml`, `Cargo.toml` (`rust-version = "1.101"`), workflows, `Containerfile` |
| Node.js | 26.15.1 LTS | workflow environment, `package.json` engine floor `>=22.17` |
| pnpm | 12.31.0 | root `packageManager`, workflows, `Containerfile` |
| just | 1.60.0 | developer host tooling |
| Temurin JDK | 21.0.13.1+2 LTS | `scripts/android-env.sh`, workflow `setup-java` 21 |
| Android platform/build-tools | platforms 36 and 37.0; build-tools 36.0.0 and 37.0.0 | `scripts/android-env.sh` |
| Android NDK | 28.2.13676358 (stable pinned default) | `scripts/android-env.sh` |
| Linux builder image | Fedora 45 (pinned digest) | `Containerfile` |
| yt-dlp (experimental dev manifest) | 2026.12.12 stable | `manifests/dev-linux-aarch64.json` |
| Deno | 2.9.10 stable | `manifests/dev-linux-aarch64.json` |

## Master frontend

| Component | Stable version |
| --- | --- |
| Tauri core / API / CLI | 2.13.1 / 2.13.0 / 2.13.1 |
| Tauri plugins | opener 2.7.3, updater 2.14.1, dialog 2.9.0, fs 2.8.0 |
| Svelte / SvelteKit | 5.63.0 / 3.7.0 |
| Vite / `@sveltejs/vite-plugin-svelte` | 8.4.6 / 7.4.0 |
| TypeScript | 7.1.2 (with `@sveltejs/ts-content-mapper` 0.2.2) |
| Svelte check / helpers | `svelte-check` 4.8.2, `@sveltejs/adapter-static` 4.0.2 |
| Tailwind CSS | 4.3.5 (`tailwindcss` and `@tailwindcss/vite`) |
| Prettier | 3.10.3 with `prettier-plugin-svelte` 4.2.0, `prettier-plugin-tailwindcss` 0.8.1 |
| UI helpers | `@lucide/svelte` 1.96.0, `clsx` 2.1.1, `tailwind-merge` 3.7.3 |
| Shared UI/logic | workspace `@party-player/ui` / `@party-player/shared`; `bits-ui` 2.24.4, `lucide` icons via `@lucide/svelte` |
| Frontend tests | `vitest` 5.1.2, `@testing-library/svelte` 5.4.2, `@testing-library/user-event` 14.6.15, `@testing-library/jest-dom` 8.0.0, `jsdom` 31.3.0, `axe-core` 4.14.1 |
| Guest/TV web | Svelte 5.63.0 + Vite 8.4.6 multi-page build to `build/guest`, embedded into `party-server` |

TypeScript 7 requires the Svelte content mapper configured in `apps/master/tsconfig.json`.
`svelte-check` reports this mode as experimental TypeScript 7 support; `just check-js`
must remain green.

## Rust workspace

Direct dependencies and the resolved `Cargo.lock` versions are on their latest stable
lines:

| Component | Stable version |
| --- | --- |
| Tauri / plugins | 2.13.1 / opener 2.7.3 / updater 2.14.1 / dialog 2.9.0 / fs 2.8.0 |
| HTTP/server | axum 0.8.9, ureq 3.6.1, tokio 1.55.1, tokio-tungstenite 0.30.0 |
| Serialization/utilities | serde 1.0.230, serde_json 1.0.157, semver 1.0.28, thiserror 2.0.27, hex 0.4.3, base64 0.23.1, sha2 0.11.3 |
| Audio/media | rodio 0.23.0, symphonia 0.6.1 (`aac`, `adpcm`, `alac`, `caf`, `flac`, `isomp4`, `mkv`, `mp3`, `ogg`, `pcm`, `vorbis`, `wav`), opus-decoder 0.1.1 (vendored patch), biquad 0.6.0, beat-this 1.1.0, souvlaki 0.9.3, lofty 0.26.0 |
| Storage | rusqlite 0.44.0 (`bundled` SQLite with FTS5; already locked transitively before 022) |
| Analysis/scheduling | rten 0.24.0, rayon 1.12.0, rustix 1.1.7 (`process`/`thread` features for background thread priority) |
| Providers/tunnel | innertube-rs 0.15.0, rsoundcloud 0.2.6, opentunnel 0.7.0, mdns-sd 0.23.1 |
| Android/scripts | rquickjs 0.14.0 (bindgen feature for Android), glib 0.22.11, rand 0.10.5, getrandom 0.4.4, chrono 0.4.46 |
| Toolchain/archives | zip 9.10.1, tar 0.4.47, xz2 0.1.7, tempfile 3.27.0, qrcode 0.15.0, proptest 1.12.0 |

## GitHub Actions

Workflow actions are pinned to commit SHAs with stable release comments and kept current
by Dependabot:

- `actions/checkout` v7.0.1
- `actions/cache` v6.1.0
- `actions/upload-artifact` v7.0.2
- `actions/download-artifact` v8.0.2
- `actions/setup-node` v7.2.0
- `actions/setup-java` v6.3.0
- `pnpm/action-setup` v6.1.1
- `Swatinem/rust-cache` v2.9.3
- `extractions/setup-just` v4.0.0
- `dtolnay/rust-toolchain` toolchain branch `1.101.0` pinned by commit SHA
- GitHub Actions linting: `actionlint` 1.7.7 pinned in the `just check-workflows` recipe
- Android notifications: AndroidX Media3 1.11.2 (`media3-session`, `media3-common`)

## Exceptions and notes

- `tauri` `3.0.0-alpha.*`, Tauri plugin 3 alpha, and Node 27 nightly/alpha lines are not
  used.
- `@sveltejs/ts-content-mapper` is required by Svelte Check under TypeScript 7; keep it
  version-aligned with `typescript` and `svelte-check`.
- The experimental `party-toolchain` dev manifest uses stable yt-dlp and Deno releases;
  its unit-test fixtures may still contain channel examples for parser coverage.
- The pinned NDK default is stable `28.2.13676358`; local overrides through `NDK_HOME` are
  allowed for experimentation but are not used by CI or release defaults.
- Spec 026 (URL support, quality metadata and Android SAF reliability) added no new
  packages: it reuses the existing `url` crate, SQLite migration v2 and Android framework
  APIs (`DocumentsContract`/`Intent` sharing).
