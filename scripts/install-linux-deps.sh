#!/usr/bin/env bash
# Install Linux build prerequisites for the Tauri Master app.
# Supports Debian/Ubuntu (apt-get) and Fedora/RHEL (dnf).
set -euo pipefail

if [[ "$(id -u)" -eq 0 ]]; then
  SUDO=()
else
  SUDO=(sudo)
fi

if command -v apt-get >/dev/null 2>&1; then
  "${SUDO[@]}" apt-get update
  "${SUDO[@]}" apt-get install -y --no-install-recommends \
    build-essential curl wget file pkg-config patchelf desktop-file-utils \
    libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev \
    libjavascriptcoregtk-4.1-dev librsvg2-dev libasound2-dev \
    libxdo-dev libayatana-appindicator3-dev
  "${SUDO[@]}" apt-get install -y --no-install-recommends libfuse2t64 || \
    "${SUDO[@]}" apt-get install -y --no-install-recommends libfuse2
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
