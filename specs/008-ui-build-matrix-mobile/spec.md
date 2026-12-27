# Feature Specification: Party Screen Layout, Master Moderation Vote, Cached Build System & Mobile Targets

**Feature Branch**: `feature/008-ui-build-matrix-mobile` (proposed)

**Created**: 2026-12-26

**Status**: Implemented (2026-12-26) — iOS deferred/out of scope by owner decision; iOS items
below remain future/community follow-up only.

**Input**:
- Party screen: "Scan to join" moves to the left column below "Now playing"; "Up next" takes full height.
- Master: "Skip" triggers the skip vote like every participant; add a separate Remove/Moderate action to force-skip from Master.
- Build system: local compilation is too slow and appears to recompile everything; cache dependency downloads and build artifacts; use Podman/Docker cleanly; evaluate direct host Cargo.
- Publish under AGPL 3.0 on GitHub with GitHub Actions matrix builds for all Tauri/GitHub-supported desktop platforms/CPUs, plus Android and iOS; also produce a local Android APK.

## Requirements

### UI

- **FR-001 Party screen layout**: In `/screen`, move the `Scan to join` invite panel into the left
  column directly below the `Now playing` hero. `Up next` occupies the entire right column height.
  Use a compact horizontal invite strip (QR + caption + LAN/Tunnel selector + Copy/Share) so the
  screen still fits a TV viewport without scrolling; keep the guest/screen palette and existing
  WebSocket handlers/IDs working. On narrow screens, stack in order `Now playing` → `Scan to join`
  → `Up next`.
- **FR-002 Master Skip = vote**: The Master Skip button (dock, expanded modal, keyboard `S`) must
  trigger the same skip-vote flow as a guest: if no vote is open on the current playback, open the
  motion with current elapsed time (grace period enforced) and cast host **Yes**; if a vote is
  already open, cast host **Yes**; if closed, show a clear message and do nothing. The host remains
  an ordinary approved voter for vote thresholds. Show vote status/counts and disable the control
  once the host has voted; optionally expose a compact **Keep / No** action when a vote is open.
- **FR-003 Master moderation override**: Add a distinct **Remove / Moderate** action (dock and
  expanded modal) that force-skips the current track without a vote using the existing host
  override path, with an audit `HostOverride` entry and a confirmation dialog
  (`ConfirmDialog`). It must be visually and behaviourally distinct from the vote Skip action.

### Build system & developer experience

- **FR-004 Unified Cargo workspace**: Add the Tauri crate (`apps/master/src-tauri`) to the root
  Cargo workspace members, remove its standalone `[workspace]` and duplicate `Cargo.lock`, and use
  one root `target/`/lockfile for both workspace tests and the Tauri app. Pin the Rust toolchain
  (`rust-toolchain.toml` to exact `1.101.0`) and keep lockfiles frozen in builds.
- **FR-005 Native host development (recommended)**: Provide a host-native development path using
  existing `cargo`/Node/pnpm/GTK/WebKit deps. Bootstrap the missing ALSA development metadata once
  into a local cache/sysroot (or system package if available), then run Tauri/Vite natively with
  incremental compilation and HMR. The host-native path is the primary daily-dev workflow.
- **FR-006 Cached clean container builds**: Provide a pinned `Containerfile` builder image
  (Fedora 45 or equivalent) with OS build deps, Rust toolchain and pnpm preinstalled. Podman/Docker
  runs must mount persistent named volumes for Cargo registry/git, rustup, pnpm store, sccache and
  Cargo target; container `node_modules` must not be recreated just because the host touched its
  own. Recreating the container must not re-download dependencies or recompile everything.
  Separate debug and release targets/profiles; release scripts copy artifacts and checksums to
  `dist/` without removing named volumes.
- **FR-007 Local Android APK**: Build an installable Android APK locally against the existing SDK
  and NDK at:
  - `ANDROID_HOME=$HOME/Android/Sdk`
  - `NDK_HOME=$HOME/Android/Sdk/ndk/android-ndk-r31-beta1-linux-arm64/android-ndk-r31-beta1`
  The SDK currently contains only `ndk/`; complete it once with command-line tools,
  `platform-tools`, `platforms`, `build-tools` and compatible JDK 21 LTS (host currently has only
  Java 25). The four Android Rust targets are already installed. Default local build produces a
  debug-signed installable APK; release mode accepts keystore secrets/env and emits unsigned or
  signed APK with SHA256 into `dist/android/`. Gradle/SDK/Cargo caches are preserved.
- **FR-008 Mobile project scaffolding**: Generate and commit `src-tauri/gen/android` and
  `src-tauri/gen/ios` (excluding build outputs, `local.properties` and keystores), add Tauri mobile
  configuration (identifier, icons, `minSdk 26` for cpal AAudio), and gate desktop-only code
  (`media_controls`/`souvlaki`, kiosk/second-window APIs) behind target cfgs. A first APK/iOS
  simulator build validates compilation; runtime mobile parity items (JNI `ndk_context` audio init,
  Android foreground service/notification/permissions, iOS AVAudioSession/background audio and
  Info.plist local-network keys) are tracked as dedicated follow-up work. iOS App Store policy
  requires an ADR amendment before product distribution.
- **FR-009 GitHub Actions CI/release matrix**: Keep fast CI checks (Linux fmt/clippy/tests/JS/Tauri
  with dependency and pnpm caches) and add a tag/manual release matrix:
  - Linux desktop x86_64 (`ubuntu-24.04`) and arm64 (`ubuntu-24.04-arm`) → deb/rpm (+ AppImage
    optional)
  - Windows x86_64 (`windows-latest`) → msi/NSIS exe
  - macOS x86_64 (`macos-13`) and arm64 (`macos-14`) → dmg/app
  - Android (`ubuntu-24.04`, JDK 21, Android SDK/NDK, Gradle/Cargo caches) → APK (+ AAB optional)
  - iOS (`macos-14`): unsigned simulator build always; signed IPA only when Apple signing secrets
    are configured
  Each matrix entry uses cached Rust/Node/Gradle toolchains keyed by OS/arch/target and uploads
  versioned artifacts with checksums.
- **FR-010 AGPL 3.0 & release hygiene**: Add `LICENSE` (AGPL-3.0-or-later), third-party license
  notices (ONNX models, crates), source-code link in the app/release metadata, pinned image/
  toolchains, checksums/SBOM, and secrets-only signing configuration. Public GitHub Actions minutes
  are used; no credentials or keystores are committed.

## Environment facts (at specification time)

- Host: Linux aarch64, 8 cores, ~15 GiB RAM, Rust 1.101.0, Node 26.15.1, pnpm 12.30.1.
- Host has GTK3/WebKit2GTK 4.1/libsoup3/JavaScriptCore/librsvg/OpenSSL development packages;
  `alsa.pc` is missing from pkg-config, but `/tmp/opencode/sysroot` holds temporary ALSA dev files.
- NDK r31-beta1 (`android-ndk-r31-beta1-linux-arm64/android-ndk-r31-beta1`) is installed at the
  path above; Rust Android targets `aarch64-linux-android`, `armv7-linux-androideabi`,
  `i686-linux-android`, `x86_64-linux-android` are already installed.
- Android SDK lacks `cmdline-tools`, `platform-tools`, `platforms` and `build-tools`; only JDK 25
  is installed; no Xcode/macOS available locally.
- Current build scripts use a persistent `party-builder` container with no named caches; deleting
  the container loses Cargo registry/toolchain/pnpm/Gradle caches and target artifacts rebuild
  after source mtimes change. Root `target/` (~28 GiB) and `src-tauri/target/` (~23 GiB) duplicate
  builds because of two Cargo workspaces.

## Verification

- Party screen: layout/screenshot checks at TV and mobile sizes; invite panel under hero; Up next
  full-height; existing `/screen` WebSocket/QR/copy/share tests still pass.
- Master: tests for Skip opening/casting vote (open motion, grace, closed error), host vote counts,
  force-skip audit + confirmation, and UI states; `svelte-check` + Vite build.
- Build: warm second build reuses caches with no dependency redownload; unified workspace single
  lock/target; host-native dev rebuild measured; container rebuild after container deletion retains
  caches.
- Mobile: local debug APK builds and installs/inspects (`aapt`/`unzip` metadata); CI matrix YAML
  validates; Android APK artifact uploaded; iOS simulator build artifact uploaded; conditional IPA
  job skipped without secrets; AGPL license/notices present.
- Existing regression suites remain green: workspace tests, rodio tests, Tauri tests, clippy,
  svelte-check, smoke tests.

## Out of scope / follow-ups

- Full Android background foreground-service implementation, audio focus, Wi-Fi/multicast locks,
  JNI CPAL context, and full iOS AVAudioSession/background audio/local-network permissions are
  runtime mobile work required for feature parity but not blockers for producing build artifacts.
- App Store / TestFlight submission and Apple notarization; iOS product distribution requires an
  ADR amendment (existing ADR 0002 defers iOS and flags App Store Guideline 5.2.3 risk).
- Real-device mDNS/LAN soak tests and physical signing certificates.
