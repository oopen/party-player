# Updates

Party Player checks GitHub Releases for a newer version automatically at most once a
day and when you select **Check for updates** in **Settings → App updates**. The app
also shows a dismissible update banner when a new version is available.

## Desktop updates

Desktop updates use Tauri's signed updater and the published `latest.json` manifest.

- **Linux AppImage:** the update downloads and replaces the AppImage in place. Restart
  the app to use the new version.
- **Windows NSIS installer:** the update downloads the signed setup and launches the
  installer. Windows may keep the standalone raw `.exe` as a manual download.
- **Standalone binaries and unsupported bundles:** the app opens the GitHub release
  page so you can download the matching build manually.

The app verifies the updater signature before installing. If automatic installation is
unavailable, use **Open release page** in the update banner or Settings and install the
latest artifact manually.

## Android updates

Android does not use the desktop updater plugin. Instead:

1. The app downloads the APK matching your device ABI.
2. It verifies the APK's SHA-256 against the published release manifest.
3. Android asks for permission to install unknown apps if needed.
4. The system package installer opens and asks you to confirm the update.

Android always requires explicit confirmation. Updates install over the existing app
only when both APKs are signed with the same release key. If you installed an early
`v0.1.0` APK from before the release-signing setup, uninstall it once and install the
latest release-signed APK; future in-app updates then work in place.

## Manual updates and verification

Download the latest build from
[GitHub Releases](https://github.com/oOpen/party-player/releases/latest). Each release
includes:

- platform binaries/AppImages/installers and Android APKs;
- `.sig` updater signatures;
- `latest.json` for desktop auto-update;
- `party-player-<release>-release.json` and `SHA256SUMS-<release>`;
- `sbom-<release>.cdx.json`.

You can check a file's SHA-256 with `sha256sum` on Linux or `Get-FileHash -Algorithm
SHA256` on Windows.

## Troubleshooting

- **No update offered:** confirm you are on a tagged release newer than your installed
  version and that the device has network access. Use **Check for updates** to retry.
- **Android says an app with the same package is installed with a different signature:**
  uninstall the old debug-signed copy once, then install the release-signed APK.
- **Windows installer does not start:** check that installation is allowed by your
  organization or SmartScreen policy, or download the raw `.exe`.
- **Linux AppImage cannot run after update:** ensure FUSE is installed or run the
  standalone binary downloaded from the release page.
