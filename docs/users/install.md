# Installation

Party Player is distributed from
[GitHub Releases](https://github.com/oOpen/party-player/releases/latest). Download the
build that matches your device.

| Platform | Recommended download |
| --- | --- |
| Linux amd64 / arm64 | `.AppImage` for automatic self-updates, or the standalone binary |
| Windows x64 / arm64 | NSIS installer (`-setup.exe`) for self-updates, or the standalone `.exe` |
| Android | APK matching your device ABI (`arm64-v8a` on most modern phones) |

Apple builds are not part of the current release matrix.

## Linux

1. Download `party-player-master-linux-amd64-<release>.AppImage` or the `linux-arm64`
   version for ARM devices.
2. Make the AppImage executable:
   ```bash
   chmod +x party-player-master-linux-amd64-*.AppImage
   ```
3. Run it. The AppImage is the recommended choice because desktop self-updates apply to
   AppImage bundles.
4. If you prefer the standalone binary, download the file without `.AppImage`, mark it
   executable and run it. Self-update installs happen through the AppImage; raw binaries
   open the release page for a manual download.

On first launch of the AppImage or standalone binary, Party Player registers a per-user
desktop entry and icon set under `~/.local/share/applications` and
`~/.local/share/icons` so the application menu, dock and taskbar can associate the
running window with the Party Player icon. Some file managers still show a generic
executable icon for raw `.AppImage` files unless an AppImage integration tool or
thumbnailer (such as AppImageLauncher or Gear Lever) is installed; this does not affect
the running app icon.

On some distributions you may need FUSE (`libfuse2`/`libfuse2t64`) to run AppImages.
Party Player needs audio output and network access to search for music.

## Windows

1. Download `party-player-master-windows-x64-<release>-setup.exe` (or `windows-arm64`
   for ARM devices) and run the installer.
2. The NSIS installer is the recommended choice and supports signed self-updates.
3. The standalone `.exe` is also available for portable use; it updates by downloading
   the release manually.

Windows SmartScreen may ask for confirmation because the installer is not code-signed
with a paid Windows publisher certificate. Verify that the file comes from the official
GitHub release and check its SHA-256 checksum if needed.

## Android

Choose the APK matching your device architecture:

- `arm64` (`arm64-v8a`): most recent phones
- `armv7` (`armeabi-v7a`): older 32-bit ARM devices
- `x86_64` / `x86`: emulators and Intel/AMD devices

Installation steps:

1. Download the APK from the official release.
2. Open it on the device and allow **Install unknown apps** for your browser or file
   manager when Android asks.
3. Confirm the system installation dialog.

Android release builds are signed with the Party Player release key. Earlier `v0.1.0`
APKs were debug-signed, so if you installed one of those you may need to uninstall it
once before installing a release-signed version. After that, in-app updates preserve your
data and install over the existing app.

## Verify a download

Every release publishes:

- `SHA256SUMS-<release>` — checksums for all assets
- `party-player-<release>-release.json` — machine-readable build metadata
- `latest.json` and `.sig` files — signed updater metadata
- `sbom-<release>.cdx.json` — CycloneDX software bill of materials

You can verify an archive or binary with `sha256sum` on Linux or
`Get-FileHash -Algorithm SHA256` in PowerShell.

## First launch

When the Master app opens for the first time, it starts with no active party. Use
**Share → Start party** to open guest access, then follow the
[Host Guide](host-guide.md). On Android, allow notification permissions if prompted so
background playback and the media notification remain active.

## Uninstall

- **Linux:** close the app and delete the AppImage or binary.
- **Windows:** uninstall Party Player from Settings → Apps.
- **Android:** uninstall Party Player from the app info screen.

Local application data (settings, history, cache and analysis) lives in the user's app
data directory and can be removed manually after uninstalling.
