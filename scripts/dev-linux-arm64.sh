#!/usr/bin/env bash
# Fast Linux arm64 development build: persistent Podman builder, debug binary only, no rpm/deb.
# Usage: scripts/dev-linux-arm64.sh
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
      alsa-lib-devel curl tar xz file patchelf which nodejs npm >/tmp/dnf-dev.log 2>&1
    if [ ! -x /root/.cargo/bin/rustc ]; then
      curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain stable >/tmp/rustup-dev.log 2>&1
    fi
    npm install -g pnpm@12.30.1 >/tmp/pnpm-dev.log 2>&1
  '
elif ! podman container inspect -f '{{.State.Running}}' "$CONTAINER" | grep -q true; then
  podman start "$CONTAINER" >/dev/null
fi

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
  pnpm tauri build --debug --no-bundle
'

echo "Debug binary: $ROOT/apps/master/src-tauri/target/debug/party-player-master"
