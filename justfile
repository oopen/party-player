# Party Player project commands.
# Run `just` or `just --list` to discover recipes. Every recipe group shares a prefix.
set shell := ["bash", "-euo", "pipefail", "-c"]

# Optional local directory containing signing material. Never commit a real path;
# pass it explicitly: `just keys_dir=/path/to/keys <recipe>` or PARTY_KEYS_DIR.
keys_dir := env("PARTY_KEYS_DIR", "")

# Show available project commands.
[group('help')]
default:
    @just --list

# --- Environment -----------------------------------------------------------------

# Detect system ALSA or bootstrap cached ALSA development metadata.
[group('env')]
env-host:
    source scripts/host-env.sh

# Prepare the local Android SDK, JDK, NDK and Gradle environment.
[group('env')]
env-android:
    source scripts/android-env.sh

# Install the four Rust targets used by Android release builds.
[group('env')]
env-android-targets:
    rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android

# Install Linux/Tauri build prerequisites (apt-get or dnf).
[group('env')]
env-linux-deps:
    bash scripts/install-linux-deps.sh

# Install the JavaScript workspace dependencies from the frozen lockfile.
[group('env')]
env-js:
    pnpm install --frozen-lockfile

# Check host prerequisites and print actionable diagnostics.
[group('env')]
env-doctor:
    bash scripts/doctor.sh

# --- Development -----------------------------------------------------------------

# Run the Tauri Master app natively with incremental Cargo and Vite HMR.
[group('dev')]
dev-native:
    bash scripts/dev-native.sh

# Build a debug Linux arm64 binary in the cached Podman builder.
[group('dev')]
dev-linux:
    bash scripts/dev-linux-arm64.sh

# Format the Rust workspace and Master frontend.
[group('dev')]
dev-fmt:
    cargo fmt --all
    pnpm --dir apps/master format

# --- Quality ---------------------------------------------------------------------

# Check Rust formatting.
[group('check')]
check-fmt:
    source scripts/host-env.sh && cargo fmt --all -- --check

# Run Clippy with warnings denied.
[group('check')]
check-clippy:
    source scripts/host-env.sh && cargo clippy --workspace --all-targets -- -D warnings

# Run Rust formatting and Clippy checks.
[group('check')]
check-rust: check-fmt check-clippy

# Check frontend formatting, Svelte types and SvelteKit sync.
[group('check')]
check-js: env-js
    pnpm --dir apps/master lint
    pnpm --dir apps/master check

# Syntax-check project shell and Node scripts.
[group('check')]
check-scripts:
    bash -n scripts/*.sh
    for file in scripts/*.mjs; do node --check "$file"; done

# Check documentation links, forbidden local paths and leaked secrets.
[group('check')]
check-docs:
    node scripts/check-docs.mjs
    if [ -d build/wiki ]; then node scripts/check-docs.mjs --wiki-dir build/wiki; fi

# Verify version consistency across Rust, JavaScript, Tauri and Android manifests.
[group('check')]
check-versions:
    node scripts/check-versions.mjs

# Run all non-build quality gates sequentially.
[group('check')]
check-all: check-rust check-js check-scripts check-docs check-versions test-rust test-js

# --- Tests -----------------------------------------------------------------------

# Run offline Rust workspace tests, including the rodio audio feature tests.
[group('test')]
test-rust:
    source scripts/host-env.sh && cargo test --workspace
    source scripts/host-env.sh && cargo test -p party-audio --features rodio --lib

# Run network-dependent ignored Rust probes (optional test-name filter).
[group('test')]
test-rust-live filter="":
    #!/usr/bin/env bash
    set -euo pipefail
    source scripts/host-env.sh
    if [[ -n "{{filter}}" ]]; then
      cargo test --workspace -- --ignored --nocapture "{{filter}}"
      exit 0
    fi
    cargo test -p party-media --test innertube_live -- --ignored --nocapture
    cargo test -p party-media --test innertube_matrix_live -- --ignored --nocapture
    cargo test -p party-media --test soundcloud_anon_live -- --ignored --nocapture
    cargo test -p party-media --test streaming_live -- --ignored --nocapture
    cargo test -p party-media lyrics::tests::live_lookup -- --ignored --nocapture
    cargo test -p party-analysis --test live_models -- --ignored --nocapture
    cargo test -p party-player-master update::tests::live_release_check -- --ignored --nocapture

# Run JavaScript workspace tests.
[group('test')]
test-js: env-js
    pnpm test
    pnpm -r --if-present test

# Run Rust and JavaScript tests.
[group('test')]
test-all: test-rust test-js

# --- Builds ----------------------------------------------------------------------

# Build the Master SvelteKit frontend for the current host.
[group('build')]
build-web: env-js
    pnpm --dir apps/master build

# Build the Master Tauri debug binary without bundles.
[group('build')]
build-tauri-debug: env-js
    source scripts/host-env.sh && pnpm --dir apps/master tauri build --debug --no-bundle --ci

# Build the Linux arm64 release bundles in the cached Podman builder.
[group('build')]
build-linux:
    bash scripts/build-linux-arm64.sh

# Build a debug-signed Android APK (default target: aarch64).
[group('build')]
build-android-debug target="aarch64":
    bash scripts/build-android-apk.sh --debug --target "{{target}}"

# Build a release Android APK signed with the configured release keystore.
[group('build')]
build-android-release target="aarch64":
    source scripts/keys-env.sh && _party_apply_keys_dir "{{keys_dir}}" && bash scripts/build-android-apk.sh --release --target "{{target}}"

# Build an optimized release Android APK signed with the local debug keystore (testing only).
[group('build')]
build-android-release-debug-sign target="aarch64":
    bash scripts/build-android-apk.sh --release --debug-sign --target "{{target}}"

# Build release Android APKs for all four ABIs.
[group('build')]
build-android-all:
    source scripts/keys-env.sh && _party_apply_keys_dir "{{keys_dir}}" && bash scripts/build-android-apk.sh --release --all-targets

# --- Assets ----------------------------------------------------------------------

# Regenerate all desktop and Android icons from the SVG sources.
[group('assets')]
assets-icons:
    bash scripts/generate-app-icons.sh

# --- Releases --------------------------------------------------------------------

# Compute the release suffix (tag name, or g<short-sha> for branch builds).
[group('release')]
release-suffix:
    bash scripts/release-suffix.sh

# Build one signed desktop release target (appimage or nsis).
[group('release')]
release-build-desktop name target bundle:
    source scripts/keys-env.sh && _party_apply_keys_dir "{{keys_dir}}" && bash scripts/release-build-desktop.sh "{{name}}" "{{target}}" "{{bundle}}"

# Stage a built desktop release target and its updater signature.
[group('release')]
release-stage-desktop name target bundle suffix:
    bash scripts/release-stage-desktop.sh "{{name}}" "{{target}}" "{{bundle}}" "{{suffix}}"

# Build one Android release APK for a CI matrix target.
[group('release')]
release-build-android tauri_target rust_target clang_target android_include:
    source scripts/keys-env.sh && _party_apply_keys_dir "{{keys_dir}}" && bash scripts/release-build-android.sh "{{tauri_target}}" "{{rust_target}}" "{{clang_target}}" "{{android_include}}"

# Stage a built Android release APK.
[group('release')]
release-stage-android name suffix:
    bash scripts/release-stage-android.sh "{{name}}" "{{suffix}}"

# Generate the CycloneDX SBOM for a release suffix.
[group('release')]
release-sbom suffix:
    bash scripts/release-sbom.sh "{{suffix}}"

# Assemble downloaded matrix artifacts, manifests, updater signatures and checksums.
[group('release')]
release-assemble suffix commit:
    bash scripts/release-assemble.sh "{{suffix}}" "{{commit}}"

# Verify assembled release assets, signatures, manifests and SHA-256 checksums.
[group('release')]
release-verify suffix assets="release-assets":
    node scripts/verify-release.mjs "{{suffix}}" "{{assets}}"

# Create or update a GitHub release and upload every asset from release-assets/.
[group('release')]
release-publish tag:
    bash scripts/release-publish.sh "{{tag}}"

# Trigger the oopen.github.io deploy for a released tag.
[group('release')]
release-dispatch-site tag:
    bash scripts/release-dispatch-site.sh "{{tag}}"

# Update every app version manifest to a new x.y.z version.
[group('release')]
release-bump version:
    node scripts/bump-version.mjs "{{version}}"
    node scripts/check-versions.mjs

# --- GitHub ----------------------------------------------------------------------

# Show the latest GitHub Actions runs.
[group('gh')]
gh-actions-status:
    gh run list --limit 10

# Show a GitHub release and its assets.
[group('gh')]
gh-release-status tag:
    gh release view "{{tag}}"

# --- Git -------------------------------------------------------------------------

# List local branches with tracking information.
[group('git')]
git-branches:
    git branch -vv

# List merged branches, or delete them with `just git-branch-prune apply`.
[group('git')]
git-branch-prune mode="dry-run":
    if [ "{{mode}}" = "apply" ]; then bash scripts/git-branch-prune.sh --apply; else bash scripts/git-branch-prune.sh; fi

# --- Cleanup ---------------------------------------------------------------------

# Delete generated frontend, release staging and Wiki build outputs.
[group('clean')]
[confirm("Delete generated frontend, release and Wiki build outputs?")]
clean-dist:
    rm -rf dist staging release-assets build apps/master/build apps/master/.svelte-kit

# Delete Cargo build artifacts.
[group('clean')]
[confirm("Delete the Cargo target directory?")]
clean-build:
    cargo clean

# Delete generated Android build outputs.
[group('clean')]
[confirm("Delete generated Android build outputs?")]
clean-android:
    rm -rf dist/android apps/master/src-tauri/gen/android/app/build/outputs

# Delete all generated local build outputs.
[group('clean')]
[confirm("Delete all local build outputs and Cargo target?")]
clean-all:
    rm -rf dist staging release-assets build apps/master/build apps/master/.svelte-kit dist/android apps/master/src-tauri/gen/android/app/build/outputs
    cargo clean

# --- Documentation ---------------------------------------------------------------

# Build the GitHub Wiki mirror in build/wiki and validate it.
[group('docs')]
docs-wiki-build:
    node scripts/check-docs.mjs
    node scripts/sync-wiki.mjs --stage
    node scripts/check-docs.mjs --wiki-dir build/wiki

# Build and publish the GitHub Wiki mirror to the repository Wiki remote.
[group('docs')]
docs-wiki-sync: check-docs
    node scripts/sync-wiki.mjs --push
