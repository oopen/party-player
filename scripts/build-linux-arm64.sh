#!/usr/bin/env bash
# Build the Tauri Master app bundles for Linux arm64 in a Fedora 45 container.
# Usage: scripts/build-linux-arm64.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

podman run --rm --security-opt label=disable \
  -v "$ROOT":/workspace -w /workspace/apps/master docker.io/library/fedora:45 bash -lc '
    set -euo pipefail
    dnf install -y --setopt=install_weak_deps=False \
      gcc gcc-c++ make cmake pkgconf-pkg-config webkit2gtk4.1-devel gtk3-devel \
      libsoup3-devel javascriptcoregtk4.1-devel librsvg2-devel openssl-devel \
      alsa-lib-devel curl tar xz file rpm-build dpkg nodejs npm patchelf which
    if [ ! -x /root/.cargo/bin/rustc ]; then
      curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain stable
    fi
    export PATH=/root/.cargo/bin:$PATH
    npm install -g pnpm@12.30.1 >/dev/null
    pnpm install --frozen-lockfile
    pnpm tauri build
  '

mkdir -p "$ROOT/dist/linux-arm64"
cp "$ROOT/apps/master/src-tauri/target/release/party-player-master" "$ROOT/dist/linux-arm64/"
cp "$ROOT/apps/master/src-tauri/target/release/bundle/deb/Party Player_0.1.0_arm64.deb" \
  "$ROOT/dist/linux-arm64/party-player-master_0.1.0_arm64.deb"
cp "$ROOT/apps/master/src-tauri/target/release/bundle/rpm/Party Player-0.1.0-1.aarch64.rpm" \
  "$ROOT/dist/linux-arm64/party-player-master-0.1.0-1.aarch64.rpm"
(cd "$ROOT/dist/linux-arm64" && sha256sum party-player-master party-player-master_0.1.0_arm64.deb \
  party-player-master-0.1.0-1.aarch64.rpm > SHA256SUMS)

echo "Artifacts written to $ROOT/dist/linux-arm64"
