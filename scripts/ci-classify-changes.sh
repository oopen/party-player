#!/usr/bin/env bash
# Print whether a list of changed paths is documentation/specification only.
# Usage: scripts/ci-classify-changes.sh <changed-path>...
# Output: true for docs/**, specs/** (excluding docs/website/**) and root *.md;
# false for any other path, including an empty list.
set -euo pipefail

docs_only=true
if [[ $# -eq 0 ]]; then
  docs_only=false
fi

for changed_path in "$@"; do
  [[ -n "$changed_path" ]] || continue
  case "$changed_path" in
    docs/website/*)
      docs_only=false
      break
      ;;
    docs/* | specs/*)
      ;;
    *.md)
      if [[ "$changed_path" == */* ]]; then
        docs_only=false
        break
      fi
      ;;
    *)
      docs_only=false
      break
      ;;
  esac
done

printf '%s\n' "$docs_only"
