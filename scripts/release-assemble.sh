#!/usr/bin/env bash
# Assemble downloaded matrix artifacts, manifests, updater signatures and checksums.
# Usage: scripts/release-assemble.sh <suffix> <commit> [repo-url] [release-url] [download-url]
set -euo pipefail

if [[ $# -lt 2 || $# -gt 5 ]]; then
  echo "Usage: $0 <suffix> <commit> [repo-url] [release-url] [download-url]" >&2
  exit 2
fi

suffix="$1"
commit="$2"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

server_url="${GITHUB_SERVER_URL:-https://github.com}"
repo="${GITHUB_REPOSITORY:-oOpen/party-player}"
tag="${GITHUB_REF_NAME:-$suffix}"
repo_url="${3:-${server_url}/${repo}}"
release_url="${4:-${repo_url}/releases/tag/${tag}}"
download_url="${5:-${repo_url}/releases/download/${tag}}"

if [[ ! -d dist ]]; then
  echo "No downloaded artifacts found under dist/" >&2
  exit 1
fi

rm -rf release-assets
mkdir -p release-assets
while IFS= read -r -d '' file; do
  name="$(basename "$file")"
  if [[ "$name" == SHA256SUMS* ]]; then
    continue
  fi
  case "$name" in
    *.deb|*.rpm|*.msi|*.nsis|*.dmg|*.app)
      echo "Forbidden release artifact: $name" >&2
      exit 1
      ;;
  esac
  if [[ -e "release-assets/$name" ]]; then
    echo "Duplicate release asset name: $name" >&2
    exit 1
  fi
  cp "$file" "release-assets/$name"
done < <(find dist -type f -print0 | sort -z)

required=(
  "party-player-master-linux-amd64-${suffix}"
  "party-player-master-linux-amd64-${suffix}.AppImage"
  "party-player-master-linux-amd64-${suffix}.AppImage.sig"
  "party-player-master-linux-arm64-${suffix}"
  "party-player-master-linux-arm64-${suffix}.AppImage"
  "party-player-master-linux-arm64-${suffix}.AppImage.sig"
  "party-player-master-windows-x64-${suffix}.exe"
  "party-player-master-windows-x64-${suffix}-setup.exe"
  "party-player-master-windows-x64-${suffix}-setup.exe.sig"
  "party-player-master-windows-arm64-${suffix}.exe"
  "party-player-master-windows-arm64-${suffix}-setup.exe"
  "party-player-master-windows-arm64-${suffix}-setup.exe.sig"
  "party-player-master-android-arm64-${suffix}.apk"
  "party-player-master-android-armv7-${suffix}.apk"
  "party-player-master-android-x86_64-${suffix}.apk"
  "party-player-master-android-x86-${suffix}.apk"
  "sbom-${suffix}.cdx.json"
)
for required_file in "${required[@]}"; do
  if [[ ! -f "release-assets/$required_file" ]]; then
    echo "Missing release asset: $required_file" >&2
    exit 1
  fi
done

node scripts/generate-release-manifest.mjs \
  release-assets \
  "$suffix" \
  "$commit" \
  "$repo_url" \
  "$release_url" \
  "$download_url"

manifest_file="party-player-${suffix}-release.json"
if [[ ! -f "release-assets/$manifest_file" ]]; then
  echo "Missing release manifest: $manifest_file" >&2
  exit 1
fi

node scripts/generate-updater-manifest.mjs \
  release-assets \
  "$suffix" \
  "$release_url" \
  "$download_url"

if [[ ! -f "release-assets/latest.json" ]]; then
  echo "Missing updater manifest: latest.json" >&2
  exit 1
fi

node scripts/generate-checksums.mjs release-assets "SHA256SUMS-${suffix}"
node scripts/verify-release.mjs "$suffix" release-assets
ls -lh release-assets
