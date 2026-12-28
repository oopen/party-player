#!/usr/bin/env bash
# Resolve the release suffix used for artifact names.
# Tag builds use the tag name; other builds use g<short-sha>.
set -euo pipefail

if [[ "${GITHUB_REF_TYPE:-}" == "tag" && -n "${GITHUB_REF_NAME:-}" ]]; then
  printf '%s\n' "$GITHUB_REF_NAME"
else
  sha="${GITHUB_SHA:-$(git rev-parse HEAD)}"
  printf 'g%s\n' "${sha:0:7}"
fi
