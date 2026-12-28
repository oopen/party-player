#!/usr/bin/env bash
# Create or update the GitHub release and upload every assembled asset.
# Usage: scripts/release-publish.sh <tag>
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "Usage: $0 <tag>" >&2
  exit 2
fi

tag="$1"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [[ ! -d release-assets ]]; then
  echo "release-assets/ does not exist; run release-assemble first" >&2
  exit 1
fi
if ! command -v gh >/dev/null 2>&1; then
  echo "GitHub CLI (gh) is required to publish a release" >&2
  exit 1
fi

if ! gh release view "$tag" >/dev/null 2>&1; then
  gh release create "$tag" --title "Party Player $tag" --generate-notes
fi
while IFS= read -r -d '' file; do
  gh release upload "$tag" "$file" --clobber
done < <(find release-assets -type f -print0 | sort -z)
