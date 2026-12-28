#!/usr/bin/env bash
# List or delete local and remote branches already merged into develop.
# Usage: scripts/git-branch-prune.sh [--apply]
set -euo pipefail

apply=0
if [[ $# -gt 1 ]]; then
  echo "Usage: $0 [--apply]" >&2
  exit 2
fi
if [[ $# -eq 1 ]]; then
  case "$1" in
    --apply) apply=1 ;;
    -h | --help)
      echo "Usage: $0 [--apply]"
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 2
      ;;
  esac
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
base="${BASE_BRANCH:-develop}"
current="$(git branch --show-current)"

git fetch --prune origin >/dev/null

mapfile -t local_branches < <(
  git branch --merged "$base" --format='%(refname:short)' |
    grep -Ev "^(main|develop|${base}|${current})$" || true
)
mapfile -t remote_branches < <(
  git for-each-ref --merged "refs/remotes/origin/$base" --format='%(refname)' refs/remotes/origin |
    sed 's|^refs/remotes/origin/||' |
    grep -Ev "^(HEAD|main|develop|${base})$" || true
)

if [[ ${#local_branches[@]} -eq 0 && ${#remote_branches[@]} -eq 0 ]]; then
  echo "No merged branches to clean up."
  exit 0
fi

if [[ "$apply" -eq 0 ]]; then
  echo "Dry run (pass --apply to delete):"
else
  echo "Cleaning merged branches:"
fi

for branch in "${local_branches[@]}"; do
  [[ -n "$branch" ]] || continue
  if [[ "$apply" -eq 0 ]]; then
    echo "  would delete local branch: $branch"
  else
    echo "  delete local branch: $branch"
    git branch -d "$branch"
  fi
done

for branch in "${remote_branches[@]}"; do
  [[ -n "$branch" ]] || continue
  if [[ "$apply" -eq 0 ]]; then
    echo "  would delete remote branch: origin/$branch"
  else
    echo "  delete remote branch: origin/$branch"
    git push origin --delete "$branch"
  fi
done
