#!/usr/bin/env bash
# Linux arm64 development build in the cached Podman builder (debug binary only,
# no rpm/deb). For the primary fast native workflow use scripts/dev-native.sh.
# Usage: scripts/dev-linux-arm64.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=scripts/container-lib.sh
source "$ROOT/scripts/container-lib.sh"

party_builder_ensure "$ROOT"

podman exec "$PARTY_BUILDER_CONTAINER" bash -lc '
  set -euo pipefail
  export PATH=/root/.cargo/bin:/root/.local/share/pnpm:$PATH
  export RUSTC_WRAPPER=/usr/bin/sccache
  cd /workspace
  pnpm install --frozen-lockfile
  cd /workspace/apps/master
  pnpm tauri build --debug --no-bundle
'

echo "Debug binary: $ROOT/target/debug/party-player-master"
