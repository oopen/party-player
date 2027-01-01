# Decision Note: Fix the Android APK Version Badging Gate

**Date**: 2027-01-01
**Status**: Validated locally (check-all + test-all green); release validation pending

## Context

The v0.2.6 release build produced all four Android APKs with the correct tag-derived
`versionName='0.2.6'` and `versionCode='2006'`, but every Android job failed in the new
`aapt2 dump badging` assertion from spec 045. Two bugs made the check reject valid APKs:
`aapt2` prints `versionCode='2006' versionName='0.2.6'` with `=` while the assertion
searched for `versionCode:'...'`/`versionName:'...'` with `:`, and the script runs under
`set -o pipefail` where `printf ... | grep -q` can fail via SIGPIPE when `grep -q`
exits early.

## Decision

- Match `aapt2`'s actual `versionCode='...'` and `versionName='...'` syntax with
  `grep -Fq ... <<<"$badging"` (here-string, no pipeline) in
  `scripts/build-android-apk.sh`, and use the same form for the debug `minSdkVersion`
  check.
- Extend `scripts/release-version.test.mjs` to assert the corrected `=` patterns and
  here-string form are used and that the badging checks do not pipe into `grep -q`.
- Update the release CI documentation to state that the APK badging check runs before
  staging.

## Validation

- `node --test scripts/release-version.test.mjs scripts/ci-workflow.test.mjs`
- Bounded sequential `just check-all`, `just test-all`, `just check-docs`
- A subsequent tagged release workflow must pass all Android jobs and publish assets.
