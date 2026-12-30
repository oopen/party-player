#!/usr/bin/env bash
# Primary daily development workflow: run the Tauri Master app natively on the host
# with incremental Cargo compilation and Vite HMR (no container overhead).
#
# Usage:
#   scripts/dev-native.sh [tauri dev args...]
#
# Prerequisites: Rust toolchain from rust-toolchain.toml, Node/pnpm, and the host
# GTK3/WebKit2GTK4.1/libsoup3/librsvg/OpenSSL development packages. ALSA metadata
# is bootstrapped automatically by scripts/host-env.sh when missing.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=scripts/host-env.sh
source "$ROOT/scripts/host-env.sh"

for tool in node pnpm cargo; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Missing required host tool: $tool" >&2
    exit 1
  fi
done

if [[ ! -d "$ROOT/node_modules" || ! -d "$ROOT/apps/master/node_modules" ]]; then
  echo "Installing pnpm dependencies (frozen lockfile)..."
  pnpm --dir "$ROOT" install --frozen-lockfile
fi

export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-1}"
if command -v sccache >/dev/null 2>&1 && [[ -z "${RUSTC_WRAPPER:-}" ]]; then
  export RUSTC_WRAPPER=sccache
fi

# party-server embeds build/guest at compile time; keep it built before cargo compiles in dev mode.
echo "Building embedded Guest/Screen web assets into build/guest..."
pnpm --dir "$ROOT/apps/guest" build

cd "$ROOT/apps/master"
exec pnpm tauri dev "$@"
