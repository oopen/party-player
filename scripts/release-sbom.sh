#!/usr/bin/env bash
# Generate the CycloneDX SBOM for a release.
# Usage: scripts/release-sbom.sh <suffix>
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "Usage: $0 <suffix>" >&2
  exit 2
fi

suffix="$1"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

mkdir -p staging/sbom
export PARTY_PLAYER_VERSION="$(node scripts/release-version.mjs version)"
node scripts/generate-sbom.mjs >"staging/sbom/sbom-${suffix}.cdx.json"
echo "Wrote staging/sbom/sbom-${suffix}.cdx.json (version ${PARTY_PLAYER_VERSION})"
