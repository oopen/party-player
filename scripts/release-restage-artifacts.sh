#!/usr/bin/env bash
# Restage downloaded main-matrix artifacts from the commit suffix to a tag suffix.
# Only renames exact suffix-matching release files; bytes and .sig files are untouched.
# Usage: scripts/release-restage-artifacts.sh <source-suffix> <target-suffix> [source-sha]
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 ]]; then
  echo "Usage: $0 <source-suffix> <target-suffix> [source-sha]" >&2
  exit 2
fi

source_suffix="$1"
target_suffix="$2"
source_sha="${3:-}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [[ ! "$source_suffix" =~ ^g[0-9a-f]{7,}$ ]]; then
  echo "Invalid source suffix '$source_suffix' (expected g<short-sha>)" >&2
  exit 2
fi
if [[ ! "$target_suffix" =~ ^[A-Za-z0-9._-]+$ ]]; then
  echo "Invalid target suffix '$target_suffix'" >&2
  exit 2
fi
if [[ "$source_suffix" == "$target_suffix" ]]; then
  echo "Source and target suffixes are identical: $source_suffix" >&2
  exit 2
fi
if [[ -n "$source_sha" ]]; then
  if [[ ! "$source_sha" =~ ^[0-9a-f]{40}$ ]]; then
    echo "Invalid source commit SHA '$source_sha'" >&2
    exit 2
  fi
  expected_source_suffix="g${source_sha:0:7}"
  if [[ "$source_suffix" != "$expected_source_suffix" ]]; then
    echo "Source suffix '$source_suffix' does not match commit ${source_sha} (expected '${expected_source_suffix}')" >&2
    exit 1
  fi
fi

if [[ ! -d dist ]]; then
  echo "No downloaded artifacts found under dist/" >&2
  exit 1
fi

targets=(
  linux-amd64
  linux-arm64
  windows-x64
  windows-arm64
  android-arm64
  android-armv7
  android-x86_64
  android-x86
)

declare -a from_paths=()
declare -a to_paths=()
declare -A seen_targets=()

while IFS= read -r -d '' file; do
  base="${file##*/}"
  new_base=""
  matched=false

  for target in "${targets[@]}"; do
    case "$base" in
      "party-player-master-${target}-${source_suffix}" | \
      "party-player-master-${target}-${source_suffix}.exe" | \
      "party-player-master-${target}-${source_suffix}.AppImage" | \
      "party-player-master-${target}-${source_suffix}.AppImage.sig" | \
      "party-player-master-${target}-${source_suffix}.apk" | \
      "party-player-master-${target}-${source_suffix}-setup.exe" | \
      "party-player-master-${target}-${source_suffix}-setup.exe.sig")
        new_base="${base/-${source_suffix}/-${target_suffix}}"
        matched=true
        break
        ;;
    esac
  done

  if [[ "$matched" != true ]]; then
    if [[ "$base" == "sbom-${source_suffix}.cdx.json" ]]; then
      new_base="sbom-${target_suffix}.cdx.json"
      matched=true
    fi
  fi

  if [[ "$matched" != true ]]; then
    echo "Unexpected artifact file in dist/: $file" >&2
    exit 1
  fi

  if [[ -n "${seen_targets[$new_base]:-}" ]]; then
    echo "Duplicate target artifact name '$new_base' from '$file' and '${seen_targets[$new_base]}'" >&2
    exit 1
  fi
  seen_targets["$new_base"]="$file"

  directory="$(dirname "$file")"
  from_paths+=("$file")
  to_paths+=("${directory}/${new_base}")
done < <(find dist -type f -print0 | sort -z)

expected_targets=(
  "party-player-master-linux-amd64-${target_suffix}"
  "party-player-master-linux-amd64-${target_suffix}.AppImage"
  "party-player-master-linux-amd64-${target_suffix}.AppImage.sig"
  "party-player-master-linux-arm64-${target_suffix}"
  "party-player-master-linux-arm64-${target_suffix}.AppImage"
  "party-player-master-linux-arm64-${target_suffix}.AppImage.sig"
  "party-player-master-windows-x64-${target_suffix}.exe"
  "party-player-master-windows-x64-${target_suffix}-setup.exe"
  "party-player-master-windows-x64-${target_suffix}-setup.exe.sig"
  "party-player-master-windows-arm64-${target_suffix}.exe"
  "party-player-master-windows-arm64-${target_suffix}-setup.exe"
  "party-player-master-windows-arm64-${target_suffix}-setup.exe.sig"
  "party-player-master-android-arm64-${target_suffix}.apk"
  "party-player-master-android-armv7-${target_suffix}.apk"
  "party-player-master-android-x86_64-${target_suffix}.apk"
  "party-player-master-android-x86-${target_suffix}.apk"
  "sbom-${target_suffix}.cdx.json"
)

for expected in "${expected_targets[@]}"; do
  if [[ -z "${seen_targets[$expected]:-}" ]]; then
    echo "Missing expected artifact for suffix '${target_suffix}': $expected" >&2
    exit 1
  fi
done

if [[ "${#from_paths[@]}" -ne "${#expected_targets[@]}" ]]; then
  echo "Expected ${#expected_targets[@]} artifacts, found ${#from_paths[@]} files under dist/." >&2
  exit 1
fi

for index in "${!from_paths[@]}"; do
  mv -- "${from_paths[$index]}" "${to_paths[$index]}"
  printf '%s -> %s\n' "${from_paths[$index]}" "${to_paths[$index]}"
done

echo "Restaged ${#from_paths[@]} artifacts from '${source_suffix}' to '${target_suffix}'."
