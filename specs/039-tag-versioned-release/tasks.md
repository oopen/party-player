# Tasks: Tag-Versioned Release Builds

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md) | **Status**: In progress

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
- [ ] T009 Validate a manual Release rehearsal dispatch and confirm release version injection/filename behavior; device validation can follow on the next real tag.
