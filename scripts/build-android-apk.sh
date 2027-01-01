#!/usr/bin/env bash
# Build an installable Android artifact for the Party Player Master app.
#
# Default: debug-signed APK for arm64-v8a (aarch64), copied to dist/android/ together
# with SHA256SUMS. Server-side/local toolchains stay cached under ~/.cache/party-player.
#
# Usage:
#   scripts/build-android-apk.sh                 # debug-signed APK, aarch64
#   scripts/build-android-apk.sh --debug         # same
#   scripts/build-android-apk.sh --release       # release APK (signed if keystore env is set)
#   scripts/build-android-apk.sh --release --debug-sign
#                                               # optimized release signed with the local
#                                               # Android debug key (sideloading/testing only)
#   scripts/build-android-apk.sh --aab           # also build an Android App Bundle
#   scripts/build-android-apk.sh --target armv7  # choose ABI (repeatable)
#   scripts/build-android-apk.sh --all-targets   # all four Rust Android targets
#
# Optional release signing (kept outside git; generated keystore.properties is temporary):
#   ANDROID_KEYSTORE_PATH=/path/to/release.keystore
#   ANDROID_KEYSTORE_PASSWORD=...
#   ANDROID_KEY_ALIAS=...
#   ANDROID_KEY_PASSWORD=...   (defaults to ANDROID_KEYSTORE_PASSWORD)

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=scripts/android-env.sh
source "$ROOT/scripts/android-env.sh"

MODE="debug"
DEBUG_SIGN=0
BUILD_AAB=0
TARGETS=()

usage() {
  sed -n '2,23p' "$0" | sed 's/^# \{0,1\}//'
}

while (($# > 0)); do
  case "$1" in
    --debug) MODE="debug"; shift ;;
    --release) MODE="release"; shift ;;
    --debug-sign) DEBUG_SIGN=1; shift ;;
    --aab) BUILD_AAB=1; shift ;;
    --target)
      [[ $# -ge 2 ]] || { echo "--target needs an ABI (aarch64, armv7, i686, x86_64)" >&2; exit 2; }
      TARGETS+=("$2"); shift 2 ;;
    --all-targets) TARGETS=(aarch64 armv7 i686 x86_64); shift ;;
    -h | --help) usage; exit 0 ;;
    *) echo "Unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if ((${#TARGETS[@]} == 0)); then
  if [[ -n "${PARTY_ANDROID_TARGETS:-}" ]]; then
    read -r -a TARGETS <<<"$PARTY_ANDROID_TARGETS"
  else
    TARGETS=(aarch64)
  fi
fi

declare -A TRIPLES=(
  [aarch64]="aarch64-linux-android"
  [armv7]="armv7-linux-androideabi"
  [i686]="i686-linux-android"
  [x86_64]="x86_64-linux-android"
)

for target in "${TARGETS[@]}"; do
  if [[ -z "${TRIPLES[$target]:-}" ]]; then
    echo "Unsupported Android target '$target' (expected aarch64, armv7, i686 or x86_64)" >&2
    exit 2
  fi
  triple="${TRIPLES[$target]}"
  if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed | grep -qx "$triple"; then
    echo "Rust target $triple is missing; run: rustup target add $triple" >&2
    exit 1
  fi
done

if [[ ! -d "$ROOT/node_modules" || ! -d "$ROOT/apps/master/node_modules" ]]; then
  echo "Installing pnpm dependencies (frozen lockfile)..."
  pnpm --dir "$ROOT" install --frozen-lockfile
fi

VERSION="$(node "$ROOT/scripts/release-version.mjs" version)"
VERSION_CODE="$(node "$ROOT/scripts/release-version.mjs" version-code)"
export PARTY_PLAYER_VERSION="$VERSION"
if [[ "$(node "$ROOT/scripts/release-version.mjs" release)" == "1" ]]; then
  export PARTY_PLAYER_RELEASE_BUILD=1
else
  unset PARTY_PLAYER_RELEASE_BUILD
fi

if [[ "${PARTY_PREBUILT_WEB:-0}" == "1" ]]; then
  if [[ ! -f "$ROOT/apps/master/build/index.html" ]]; then
    echo "PARTY_PREBUILT_WEB=1 requires apps/master/build/index.html; run 'just build-web' or download the master-frontend artifact first." >&2
    exit 1
  fi
  if [[ ! -f "$ROOT/build/guest/asset-manifest.json" || ! -f "$ROOT/build/guest/index.html" || ! -f "$ROOT/build/guest/screen.html" ]]; then
    echo "PARTY_PREBUILT_WEB=1 requires build/guest/asset-manifest.json, index.html and screen.html; run 'just build-web' or download the guest-web artifact first." >&2
    exit 1
  fi
fi
TAURI_CONFIG="$(node "$ROOT/scripts/release-version.mjs" tauri-config)"
export TAURI_CONFIG
STAMP="$(date +%s)"
TAURI_ARGS=(android build)
if [[ "$MODE" == "debug" ]]; then
  TAURI_ARGS+=(--debug)
  # Android debug APKs are used directly on phones; a little optimization keeps audio/ONNX
  # responsive without changing debuggability/signing.
  export CARGO_PROFILE_DEV_OPT_LEVEL="${CARGO_PROFILE_DEV_OPT_LEVEL:-2}"
fi
TAURI_ARGS+=(--apk)
if ((BUILD_AAB)); then
  TAURI_ARGS+=(--aab)
fi
TAURI_ARGS+=(--target "${TARGETS[@]}")
TAURI_ARGS+=(--ci)
# Explicitly pass the tag-derived config; Android Gradle reads versionName/versionCode
# from the merged Tauri config, not from the TAURI_CONFIG environment variable alone.
TAURI_ARGS+=(--config "$TAURI_CONFIG")

# Optional release signing via the standard Android keystore.properties file.
KEYSTORE_PROPS="$ROOT/apps/master/src-tauri/gen/android/keystore.properties"
cleanup_keystore_props() {
  rm -f "$KEYSTORE_PROPS"
}
if [[ "$MODE" == "release" && "$DEBUG_SIGN" == 1 && -n "${ANDROID_KEYSTORE_PATH:-}" ]]; then
  echo "Both --debug-sign and ANDROID_KEYSTORE_PATH are set; refusing to mix signing keys." >&2
  exit 2
fi
if [[ "$MODE" == "release" && "$DEBUG_SIGN" == 1 ]]; then
  debug_keystore="${ANDROID_USER_HOME:-$HOME/.android}/debug.keystore"
  if [[ ! -f "$debug_keystore" ]]; then
    mkdir -p "$(dirname "$debug_keystore")"
    "$JAVA_HOME/bin/keytool" -genkeypair -v \
      -keystore "$debug_keystore" -storepass android \
      -alias androiddebugkey -keypass android \
      -keyalg RSA -keysize 2048 -validity 10000 \
      -dname "CN=Android Debug,O=Android,C=US" >/dev/null 2>&1
  fi
  export ANDROID_KEYSTORE_PATH="$debug_keystore"
  export ANDROID_KEYSTORE_PASSWORD=android
  export ANDROID_KEY_ALIAS=androiddebugkey
  export ANDROID_KEY_PASSWORD=android
  echo "Signing optimized release artifact with the local Android debug keystore (test only)."
fi
if [[ "$MODE" == "release" && -n "${ANDROID_KEYSTORE_PATH:-}" ]]; then
  if [[ ! -f "$ANDROID_KEYSTORE_PATH" ]]; then
    echo "ANDROID_KEYSTORE_PATH does not exist: $ANDROID_KEYSTORE_PATH" >&2
    exit 1
  fi
  if [[ -z "${ANDROID_KEYSTORE_PASSWORD:-}" || -z "${ANDROID_KEY_ALIAS:-}" ]]; then
    echo "Set ANDROID_KEYSTORE_PASSWORD and ANDROID_KEY_ALIAS to sign a release APK." >&2
    exit 1
  fi
  store_file="$(cd "$(dirname "$ANDROID_KEYSTORE_PATH")" && pwd)/$(basename "$ANDROID_KEYSTORE_PATH")"
  {
    printf 'storeFile=%s\n' "$store_file"
    printf 'storePassword=%s\n' "$ANDROID_KEYSTORE_PASSWORD"
    printf 'keyAlias=%s\n' "$ANDROID_KEY_ALIAS"
    printf 'keyPassword=%s\n' "${ANDROID_KEY_PASSWORD:-$ANDROID_KEYSTORE_PASSWORD}"
  } >"$KEYSTORE_PROPS"
  chmod 600 "$KEYSTORE_PROPS"
  trap cleanup_keystore_props EXIT
  echo "Release signing enabled with keystore: $store_file"
elif [[ "$MODE" == "release" ]]; then
  echo "No ANDROID_KEYSTORE_PATH set: building an unsigned release artifact."
fi

MODE_LABEL="$MODE"
if [[ "$MODE" == "release" && "$DEBUG_SIGN" == 1 ]]; then
  MODE_LABEL="release-debugsigned"
fi
echo "Building Android ${MODE_LABEL} artifact for target(s): ${TARGETS[*]}"
# Avoid stale/appended APK outputs from previous incremental Gradle packaging.
rm -rf "$ROOT/apps/master/src-tauri/gen/android/app/build/outputs"
(
  cd "$ROOT/apps/master"
  pnpm tauri "${TAURI_ARGS[@]}"
)

OUT_ROOT="$ROOT/apps/master/src-tauri/gen/android/app/build/outputs"
DIST_DIR="$ROOT/dist/android"
mkdir -p "$DIST_DIR"
declare -a COPIED=()

copy_artifact() {
  local src="$1" suffix="$2"
  local filename="party-player-master_${VERSION}_${MODE_LABEL}_${suffix}.${src##*.}"
  cp "$src" "$DIST_DIR/$filename"
  COPIED+=("$filename")
}

while IFS= read -r -d '' apk; do
  if (( $(stat -c %Y "$apk") >= STAMP )); then
    # Derive a compact flavor/suffix from the APK filename.
    base="$(basename "$apk" .apk)"
    suffix="$(printf '%s' "$base" | sed -E 's/^app[-_]?//; s/[-_]?(debug|release)$//; s/[-_]?unsigned$//')"
    suffix="${suffix:-${TARGETS[0]}}"
    if (( ${#TARGETS[@]} == 1 )) && [[ "$suffix" == "universal" || -z "$suffix" ]]; then
      suffix="${TARGETS[0]}"
    fi
    copy_artifact "$apk" "$suffix"
  fi
done < <(find "$OUT_ROOT/apk" -type f -name '*.apk' -print0 2>/dev/null)

if ((BUILD_AAB)); then
  while IFS= read -r -d '' aab; do
    if (( $(stat -c %Y "$aab") >= STAMP )); then
      base="$(basename "$aab" .aab)"
      suffix="$(printf '%s' "$base" | sed -E 's/^app[-_]?//; s/[-_]?release$//')"
      suffix="${suffix:-${TARGETS[0]}}"
      if (( ${#TARGETS[@]} == 1 )) && [[ "$suffix" == "universal" || -z "$suffix" ]]; then
        suffix="${TARGETS[0]}"
      fi
      copy_artifact "$aab" "$suffix"
    fi
  done < <(find "$OUT_ROOT/bundle" -type f -name '*.aab' -print0 2>/dev/null)
fi

if ((${#COPIED[@]} == 0)); then
  echo "No Android artifacts were produced under $OUT_ROOT" >&2
  exit 1
fi

(
  cd "$DIST_DIR"
  shopt -s nullglob
  checksum_files=(*.apk *.aab)
  sha256sum "${checksum_files[@]}" >SHA256SUMS
)

# Prefer an AAPT2 binary that actually runs on this host architecture. Google's
# SDK build-tools AAPT2 is x86_64-only; on arm64 hosts AGP caches an arm64 build.
AAPT2=""
for candidate in \
  "$ANDROID_HOME/build-tools/37.0.0/aapt2" \
  "$ANDROID_HOME/build-tools/36.0.0/aapt2"; do
  if [[ -f "$candidate" ]] && "$candidate" version >/dev/null 2>&1; then
    AAPT2="$candidate"
    break
  fi
done
if [[ -z "$AAPT2" ]]; then
  while IFS= read -r candidate; do
    if [[ -n "$candidate" ]] && "$candidate" version >/dev/null 2>&1; then
      AAPT2="$candidate"
      break
    fi
  done < <(find "$GRADLE_USER_HOME/caches" -path '*transformed/aapt2-*linux_*' -name aapt2 -type f 2>/dev/null)
fi
APKSIGNER="$ANDROID_HOME/build-tools/37.0.0/apksigner"
if [[ ! -f "$APKSIGNER" ]]; then
  APKSIGNER="$ANDROID_HOME/build-tools/36.0.0/apksigner"
fi
for filename in "${COPIED[@]}"; do
  artifact="$DIST_DIR/$filename"
  echo
  echo "Artifact: $artifact ($(stat -c %s "$artifact") bytes)"
  sha256sum "$artifact"
  if [[ "$filename" == *.apk && -n "$AAPT2" ]]; then
    badging="$("$AAPT2" dump badging "$artifact")"
    printf '%s\n' "$badging" | grep -E '^(package:|minSdkVersion:|targetSdkVersion:|uses-permission:|native-code:|launchable-activity:)' || true
    if ! printf '%s\n' "$badging" | grep -Fq "versionCode:'${VERSION_CODE}'" \
      || ! printf '%s\n' "$badging" | grep -Fq "versionName:'${VERSION}'"; then
      echo "APK version mismatch in $filename: expected versionName='${VERSION}' versionCode='${VERSION_CODE}'" >&2
      exit 1
    fi
    if [[ "$MODE" == "debug" || "$DEBUG_SIGN" == 1 ]]; then
      if ! printf '%s\n' "$badging" | grep -q "minSdkVersion:'26'"; then
        echo "Unexpected minSdkVersion in $filename (expected 26)" >&2
        exit 1
      fi
    fi
    if [[ -f "$APKSIGNER" ]] && "$APKSIGNER" verify --verbose "$artifact" >/dev/null 2>&1; then
      echo "Signature: verified"
    elif [[ "$MODE" == "debug" || "$DEBUG_SIGN" == 1 ]]; then
      echo "APK signature verification failed for $filename" >&2
      exit 1
    else
      echo "Signature: unsigned (no release keystore configured)"
    fi
  fi
done

echo
echo "SHA256SUMS written to $DIST_DIR/SHA256SUMS"
