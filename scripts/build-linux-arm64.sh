#!/usr/bin/env bash
# Build the Tauri Master app bundles for Linux arm64 in a persistent Podman builder.
# Usage: scripts/build-linux-arm64.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONTAINER="${PARTY_BUILDER_CONTAINER:-party-builder}"
IMAGE="${PARTY_BUILDER_IMAGE:-docker.io/library/fedora:45}"

if ! podman container exists "$CONTAINER"; then
  echo "Creating persistent builder container '$CONTAINER'..."
  podman run -d --name "$CONTAINER" --security-opt label=disable \
    -v "$ROOT":/workspace -w /workspace "$IMAGE" sleep infinity >/dev/null
  podman exec "$CONTAINER" bash -lc '
    set -euo pipefail
    dnf install -y --setopt=install_weak_deps=False \
      gcc gcc-c++ make cmake pkgconf-pkg-config webkit2gtk4.1-devel gtk3-devel \
      libsoup3-devel javascriptcoregtk4.1-devel librsvg2-devel openssl-devel \
      alsa-lib-devel curl tar xz file rpm-build dpkg nodejs npm patchelf which \
      >/tmp/dnf-release.log 2>&1
    if [ ! -x /root/.cargo/bin/rustc ]; then
      curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain stable >/tmp/rustup-release.log 2>&1
    fi
    npm install -g pnpm@12.30.1 >/tmp/pnpm-release.log 2>&1
  '
elif ! podman container inspect -f '{{.State.Running}}' "$CONTAINER" | grep -q true; then
  podman start "$CONTAINER" >/dev/null
fi

# A container created by the fast dev script may lack the packaging tools.
podman exec "$CONTAINER" bash -lc '
  set -euo pipefail
  if ! command -v rpmbuild >/dev/null 2>&1 || ! command -v dpkg-deb >/dev/null 2>&1; then
    dnf install -y --setopt=install_weak_deps=False rpm-build dpkg >/tmp/dnf-release-extra.log 2>&1
  fi
'

podman exec "$CONTAINER" bash -lc '
  set -euo pipefail
  export PATH=/root/.cargo/bin:$PATH
  cd /workspace
  # Host and container pnpm use different stores; recreate node_modules whenever this build
  # tree was touched outside the container (marker missing) to avoid broken optional bindings.
  if [ ! -f node_modules/.party-builder-ready ] || [ ! -d apps/master/node_modules ]; then
    rm -rf node_modules apps/master/node_modules
    pnpm install --frozen-lockfile
    touch node_modules/.party-builder-ready
  fi
  cd /workspace/apps/master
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
