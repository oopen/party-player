#!/usr/bin/env bash
# Prepare and export the local Android build environment for Party Player.
#
# Everything downloaded here is cached under ~/.cache/party-player (or
# PARTY_TOOLCHAIN_CACHE) and the Android SDK lives under ANDROID_HOME.
# No root privileges, global SDK changes, or package installation are required.
#
# Usage:
#   source scripts/android-env.sh
#   scripts/android-env.sh

set -euo pipefail

_party_android_env() {
  local root_dir
  root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

  local cache_dir="${PARTY_TOOLCHAIN_CACHE:-$HOME/.cache/party-player}"
  local downloads_dir="$cache_dir/downloads"
  local toolchains_dir="$cache_dir/toolchains"
  local sdk_dir="${ANDROID_HOME:-$HOME/Android/Sdk}"
  local cmdline_zip="commandlinetools-linux-13114758_latest.zip"
  local cmdline_sha="7ec965280a073311c339e571cd5de778b9975026cfcbe79f2b1cdcb1e15317ee"
  local jdk_release="21.0.13.1+2"

  export ANDROID_HOME="$sdk_dir"
  export ANDROID_SDK_ROOT="$sdk_dir"

  # --- Local JDK 21 LTS cache (host may ship a newer, incompatible JDK) -----
  local machine jdk_arch jdk_sha jdk_url
  machine="$(uname -m)"
  case "$machine" in
    aarch64 | arm64)
      jdk_arch="aarch64"
      jdk_sha="8c72816a6b308842d5ed1f13e5826b69c567da4784f7238d7e800efa71fe54b1"
      ;;
    x86_64 | amd64)
      jdk_arch="x64"
      jdk_sha="bb8a93f9ae6e7a693b2b721e85dbeff26ae1a77447985a8d7afcdd9c7cf6222e"
      ;;
    *)
      echo "Unsupported host architecture for cached JDK 21: $machine" >&2
      return 1
      ;;
  esac
  jdk_url="https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_${jdk_arch}_linux_hotspot_21.0.13.1_2.tar.gz"
  local jdk_dir="$toolchains_dir/jdk-$jdk_release"
  local jdk_archive="$downloads_dir/jdk21-$jdk_arch.tar.gz"
  local java_is_21=false
  if [[ -n "${JAVA_HOME:-}" && -x "$JAVA_HOME/bin/java" ]] \
    && "$JAVA_HOME/bin/java" -version 2>&1 | head -1 | grep -Eq '"21\.'; then
    java_is_21=true
  fi
  mkdir -p "$downloads_dir" "$toolchains_dir"
  if [[ "$java_is_21" == true ]]; then
    export PATH="$JAVA_HOME/bin:$PATH"
  else
    if [[ ! -x "$jdk_dir/bin/java" ]]; then
      if [[ ! -f "$jdk_archive" ]]; then
        echo "Downloading Temurin JDK $jdk_release ($jdk_arch)..."
        curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$jdk_archive" "$jdk_url"
      fi
      echo "${jdk_sha}  ${jdk_archive}" | sha256sum -c - >/dev/null
      tar -xzf "$jdk_archive" -C "$toolchains_dir"
    fi
    export JAVA_HOME="$jdk_dir"
    export PATH="$JAVA_HOME/bin:$PATH"
  fi

  # --- Android command-line tools (Java-based 19.0; newer 24.0 is x86-64 only)
  if [[ ! -x "$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" ]]; then
    local cmdline_archive="$downloads_dir/$cmdline_zip"
    if [[ ! -f "$cmdline_archive" ]]; then
      echo "Downloading Android command-line tools..."
      curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$cmdline_archive" \
        "https://dl.google.com/android/repository/$cmdline_zip"
    fi
    echo "${cmdline_sha}  ${cmdline_archive}" | sha256sum -c - >/dev/null
    local tmp_dir
    tmp_dir="$(mktemp -d)"
    unzip -q "$cmdline_archive" -d "$tmp_dir"
    mkdir -p "$ANDROID_HOME/cmdline-tools"
    rm -rf "$ANDROID_HOME/cmdline-tools/latest"
    mv "$tmp_dir/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"
    rm -rf "$tmp_dir"
  fi
  export PATH="$ANDROID_HOME/cmdline-tools/latest/bin:$PATH"

  # --- Android SDK packages required by the generated Tauri project ----------
  local sdk_missing=()
  if [[ ! -x "$ANDROID_HOME/platform-tools/adb" ]]; then
    sdk_missing+=("platform-tools")
  fi
  if [[ ! -f "$ANDROID_HOME/platforms/android-37.0/android.jar" ]]; then
    sdk_missing+=("platforms;android-37.0")
  fi
  if [[ ! -f "$ANDROID_HOME/platforms/android-36/android.jar" ]]; then
    sdk_missing+=("platforms;android-36")
  fi
  if [[ ! -f "$ANDROID_HOME/build-tools/36.0.0/apksigner" ]]; then
    sdk_missing+=("build-tools;36.0.0")
  fi
  if [[ ! -f "$ANDROID_HOME/build-tools/37.0.0/apksigner" ]]; then
    sdk_missing+=("build-tools;37.0.0")
  fi
  if ((${#sdk_missing[@]} > 0)); then
    echo "Installing Android SDK packages: ${sdk_missing[*]}"
    local sdk_log="$cache_dir/sdk-install.log"
    mkdir -p "$cache_dir"
    if ! (set +o pipefail; yes | sdkmanager --sdk_root="$ANDROID_HOME" --licenses >/dev/null 2>&1 || true); then
      true
    fi
    if ! (set +o pipefail; yes | sdkmanager --sdk_root="$ANDROID_HOME" "${sdk_missing[@]}") >"$sdk_log" 2>&1; then
      tail -40 "$sdk_log" >&2
      echo "Android SDK installation failed (see $sdk_log)" >&2
      return 1
    fi
  fi
  export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/build-tools/37.0.0:$PATH"

  # --- NDK: keep using the owner-provided NDK r31-beta1 when present --------
  if [[ -z "${NDK_HOME:-}" ]]; then
    local candidate
    for candidate in \
      "$ANDROID_HOME/ndk/android-ndk-r31-beta1-linux-arm64/android-ndk-r31-beta1" \
      "$ANDROID_HOME/ndk/"*/android-ndk-r31-beta1 \
      "$ANDROID_HOME/ndk/android-ndk-r31-beta1" \
      "$ANDROID_HOME/ndk/"*/source.properties; do
      if [[ -f "$candidate/source.properties" ]]; then
        NDK_HOME="$candidate"
        break
      fi
      if [[ "$candidate" == *.properties && -f "$candidate" ]]; then
        NDK_HOME="$(dirname "$candidate")"
        break
      fi
    done
    if [[ -z "${NDK_HOME:-}" ]]; then
      for candidate in "$ANDROID_HOME/ndk/"*/; do
        if [[ -f "${candidate}source.properties" ]]; then
          NDK_HOME="${candidate%/}"
          break
        fi
      done
    fi
  fi
  if [[ -z "${NDK_HOME:-}" || ! -f "$NDK_HOME/source.properties" ]]; then
    # Local hosts may bring their own NDK (r31-beta1); clean CI runners bootstrap
    # the stable AGP-compatible NDK once through sdkmanager and cache it.
    local ndk_version="${PARTY_ANDROID_NDK_VERSION:-28.2.13676358}"
    echo "Android NDK not found; installing pinned ndk;$ndk_version ..."
    local sdk_log="$cache_dir/ndk-install.log"
    if ! (set +o pipefail; yes | sdkmanager --sdk_root="$ANDROID_HOME" "ndk;$ndk_version") >"$sdk_log" 2>&1; then
      tail -40 "$sdk_log" >&2
      echo "Android NDK installation failed (see $sdk_log)" >&2
      return 1
    fi
    local candidate="$ANDROID_HOME/ndk/$ndk_version"
    if [[ -f "$candidate/source.properties" ]]; then
      NDK_HOME="$candidate"
    else
      for candidate in "$ANDROID_HOME/ndk/"*/; do
        if [[ -f "${candidate}source.properties" ]]; then
          NDK_HOME="${candidate%/}"
          break
        fi
      done
    fi
  fi
  if [[ -z "${NDK_HOME:-}" || ! -f "$NDK_HOME/source.properties" ]]; then
    echo "Android NDK not found after bootstrap. Set NDK_HOME explicitly." >&2
    return 1
  fi
  export NDK_HOME
  export ANDROID_NDK_HOME="$NDK_HOME"
  # cpal uses AAudio (API 26+); keep the Rust/NDK link API level aligned with minSdk.
  export ANDROID_NATIVE_API_LEVEL=26

  # Tauri's Android tooling (cargo-mobile2) looks for the host tag `linux-x86_64`
  # even on arm64 hosts. The NDK r31-beta1 arm64 package ships `linux-arm64`;
  # add a local compatibility symlink when needed so its arm64 clang is used.
  local ndk_prebuilt_dir="$NDK_HOME/toolchains/llvm/prebuilt"
  if [[ ! -e "$ndk_prebuilt_dir/linux-x86_64" && -d "$ndk_prebuilt_dir/linux-arm64" ]]; then
    ln -s linux-arm64 "$ndk_prebuilt_dir/linux-x86_64"
  fi

  # --- Persistent Gradle cache ----------------------------------------------
  export GRADLE_USER_HOME="${GRADLE_USER_HOME:-$cache_dir/gradle}"
  mkdir -p "$GRADLE_USER_HOME"

  # Make the repo helper location available to callers if useful.
  export PARTY_REPO_ROOT="$root_dir"
}

_party_android_env

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  echo "JAVA_HOME=$JAVA_HOME"
  echo "ANDROID_HOME=$ANDROID_HOME"
  echo "NDK_HOME=$NDK_HOME"
  echo "GRADLE_USER_HOME=$GRADLE_USER_HOME"
fi
