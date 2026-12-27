#!/usr/bin/env bash
# Build the Tauri Master app bundles for Linux arm64 in the cached Podman builder.
# Persistent named volumes keep Cargo registry/git, rustup, pnpm store, sccache,
# Cargo target and container node_modules across container recreation.
# Usage: scripts/build-linux-arm64.sh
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

  # Container-local node_modules live in named volumes; never touch host node_modules.
  pnpm install --frozen-lockfile

  cd /workspace/apps/master
  pnpm tauri build

  cd /workspace
  mkdir -p dist/linux-arm64
  # Replace artifacts atomically so rebuilding while an older binary is still
  # running from dist/linux-arm64 never fails with "Text file busy".
  install -m 755 target/release/party-player-master dist/linux-arm64/party-player-master.new
  mv -f dist/linux-arm64/party-player-master.new dist/linux-arm64/party-player-master
  cp "target/release/bundle/deb/Party Player_0.1.0_arm64.deb" \
    dist/linux-arm64/party-player-master_0.1.0_arm64.deb.new
  mv -f dist/linux-arm64/party-player-master_0.1.0_arm64.deb.new \
    dist/linux-arm64/party-player-master_0.1.0_arm64.deb
  cp "target/release/bundle/rpm/Party Player-0.1.0-1.aarch64.rpm" \
    dist/linux-arm64/party-player-master-0.1.0-1.aarch64.rpm.new
  mv -f dist/linux-arm64/party-player-master-0.1.0-1.aarch64.rpm.new \
    dist/linux-arm64/party-player-master-0.1.0-1.aarch64.rpm
  (cd dist/linux-arm64 && sha256sum party-player-master \
    party-player-master_0.1.0_arm64.deb \
    party-player-master-0.1.0-1.aarch64.rpm > SHA256SUMS)
'

echo "Artifacts written to $ROOT/dist/linux-arm64"
