#!/usr/bin/env bash
# Stage the built Android APK for a release job.
# Usage: scripts/release-stage-android.sh <name> <suffix>
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "Usage: $0 <name> <suffix>" >&2
  exit 2
fi

name="$1"
suffix="$2"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

stage="staging/$name"
mkdir -p "$stage"
shopt -s nullglob
apks=(dist/android/*.apk)
if [[ ${#apks[@]} -ne 1 ]]; then
  echo "Expected exactly one staged APK under dist/android, found ${#apks[@]}" >&2
  printf '  %s\n' "${apks[@]}" >&2
  exit 1
fi
cp "${apks[0]}" "$stage/party-player-master-$name-$suffix.apk"
find "$stage" -maxdepth 2 -type f | sort
