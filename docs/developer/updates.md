# Update system

Party Player checks GitHub Releases for newer versions and updates desktop and Android
installs through separate mechanisms. User-facing behavior is described in
[../users/updates.md](../users/updates.md).

## Release discovery

`apps/master/src-tauri/src/update.rs` reads:

- GitHub Releases API latest release metadata for `oOpen/party-player`;
- the release manifest `party-player-<tag>-release.json` published as a release asset.

It compares semantic versions, selects assets matching the current platform/architecture
and caches the automatic check at most once per day in local storage. `Settings → App
updates` exposes an on-demand check and last status. The dismissible `UpdateBanner`
shows version/actions and only allows opening/using trusted GitHub release URLs
(`is_allowed_release_url`).

The Master frontend calls Tauri commands:

- `check_for_update` — release metadata and candidate build;
- `install_self_update` — desktop signed updater installation;
- `download_and_install_android_update` — Android APK download/verify/install;
- `open_update_url` — open a validated release URL in the system browser.

## Desktop signed updater

- `tauri-plugin-updater` is initialized on desktop with the public key in
  `apps/master/src-tauri/tauri.conf.json` under `plugins.updater.pubkey`.
- The endpoint is
  `https://github.com/oOpen/party-player/releases/latest/download/latest.json`.
- `bundle.createUpdaterArtifacts` is enabled in Tauri configuration.
- The release workflow builds Linux AppImages and Windows NSIS installers with the
  updater signing private key injected from GitHub Actions secrets and stages the
  resulting `.sig` files.
- `scripts/generate-updater-manifest.mjs` builds `latest.json` from the release manifest
  and `.sig` files. Supported updater targets are `linux-x86_64`, `linux-aarch64`,
  `windows-x86_64` and `windows-aarch64`.
- Linux AppImage updates run in place; raw Linux binaries fall back to opening the
  release page. Windows uses the NSIS installer (`installMode: passive` in Tauri
  configuration) while the standalone `.exe` remains a manual download.

The updater verifies signatures using the embedded public key before installing. The
private key and password are never committed; they are supplied through
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.

## Android APK updater

Tauri's updater plugin does not support Android, so Android uses a custom path:

- `download_and_install_android_update` selects the matching ABI APK from the release
  manifest, downloads it into `cache/updates/`, verifies its SHA-256 against the manifest
  and verifies the app package identity.
- `android_update.rs` bridges to the Kotlin `UpdatePlugin.kt` plugin in the generated
  Android project. The plugin checks/requests the `REQUEST_INSTALL_PACKAGES` /
  unknown-sources permission and opens the system package installer through the app's
  FileProvider.
- Android always asks the user to confirm installation in the system dialog.
- In-place updates require every future APK to be signed with the same release keystore.
  Release builds inject `versionName`/`versionCode` from the pushed `vX.Y.Z` tag; the
  `versionCode` follows `major * 1_000_000 + minor * 1_000 + patch` (for example
  `0.1.1` -> `1001`). `just check-versions` still validates the base development
  manifests.

`v0.1.0` APKs were debug-signed; users must install a release-signed `v0.1.1` or newer
APK once (possibly after uninstalling the old debug build) before in-place updates work.

## Signing and release artifacts

Signing material is stored outside the repository and injected during release builds.
Relevant GitHub Actions secrets (names only):

- `TAURI_SIGNING_PRIVATE_KEY`
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`
- `ANDROID_KEYSTORE_BASE64`
- `ANDROID_KEYSTORE_PASSWORD`
- `ANDROID_KEY_ALIAS`
- `ANDROID_KEY_PASSWORD`

Never print, commit or copy these values. See [release-ci.md](release-ci.md) for the
full artifact matrix and local signing options.
