#!/usr/bin/env bash
# Build a signed desktop release artifact for one target.
# Usage: scripts/release-build-desktop.sh <name> <rust-target> <appimage|nsis>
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

echo "Building desktop artifact: $name ($target, $bundle)"
pnpm install --frozen-lockfile
pnpm --dir apps/master tauri build \
  --target "$target" \
  --bundles "$bundle" \
  --ci
