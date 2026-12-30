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
    @if [[ "${PARTY_DEPS_READY:-0}" == "1" && -d node_modules && -d apps/master/node_modules ]]; then echo "JavaScript dependencies already installed (PARTY_DEPS_READY=1)."; else pnpm install --frozen-lockfile --prefer-offline; fi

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
    pnpm -r --if-present format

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

# Check frontend formatting, TypeScript/Svelte types across all JS workspaces.
[group('check')]
check-js: env-js
    pnpm -r --if-present lint
    pnpm -r --if-present check

# Validate built Master/Guest/TV outputs for strict CSP, assets and budgets.
[group('check')]
check-web-build:
    node scripts/check-web-build.mjs

# Validate funding config, public supporter snapshots and placeholder privacy.
[group('check')]
check-funding:
    node scripts/check-funding.mjs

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

# Lint GitHub Actions workflows with a pinned stable actionlint release.
[group('check')]
check-workflows:
    #!/usr/bin/env bash
    set -euo pipefail
    version="${ACTIONLINT_VERSION:-1.7.7}"
    if command -v actionlint >/dev/null 2>&1; then
      exec actionlint -config-file .github/actionlint.yaml
    fi
    cache_dir="${XDG_CACHE_HOME:-$HOME/.cache}/party-player/actionlint/${version}"
    bin="${cache_dir}/actionlint"
    if [[ ! -x "${bin}" ]]; then
      if ! command -v curl >/dev/null 2>&1 || ! command -v tar >/dev/null 2>&1; then
        echo "actionlint ${version} is not installed and curl/tar are unavailable to fetch it." >&2
        echo "Install actionlint ${version} or provide curl and tar." >&2
        exit 1
      fi
      case "$(uname -s)" in
        Linux) os="linux" ;;
        Darwin) os="darwin" ;;
        *)
          echo "Unsupported OS for automatic actionlint install: $(uname -s)" >&2
          exit 1
          ;;
      esac
      case "$(uname -m)" in
        x86_64 | amd64) arch="amd64" ;;
        aarch64 | arm64) arch="arm64" ;;
        *)
          echo "Unsupported architecture for automatic actionlint install: $(uname -m)" >&2
          exit 1
          ;;
      esac
      archive="actionlint_${version}_${os}_${arch}.tar.gz"
      tmp_dir="$(mktemp -d)"
      trap 'rm -rf "${tmp_dir}"' EXIT
      base_url="https://github.com/rhysd/actionlint/releases/download/v${version}"
      echo "Downloading actionlint ${version} (${os}/${arch})..."
      curl -fsSL --retry 3 -o "${tmp_dir}/${archive}" "${base_url}/${archive}"
      curl -fsSL --retry 3 -o "${tmp_dir}/checksums.txt" "${base_url}/actionlint_${version}_checksums.txt"
      (
        cd "${tmp_dir}"
        awk -v file="${archive}" '{ name=$2; sub(/^\*/, "", name); if (name == file) print $1 "  " name }' checksums.txt > expected.sha256
        test -s expected.sha256
        if command -v sha256sum >/dev/null 2>&1; then
          sha256sum -c expected.sha256
        else
          shasum -a 256 -c expected.sha256
        fi
        tar -xzf "${archive}" actionlint
      )
      mkdir -p "${cache_dir}"
      install -m 0755 "${tmp_dir}/actionlint" "${bin}"
    fi
    "${bin}" -config-file .github/actionlint.yaml

# Measure Rust workspace build timings (writes target/cargo-timings/).
[group('check')]
profile-rust-timings:
    source scripts/host-env.sh && cargo build --workspace --timings

# Run all non-build quality gates sequentially.
[group('check')]
check-all: check-rust check-js check-scripts check-funding check-docs check-versions check-workflows check-web-build test-rust test-js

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
build-master: env-js
    pnpm --dir apps/master build

# Build the embedded Guest/TV Vite/Svelte apps into build/guest.
[group('build')]
build-guest: env-js
    pnpm --dir apps/guest build

# Build Master plus the embedded Guest/Screen web apps.
[group('build')]
build-web: build-master build-guest

# Refresh the public supporter snapshot from configured funding providers.
[group('release')]
funding-update:
    node scripts/update-supporters.mjs

# Build the Master Tauri debug binary without bundles.
# Set PARTY_PREBUILT_WEB=1 to reuse an existing apps/master/build directory.
[group('build')]
build-tauri-debug: env-js
    @if [[ "${PARTY_PREBUILT_WEB:-0}" == "1" ]]; then if [[ ! -f apps/master/build/index.html ]]; then echo "PARTY_PREBUILT_WEB=1 requires apps/master/build/index.html; run 'just build-web' or download the master-frontend artifact first." >&2; exit 1; fi; source scripts/host-env.sh && pnpm --dir apps/master tauri build --debug --no-bundle --ci --config '{"build":{"beforeBuildCommand":""}}'; else source scripts/host-env.sh && pnpm --dir apps/master tauri build --debug --no-bundle --ci; fi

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

# Rename downloaded main-matrix artifacts from the commit suffix to the tag suffix.
[group('release')]
release-restage-artifacts source_suffix target_suffix source_sha="":
    bash scripts/release-restage-artifacts.sh "{{source_suffix}}" "{{target_suffix}}" "{{source_sha}}"

# Assemble downloaded matrix artifacts, manifests, updater signatures and checksums.
[group('release')]
release-assemble suffix commit:
    bash scripts/release-assemble.sh "{{suffix}}" "{{commit}}"

# Report release artifact sizes, write a workflow summary and size-report.json.
[group('release')]
release-size-report dir="release-assets" report_dir="build/size-report":
    bash scripts/release-size-report.sh "{{dir}}" "{{report_dir}}"

# Dry-run tag assembly from downloaded main artifacts in dist/ (no publish, no tags).
[group('release')]
release-reuse-dry-run source_suffix target_suffix commit:
    bash scripts/release-restage-artifacts.sh "{{source_suffix}}" "{{target_suffix}}" "{{commit}}"
    bash scripts/release-assemble.sh "{{target_suffix}}" "{{commit}}"
    node scripts/verify-release.mjs "{{target_suffix}}" release-assets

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
