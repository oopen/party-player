#!/usr/bin/env bash
# Install Linux build prerequisites for the Tauri Master app.
# Supports Debian/Ubuntu (apt-get) and Fedora/RHEL (dnf).
set -euo pipefail

if [[ "$(id -u)" -eq 0 ]]; then
  SUDO=()
else
  SUDO=(sudo)
fi

export DEBIAN_FRONTEND=noninteractive
export NEEDRESTART_MODE=a
export NEEDRESTART_SUSPEND=1
APT_ENV=(env DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a NEEDRESTART_SUSPEND=1)

if command -v apt-get >/dev/null 2>&1; then
  APT_OPTS=(
    -o Dpkg::Options::=--force-confdef
    -o Dpkg::Options::=--force-confold
  )
  # CI may point apt at a runner-writable cache directory so actions/cache can
  # persist downloaded archives and package lists without touching system dirs.
  if [[ -n "${PARTY_APT_CACHE_DIR:-}" ]]; then
    apt_cache_dir="$PARTY_APT_CACHE_DIR"
    mkdir -p "$apt_cache_dir/archives/partial" "$apt_cache_dir/lists/partial"
    APT_OPTS+=(
      -o "Dir::Cache::archives=$apt_cache_dir/archives"
      -o "Dir::State::lists=$apt_cache_dir/lists"
      -o "APT::Sandbox::User=root"
    )
  fi
  "${SUDO[@]}" "${APT_ENV[@]}" apt-get "${APT_OPTS[@]}" update
  "${SUDO[@]}" "${APT_ENV[@]}" apt-get "${APT_OPTS[@]}" install -y --no-install-recommends \
    build-essential curl wget file pkg-config patchelf desktop-file-utils \
    libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev \
    libjavascriptcoregtk-4.1-dev librsvg2-dev libasound2-dev \
    libxdo-dev libayatana-appindicator3-dev
  "${SUDO[@]}" "${APT_ENV[@]}" apt-get "${APT_OPTS[@]}" install -y --no-install-recommends libfuse2t64 || \
    "${SUDO[@]}" "${APT_ENV[@]}" apt-get "${APT_OPTS[@]}" install -y --no-install-recommends libfuse2
elif command -v dnf >/dev/null 2>&1; then
  "${SUDO[@]}" dnf install -y \
    gcc gcc-c++ make cmake pkgconf-pkg-config \
    webkit2gtk4.1-devel gtk3-devel libsoup3-devel \
    javascriptcoregtk4.1-devel librsvg2-devel openssl-devel \
    alsa-lib-devel curl wget tar xz file unzip which patchelf \
    desktop-file-utils rpm-build dpkg
else
  echo "Unsupported Linux package manager: install the Tauri 2 prerequisites documented in docs/developer/setup.md." >&2
  exit 1
fi

echo "Linux build prerequisites installed."
