#!/usr/bin/env bash
# Check host prerequisites and report actionable diagnostics.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

failures=0
check_command() {
  local name="$1"
  local hint="$2"
  if command -v "$name" >/dev/null 2>&1; then
    printf 'ok   %-12s %s\n' "$name" "$(command -v "$name")"
  else
    printf 'FAIL %-12s missing (%s)\n' "$name" "$hint"
    failures=$((failures + 1))
  fi
}

check_command git "install git"
check_command just "install just: https://just.systems/manual/"
check_command node "install Node.js >= 22"
check_command pnpm "enable pnpm via corepack or npm install -g pnpm"
check_command cargo "install Rust via rustup"
check_command rustc "install Rust via rustup"
check_command pkg-config "install pkg-config and the Tauri Linux development packages"

if command -v node >/dev/null 2>&1; then
  echo "info node         $(node --version)"
fi
if command -v pnpm >/dev/null 2>&1; then
  echo "info pnpm         $(pnpm --version)"
fi
if command -v rustc >/dev/null 2>&1; then
  echo "info rustc        $(rustc --version)"
fi
if command -v just >/dev/null 2>&1; then
  echo "info just         $(just --version)"
fi

# shellcheck source=scripts/host-env.sh
if source "$ROOT/scripts/host-env.sh"; then
  echo "ok   ALSA         ${PARTY_ALSA_SOURCE:-unknown}"
else
  echo "FAIL ALSA         install alsa-lib development files or fix dnf/rpm2cpio"
  failures=$((failures + 1))
fi

if command -v pkg-config >/dev/null 2>&1; then
  for package in gtk+-3.0 webkit2gtk-4.1 libsoup-3.0 javascriptcoregtk-4.1 librsvg-2.0 openssl; do
    if pkg-config --exists "$package" 2>/dev/null; then
      printf 'ok   pkg-config   %s\n' "$package"
    else
      printf 'FAIL pkg-config   %s (run: just env-linux-deps)\n' "$package"
      failures=$((failures + 1))
    fi
  done
fi

if [[ -d "${ANDROID_HOME:-$HOME/Android/Sdk}" ]]; then
  echo "ok   Android SDK  ${ANDROID_HOME:-$HOME/Android/Sdk}"
else
  echo "info Android SDK  not present (optional; run: just env-android)"
fi

if ((failures > 0)); then
  echo
  echo "$failures prerequisite check(s) failed."
  exit 1
fi
echo
echo "Host prerequisites look good."
