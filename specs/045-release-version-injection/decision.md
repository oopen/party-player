# Decision Note: Apply the Tag Version to Tauri Bundles and Verify Signatures

**Date**: 2027-01-01
**Status**: Validated locally (check-all + test-all green); release validation pending v0.2.6

## Context

Spec 039 made a pushed `vMAJOR.MINOR.PATCH` tag the release version source and injected the
tag version through `TAURI_CONFIG` plus `PARTY_PLAYER_VERSION` during desktop and Android
builds. On v0.2.4 and v0.2.5 the Tauri CLI 2.13.1 printed the intended version from the
build script but still bundled/signed desktop artifacts with the base manifest version
`0.2.3` (`Party Player_0.2.3_*.AppImage` and `version:0.2.3` in the updater signature).
`latest.json` announced version `0.2.5`, so the Tauri desktop updater rejected the update
with "The update was signed for version 0.2.3 but the update endpoint announced version
0.2.5". Android Gradle uses the same merged config path for `versionName`/`versionCode`
and is exposed to the same regression.

`verify-release.mjs` only checked that `latest.json` had non-empty signatures and URLs, so
the mismatched bundle version passed release assembly and was published.

## Decision

- Pass the tag-derived Tauri config explicitly to the CLI with `--config <json>` in
  `scripts/release-build-desktop.sh` and `scripts/build-android-apk.sh`; keep
  `TAURI_CONFIG` exported for nested tooling but do not rely on the environment variable
  alone for CLI bundling/version injection.
- Extend `scripts/verify-release.mjs` to decode every updater `.sig` and `latest.json`
  platform signature, read the minisign trusted-comment `version:` field, and reject
  release assets whose version does not match the release tag. Also verify
  `latest.json.version`.
- Make `scripts/build-android-apk.sh` assert the built APK's `versionName` and
  `versionCode` from `aapt2 dump badging` match the resolved tag version before copying
  it into `dist/android`.
- Add regression tests asserting both build scripts pass `--config` and that
  `verify-release` accepts matching signatures and rejects mismatched versions.
- Update release CI documentation and the Spec Kit index. The broken v0.2.4/v0.2.5
  desktop updater signatures cannot be repaired in place without rewriting release assets;
  ship the fix in the next patch release (`v0.2.6`).

## Validation

- `node --test scripts/release-version.test.mjs scripts/ci-workflow.test.mjs`
- Bounded sequential `just check-all`, `just test-all`, `just check-docs`
- Release v0.2.6 workflow verifies matching bundle/signature version and publishes working
  desktop updates.
