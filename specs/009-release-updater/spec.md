# Feature Specification: Release Update Checks, Signed Desktop Updates and Android APK Updates

**Feature Branch**: `feature/009-release-updater`

**Created**: 2026-12-28

**Status**: Implemented

**Input**: Publish signed v0.1.1 release artifacts and let installed Master apps discover,
verify and install updates on desktop and Android.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Discover available updates (Priority: P1)

A user with an installed Master app can check GitHub Releases automatically (at most once
per day) or on demand from Settings → App updates, see the new version in a dismissible
banner and open trusted release pages.

**Why this priority**: Update discovery is shared by desktop and Android and makes new
releases reachable without manual release-page monitoring.

### User Story 2 - Self-update desktop builds (Priority: P1)

A Linux AppImage user or Windows NSIS user can install a newer signed release from the
app. The updater verifies the signed `latest.json` manifest and artifact signature before
installing; unsupported raw binaries fall back to the release download page.

**Why this priority**: Desktop users need a secure in-place update path that preserves
settings and data.

### User Story 3 - Update Android safely (Priority: P1)

An Android user can download the matching ABI APK inside the app, have its SHA-256
verified against the release manifest, grant the unknown-sources permission when asked
and confirm installation in Android's system installer.

**Why this priority**: Tauri's desktop updater does not cover Android; in-app APK
updates must be integrity-checked and always user-confirmed.

## Requirements

- **FR-001 Release discovery**: read the latest GitHub release and release manifest,
  compare semantic versions, cache automatic checks for one day and expose a manual check
  in Settings → App updates.
- **FR-002 Safe URL handling**: only open GitHub release URLs for `oOpen/party-player`.
- **FR-003 Desktop signing**: build AppImage and NSIS artifacts with updater signatures;
  publish `latest.json` with signatures for Linux and Windows targets.
- **FR-004 Desktop installation**: use `tauri-plugin-updater` on desktop and fall back to
  opening the release page for non-updatable artifacts.
- **FR-005 Android download/verify**: select the matching ABI APK, download to app cache,
  verify SHA-256 against the release manifest and launch the package installer through a
  Tauri mobile plugin.
- **FR-006 Android confirmation/permission**: require `REQUEST_INSTALL_PACKAGES`,
  route permission requests to settings and always require system installer confirmation.
- **FR-007 Signing/secrets**: inject updater and Android keystore secrets only from
  GitHub Actions secrets; never commit signing material.
- **FR-008 Version alignment**: bump `0.1.1` across Rust, JavaScript, Tauri and Android
  manifests; Android versionCode `1001`.
- **FR-009 Release artifacts**: publish signed updater artifacts, release manifest,
  checksums and SBOM with the release matrix.

## Success Criteria

- Offline updater tests cover semantic version comparison, asset selection and
  serialization; ignored live release check passes against GitHub.
- Desktop release builds produce `.sig` files and `latest.json` with four platforms.
- Android release APK carries `versionCode=1001`, `versionName=0.1.1`, the installer
  permission and the compiled update plugin; release-signed APK verifies against the
  documented certificate.
- A dismissible update banner and Settings card work on desktop and mobile viewports
  without page errors or horizontal overflow.

## Out of Scope

- Apple builds and update channels.
- Android silent/unattended installation (Android always requires user confirmation).
- Background auto-install without user action.
