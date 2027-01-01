#!/usr/bin/env bash
# Build a signed desktop release artifact for one target.
# Usage: scripts/release-build-desktop.sh <name> <rust-target> <appimage|nsis>
# Set PARTY_PREBUILT_WEB=1 to reuse already-built apps/master/build and build/guest directories.
set -euo pipefail

if [[ $# -ne 3 ]]; then
  echo "Usage: $0 <name> <rust-target> <appimage|nsis>" >&2
  exit 2
fi

name="$1"
target="$2"
bundle="$3"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

case "$bundle" in
  appimage)
    export APPIMAGE_EXTRACT_AND_RUN=1
    export NO_STRIP=true
    ;;
  nsis) ;;
  *)
    echo "Unsupported desktop bundle '$bundle' (expected appimage or nsis)" >&2
    exit 2
    ;;
esac

if [[ "${PARTY_DEPS_READY:-0}" != "1" || ! -d node_modules || ! -d apps/master/node_modules ]]; then
  pnpm install --frozen-lockfile --prefer-offline
fi

TAURI_ARGS=(build --target "$target" --bundles "$bundle" --ci)
if [[ "${PARTY_PREBUILT_WEB:-0}" == "1" ]]; then
  if [[ ! -f apps/master/build/index.html ]]; then
    echo "PARTY_PREBUILT_WEB=1 requires apps/master/build/index.html; run 'just build-web' or download the master-frontend artifact first." >&2
    exit 1
  fi
  if [[ ! -f build/guest/asset-manifest.json || ! -f build/guest/index.html || ! -f build/guest/screen.html ]]; then
    echo "PARTY_PREBUILT_WEB=1 requires build/guest/asset-manifest.json, index.html and screen.html; run 'just build-web' or download the guest-web artifact first." >&2
    exit 1
  fi
fi

VERSION="$(node scripts/release-version.mjs version)"
export PARTY_PLAYER_VERSION="$VERSION"
if [[ "$(node scripts/release-version.mjs release)" == "1" ]]; then
  export PARTY_PLAYER_RELEASE_BUILD=1
else
  unset PARTY_PLAYER_RELEASE_BUILD
fi
# Tauri CLI merges --config into tauri.conf.json for version injection and, when
# PARTY_PREBUILT_WEB=1, keeps the downloaded frontend instead of rebuilding it.
# Pass the override explicitly: relying on TAURI_CONFIG alone left desktop bundles
# (and updater signatures) at the base manifest version.
TAURI_CONFIG="$(node scripts/release-version.mjs tauri-config)"
export TAURI_CONFIG
TAURI_ARGS+=(--config "$TAURI_CONFIG")

echo "Building desktop artifact: $name ($target, $bundle, version $VERSION)"
pnpm --dir apps/master tauri "${TAURI_ARGS[@]}"
