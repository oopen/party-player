# Tasks: Tag-Versioned Release Builds

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md) | **Status**: Complete (rehearsal validated)

## Implementation
- [x] T001 Add `scripts/release-version.mjs` with strict `vX.Y.Z` tag parsing, dev fallback, versionCode and Tauri config helpers.
- [x] T002 Inject resolved version into desktop/Android build scripts, Android artifact filenames, SBOM generator and Tauri config override.
- [x] T003 Inject runtime version and dev branch/commit metadata through `build.rs`, `get_app_info` and updater version checks; display dev branch/commit in Settings.
- [x] T004 Rework Release workflow to trigger on tags/rehearsal dispatch, verify tag provenance, build the matrix with tag version and publish from the same run.
- [x] T005 Classify docs/spec-only push events in CI to skip heavy jobs while preserving required check outcomes.
- [x] T006 Update release/version documentation, spec index and `justfile` recipes; remove obsolete restage workflow path.
- [x] T007 Add unit/static tests for tag resolution, build injection, Tauri config and workflow shape.

## Validation
- [x] T008 Run bounded sequential `just check-all`, `just test-all` and `just check-docs`; verify `just check-workflows`.
- [x] T009 Validate a manual Release rehearsal dispatch and confirm release version injection/filename behavior; device validation can follow on the next real tag.

Validation notes (2026-12-31):
- Local bounded `just check-all`, `just test-all`, `just check-docs` and
  `just check-workflows` passed.
- PR #43 CI passed. Release rehearsal `53047065332` on branch
  `feature/039-tag-versioned-release` (`b75a817`) built all matrix artifacts with
  suffix `gb75a817`; rehearsal APK reported `versionName=0.2.3`,
  `versionCode=2003`, SBOM recorded `0.2.3`, and the embedded dev metadata contained
  `feature/039-tag-versioned-release` and `b75a817`.
- Promotion to `main` (`dadcde3`) ran CI only and produced zero Release matrix runs
  for that SHA. A real `vX.Y.Z` tag remains to be exercised on the next release; the
  tag-version resolution and injection path is covered by
  `scripts/release-version.test.mjs`.
