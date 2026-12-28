#!/usr/bin/env bash
# Optional local signing helper. Source this file and call _party_apply_keys_dir with
# a directory supplied explicitly on the command line or via PARTY_KEYS_DIR.
#
# The directory path is never stored in the repository or printed by this helper.
# Passwords are never read from disk here; export the corresponding signing password
# environment variables for the duration of the local build.

_party_apply_keys_dir() {
  local dir="${1:-}"
  [[ -n "$dir" ]] || return 0

  if [[ ! -d "$dir" ]]; then
    echo "keys_dir does not exist or is not a directory" >&2
    return 1
  fi

  if command -v stat >/dev/null 2>&1; then
    local dir_mode
    dir_mode="$(stat -c '%a' "$dir" 2>/dev/null || true)"
    if [[ -n "$dir_mode" && "${dir_mode: -2}" != "00" ]]; then
      echo "keys_dir must not be accessible by group or others (expected mode 700)" >&2
      return 1
    fi
    local unsafe
    unsafe="$(find "$dir" -maxdepth 1 -type f -perm /077 -print -quit 2>/dev/null || true)"
    if [[ -n "$unsafe" ]]; then
      echo "signing key files in keys_dir must not be accessible by group or others (expected mode 600)" >&2
      return 1
    fi
  fi

  if [[ -z "${ANDROID_KEYSTORE_PATH:-}" && -f "$dir/party-player-android-release.keystore" ]]; then
    export ANDROID_KEYSTORE_PATH="$dir/party-player-android-release.keystore"
  fi

  if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" && -f "$dir/party-player-tauri-updater.key" ]]; then
    export TAURI_SIGNING_PRIVATE_KEY
    TAURI_SIGNING_PRIVATE_KEY="$(cat "$dir/party-player-tauri-updater.key")"
  fi
}
