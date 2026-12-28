#!/usr/bin/env bash
# Trigger the oopen.github.io deploy after a release.
# Usage: scripts/release-dispatch-site.sh <tag>
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "Usage: $0 <tag>" >&2
  exit 2
fi

tag="$1"
if [[ -z "${SITE_DISPATCH_TOKEN:-}" ]]; then
  echo "SITE_DISPATCH_TOKEN is not configured; skipping oopen.github.io dispatch."
  exit 0
fi

export GH_TOKEN="${GH_TOKEN:-$SITE_DISPATCH_TOKEN}"
server_url="${GITHUB_SERVER_URL:-https://github.com}"
repo="${GITHUB_REPOSITORY:-oOpen/party-player}"
gh api repos/oOpen/oopen.github.io/dispatches \
  -f event_type=party-player-release \
  -f "client_payload[tag]=${tag}" \
  -f "client_payload[release_url]=${server_url}/${repo}/releases/tag/${tag}"
echo "Dispatched oopen.github.io deploy for ${tag}."
