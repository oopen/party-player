# Implementation Plan: Release Update Checks and Signed Updates

**Branch**: `feature/009-release-updater` | **Date**: 2026-12-28 | **Spec**:
[spec.md](spec.md)

## Technical Context

- **Master shell/UI**: Tauri 2 + SvelteKit 3 in `apps/master`.
- **Rust backend**: `apps/master/src-tauri/src/update.rs`, `android_update.rs`, mobile
  plugin `UpdatePlugin.kt`.
- **Desktop updater**: `tauri-plugin-updater` with the public key in `tauri.conf.json`,
  static `latest.json` endpoint on GitHub Releases and `.sig` updater artifacts.
- **Android updater**: custom download + SHA-256 validation in Rust and a Kotlin plugin
  launching the system package installer through FileProvider.
- **Release pipeline**: `.github/workflows/release.yml`, release/updater manifest scripts
  and GitHub Actions secrets.

## Design

1. Add release discovery and semver comparison in `update.rs`; expose Tauri commands
   `check_for_update`, `install_self_update`, `download_and_install_android_update` and
   `open_update_url`.
2. Add frontend update state, daily cache, dismissible `UpdateBanner` and Settings →
   App updates card.
3. Enable Tauri updater signing artifacts on desktop builds and extend release staging to
   include `.sig` files.
4. Add `scripts/generate-updater-manifest.mjs` to create `latest.json` from the release
   manifest and signatures.
5. Add Android plugin, manifest permission, FileProvider integration and SHA-256 check
   against the release manifest.
6. Bump application/Android versions and align release signing secrets.

## Validation

- `just check-rust`, `just test-rust`, frontend check/build and Tauri debug build.
- Offline updater unit tests and ignored live GitHub release check.
- Signed desktop release validation via workflow dry-run/tag release.
- Local release-signed Android APK inspection (`versionCode`, permission, certificate).

## Risks

- `v0.1.0` Android APKs were debug-signed; one-time manual reinstall of release-signed
  `v0.1.1` is required.
- Losing updater/Android signing keys blocks future in-place updates; keys stay in a
  private external repository with backups and GitHub Actions secrets.
