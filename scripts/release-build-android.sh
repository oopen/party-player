#!/usr/bin/env bash
# Build one Android release APK inside the prepared SDK/NDK environment.
# Usage: scripts/release-build-android.sh <tauri-target> <rust-target> <clang-target> <android-include>
# Set PARTY_PREBUILT_WEB=1 to reuse already-built apps/master/build and build/guest directories.
set -euo pipefail

if [[ $# -ne 4 ]]; then
  echo "Usage: $0 <tauri-target> <rust-target> <clang-target> <android-include>" >&2
  exit 2
fi

tauri_target="$1"
rust_target="$2"
clang_target="$3"
android_include="$4"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [[ "${PARTY_DEPS_READY:-0}" != "1" || ! -d node_modules || ! -d apps/master/node_modules ]]; then
  pnpm install --frozen-lockfile --prefer-offline
fi

if [[ "${PARTY_PREBUILT_WEB:-0}" == "1" ]]; then
  if [[ ! -f apps/master/build/index.html ]]; then
    echo "PARTY_PREBUILT_WEB=1 requires apps/master/build/index.html; run 'just build-web' or download the master-frontend artifact first." >&2
    exit 1
  fi
  if [[ ! -f build/guest/asset-manifest.json || ! -f build/guest/index.html || ! -f build/guest/screen.html ]]; then
    echo "PARTY_PREBUILT_WEB=1 requires build/guest/asset-manifest.json, index.html and screen.html; run 'just build-web' or download the guest-web artifact first." >&2
    exit 1
  fi
  # Tauri merges TAURI_CONFIG into tauri.conf.json; an empty beforeBuildCommand
  # keeps the downloaded frontend instead of rebuilding it through the wrapper.
  export TAURI_CONFIG='{"build":{"beforeBuildCommand":""}}'
fi

echo "Building Android release APK: $tauri_target ($rust_target)"

# shellcheck source=scripts/android-env.sh
source "$ROOT/scripts/android-env.sh"

NDK_PREBUILT="$(find "$NDK_HOME/toolchains/llvm/prebuilt" -mindepth 1 -maxdepth 1 -type d | head -1)"
if [[ -z "$NDK_PREBUILT" ]]; then
  echo "NDK prebuilt toolchain not found under $NDK_HOME" >&2
  exit 1
fi
SYSROOT="$NDK_PREBUILT/sysroot"
export BINDGEN_EXTRA_CLANG_ARGS="--target=$clang_target --sysroot=$SYSROOT -I$SYSROOT/usr/include -I$SYSROOT/usr/include/$android_include"

tmp_keystore=""
cleanup() {
  if [[ -n "$tmp_keystore" ]]; then
    rm -f "$tmp_keystore"
  fi
}
trap cleanup EXIT

if [[ -n "${ANDROID_KEYSTORE_BASE64:-}" && -z "${ANDROID_KEYSTORE_PATH:-}" ]]; then
  tmp_keystore="$(mktemp "${TMPDIR:-/tmp}/party-player-android-keystore.XXXXXX")"
  chmod 600 "$tmp_keystore"
  printf '%s' "$ANDROID_KEYSTORE_BASE64" | base64 -d >"$tmp_keystore"
  if [[ ! -s "$tmp_keystore" ]]; then
    echo "ANDROID_KEYSTORE_BASE64 did not decode to a keystore" >&2
    exit 1
  fi
  export ANDROID_KEYSTORE_PATH="$tmp_keystore"
fi

if [[ -n "${ANDROID_KEYSTORE_PATH:-}" ]]; then
  echo "Android release signing: enabled"
  scripts/build-android-apk.sh --release --target "$tauri_target"
else
  echo "Android release signing: no keystore configured; using debug-sign fallback" >&2
  scripts/build-android-apk.sh --release --debug-sign --target "$tauri_target"
fi
