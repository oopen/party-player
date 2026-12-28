#!/usr/bin/env bash
# Build one Android release APK inside the prepared SDK/NDK environment.
# Usage: scripts/release-build-android.sh <tauri-target> <rust-target> <clang-target> <android-include>
set -euo pipefail

if [[ $# -ne 4 ]]; then
  echo "Usage: $0 <tauri-target> <rust-target> <clang-target> <android-include>" >&2
  exit 2
fi

tauri_target="$1"
rust_target="$2"
clang_target="$3"
android_include="$4"
echo "Building Android release APK: $tauri_target ($rust_target)"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

pnpm install --frozen-lockfile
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
