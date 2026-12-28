#!/usr/bin/env bash
# Regenerate all platform icons (desktop, Windows/macOS/Linux, Android adaptive)
# from the SVG sources in apps/master/src-tauri, then sync Android resources into
# the generated Tauri Android project.
#
# Usage: scripts/generate-app-icons.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP="$ROOT/apps/master"
TAURI_DIR="$APP/src-tauri"
ICONS_DIR="$TAURI_DIR/icons"
ANDROID_SRC="$ICONS_DIR/android"
ANDROID_DEST="$TAURI_DIR/gen/android/app/src/main/res"

if [[ ! -d "$APP/node_modules" || ! -d "$ROOT/node_modules" ]]; then
  pnpm --dir "$ROOT" install --frozen-lockfile
fi

rm -rf "$ANDROID_SRC"
pnpm --dir "$APP" tauri icon "$TAURI_DIR/app-icon.json" -o "$ICONS_DIR"

# Provide standard non-retina and large hicolor sizes for desktop bundles/AppImage.
cp "$ICONS_DIR/128x128@2x.png" "$ICONS_DIR/256x256.png"
cp "$ICONS_DIR/icon.png" "$ICONS_DIR/512x512.png"

# Tauri 2.13 writes Android resources directly into the generated project when it exists;
# older/sandboxed layouts may emit them under icons/android instead. Support both.
if [[ -d "$ANDROID_DEST" ]]; then
  if [[ -d "$ANDROID_SRC" ]]; then
    for density in mdpi hdpi xhdpi xxhdpi xxxhdpi; do
      mkdir -p "$ANDROID_DEST/mipmap-$density"
      cp "$ANDROID_SRC/mipmap-$density"/ic_launcher*.png "$ANDROID_DEST/mipmap-$density/"
    done
    mkdir -p "$ANDROID_DEST/mipmap-anydpi-v26"
    cp "$ANDROID_SRC/mipmap-anydpi-v26/ic_launcher.xml" "$ANDROID_DEST/mipmap-anydpi-v26/ic_launcher.xml"
  else
    # Keep a reference copy of the generated Android resources in the icons directory.
    for density in mdpi hdpi xhdpi xxhdpi xxxhdpi; do
      mkdir -p "$ANDROID_SRC/mipmap-$density"
      cp "$ANDROID_DEST/mipmap-$density"/ic_launcher*.png "$ANDROID_SRC/mipmap-$density/"
    done
    mkdir -p "$ANDROID_SRC/mipmap-anydpi-v26"
    cp "$ANDROID_DEST/mipmap-anydpi-v26/ic_launcher.xml" "$ANDROID_SRC/mipmap-anydpi-v26/ic_launcher.xml"
  fi
  if [[ ! -f "$ANDROID_DEST/mipmap-anydpi-v26/ic_launcher.xml" ]]; then
    echo "Android adaptive icon XML was not generated" >&2
    exit 1
  fi
  cp "$ANDROID_DEST/mipmap-anydpi-v26/ic_launcher.xml" "$ANDROID_DEST/mipmap-anydpi-v26/ic_launcher_round.xml"
  # Remove the unused default Tauri launcher vectors so only the app icon remains.
  rm -f "$ANDROID_DEST/drawable/ic_launcher_background.xml" \
    "$ANDROID_DEST/drawable-v24/ic_launcher_foreground.xml"
fi

echo "Icons regenerated in $ICONS_DIR"
if [[ -d "$ANDROID_DEST" ]]; then
  echo "Android resources synced in $ANDROID_DEST"
fi
