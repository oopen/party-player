#!/usr/bin/env bash
# Prepare the native Linux host environment for building Party Player.
#
# The host already has GTK3/WebKit2GTK4.1/libsoup3/JavaScriptCore/librsvg/OpenSSL
# development packages. Only ALSA development metadata is often missing; when
# pkg-config cannot find `alsa`, bootstrap `alsa-lib-devel` once into a persistent
# local sysroot under ~/.cache/party-player (no root, no global package installs).
#
# Usage:
#   source scripts/host-env.sh
#   scripts/host-env.sh

set -euo pipefail

_party_host_env() {
  local root_dir
  root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

  if pkg-config --exists alsa 2>/dev/null; then
    export PARTY_ALSA_SOURCE="system"
    export PARTY_REPO_ROOT="$root_dir"
    return 0
  fi

  local cache_dir="${PARTY_ALSA_SYSROOT:-$HOME/.cache/party-player/alsa-sysroot}"
  local pc_dir="$cache_dir/usr/lib64/pkgconfig"
  local header="$cache_dir/usr/include/alsa/asoundlib.h"
  local pc_file="$pc_dir/alsa.pc"

  if [[ ! -f "$pc_file" || ! -f "$header" ]]; then
    echo "Bootstrapping ALSA development metadata into $cache_dir ..."
    local downloads_dir="${PARTY_TOOLCHAIN_CACHE:-$HOME/.cache/party-player}/downloads"
    mkdir -p "$cache_dir" "$downloads_dir"

    local rpm_file=""
    if command -v dnf >/dev/null 2>&1; then
      dnf download --destdir "$downloads_dir" alsa-lib-devel >/dev/null
      rpm_file="$(find "$downloads_dir" -maxdepth 1 -name 'alsa-lib-devel-*.rpm' -type f -printf '%T@ %p\n' 2>/dev/null | sort -nr | head -1 | cut -d' ' -f2- || true)"
    fi
    if [[ -z "$rpm_file" || ! -f "$rpm_file" ]]; then
      echo "Could not download alsa-lib-devel RPM; install it with your package manager or set PARTY_ALSA_SYSROOT." >&2
      return 1
    fi
    if ! command -v rpm2cpio >/dev/null 2>&1 || ! command -v cpio >/dev/null 2>&1; then
      echo "rpm2cpio/cpio are required to extract $rpm_file" >&2
      return 1
    fi

    rpm2cpio "$rpm_file" | cpio -idm --quiet -D "$cache_dir"

    # The runtime libasound.so.2 is present on the host; provide the linker
    # symlink expected by `-lasound` inside the cached sysroot.
    if [[ -e /usr/lib64/libasound.so.2 ]]; then
      ln -sfn /usr/lib64/libasound.so.2 "$cache_dir/usr/lib64/libasound.so"
    fi

    # Make pkg-config output paths inside the persistent cache only for ALSA.
    sed -i \
      -e "s|^prefix=.*|prefix=$cache_dir/usr|" \
      -e "s|^libdir=.*|libdir=$cache_dir/usr/lib64|" \
      -e "s|^includedir=.*|includedir=$cache_dir/usr/include|" \
      "$pc_file"
    if [[ -f "$pc_dir/alsa-topology.pc" ]]; then
      sed -i \
        -e "s|^prefix=.*|prefix=$cache_dir/usr|" \
        -e "s|^libdir=.*|libdir=$cache_dir/usr/lib64|" \
        -e "s|^includedir=.*|includedir=$cache_dir/usr/include|" \
        "$pc_dir/alsa-topology.pc"
    fi
  fi

  export PKG_CONFIG_PATH="$pc_dir${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
  export LIBRARY_PATH="$cache_dir/usr/lib64${LIBRARY_PATH:+:$LIBRARY_PATH}"
  export LD_LIBRARY_PATH="$cache_dir/usr/lib64${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  export PARTY_ALSA_SOURCE="$cache_dir"
  export PARTY_REPO_ROOT="$root_dir"

  if ! pkg-config --exists alsa; then
    echo "pkg-config still cannot resolve ALSA after bootstrapping $cache_dir" >&2
    return 1
  fi
}

_party_host_env

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  echo "ALSA source: $PARTY_ALSA_SOURCE"
  echo "PKG_CONFIG_PATH=${PKG_CONFIG_PATH:-}"
  pkg-config --cflags --libs alsa
fi
