# party-player developer commands (M0)
set shell := ["bash", "-euo", "pipefail", "-c"]

default: check

fmt:
    cargo fmt --all

lint:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

js-test:
    pnpm install --frozen-lockfile=false
    pnpm -r --if-present test

check: lint test js-test

# Primary native host development (incremental Cargo + Vite HMR)
dev-native:
    bash scripts/dev-native.sh

# Regenerate all desktop/Android icons from apps/master/src-tauri/app-icon*.svg
icons:
    bash scripts/generate-app-icons.sh

# Prepare/export local Android SDK/JDK/NDK + Gradle cache
android-env:
    bash scripts/android-env.sh

# Local debug-signed Android APK (arm64) in dist/android/
android-apk:
    bash scripts/build-android-apk.sh --debug

# Optimized release Android APK signed with local debug key (sideload/testing)
android-apk-release:
    bash scripts/build-android-apk.sh --release --debug-sign

# Cached Podman builder: Linux arm64 debug binary (no rpm/deb)
dev-linux:
    bash scripts/dev-linux-arm64.sh

# Cached Podman builder: Linux arm64 release build with rpm/deb bundles
release-linux:
    bash scripts/build-linux-arm64.sh
