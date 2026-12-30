#!/usr/bin/env bash
# Resolve the release suffix used for artifact names.
# Tag builds use the tag name; other builds use g<short-sha>.
set -euo pipefail

if [[ "${GITHUB_REF_TYPE:-}" == "tag" && -n "${GITHUB_REF_NAME:-}" ]]; then
  printf '%s\n' "$GITHUB_REF_NAME"
  exit 0
fi

sha="${RELEASE_COMMIT_SHA:-${GITHUB_SHA:-$(git rev-parse HEAD)}}"
if [[ ! "$sha" =~ ^[0-9a-fA-F]{7,40}$ ]]; then
  echo "Invalid commit SHA for release suffix: '${sha}'" >&2
  exit 1
fi
sha="${sha,,}"
printf 'g%s\n' "${sha:0:7}"
