#!/usr/bin/env bash
# Stage the built desktop binary, bundle and updater signature for a release job.
# Usage: scripts/release-stage-desktop.sh <name> <rust-target> <appimage|nsis> <suffix>
set -euo pipefail

if [[ $# -ne 4 ]]; then
  echo "Usage: $0 <name> <rust-target> <appimage|nsis> <suffix>" >&2
  exit 2
fi

name="$1"
target="$2"
bundle="$3"
suffix="$4"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

stage="staging/$name"
mkdir -p "$stage"
release_dir="target/$target/release"

if [[ -f "$release_dir/party-player-master.exe" ]]; then
  cp "$release_dir/party-player-master.exe" \
    "$stage/party-player-master-$name-$suffix.exe"
elif [[ -f "$release_dir/party-player-master" ]]; then
  cp "$release_dir/party-player-master" \
    "$stage/party-player-master-$name-$suffix"
  chmod +x "$stage/party-player-master-$name-$suffix"
else
  echo "No release binary found under $release_dir" >&2
  exit 1
fi

if [[ "$bundle" == "appimage" ]]; then
  found=0
  for appimage in "$release_dir"/bundle/appimage/*.AppImage; do
    if [[ -f "$appimage" ]]; then
      cp "$appimage" "$stage/party-player-master-$name-$suffix.AppImage"
      if [[ ! -f "$appimage.sig" ]]; then
        echo "No updater signature produced for $appimage" >&2
        exit 1
      fi
      cp "$appimage.sig" "$stage/party-player-master-$name-$suffix.AppImage.sig"
      found=1
    fi
  done
  if [[ "$found" -ne 1 ]]; then
    echo "No AppImage produced under $release_dir/bundle/appimage" >&2
    exit 1
  fi
fi

if [[ "$bundle" == "nsis" ]]; then
  found=0
  for installer in "$release_dir"/bundle/nsis/*-setup.exe; do
    if [[ -f "$installer" ]]; then
      cp "$installer" "$stage/party-player-master-$name-$suffix-setup.exe"
      if [[ ! -f "$installer.sig" ]]; then
        echo "No updater signature produced for $installer" >&2
        exit 1
      fi
      cp "$installer.sig" "$stage/party-player-master-$name-$suffix-setup.exe.sig"
      found=1
    fi
  done
  if [[ "$found" -ne 1 ]]; then
    echo "No NSIS installer produced under $release_dir/bundle/nsis" >&2
    exit 1
  fi
fi

find "$stage" -maxdepth 2 -type f | sort
