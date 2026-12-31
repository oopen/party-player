# Implementation Plan: Tag-Versioned Release Builds

**Spec**: [spec.md](spec.md) | **Status**: Implemented

## Changes

1. **Build version resolver** (`scripts/release-version.mjs`)
   - Resolve `vX.Y.Z` from `GITHUB_REF_TYPE=tag`/`GITHUB_REF_NAME` (or explicit
     `PARTY_RELEASE_TAG`), validating strict semantic tags and computing
     `versionCode = major * 1_000_000 + minor * 1_000 + patch`.
   - Fall back to `package.json` base version for development builds and expose
     `version`, `version-code`, `release`, `display`, `tauri-config` and `json` CLI modes.
2. **Build injection**
   - Inject `PARTY_PLAYER_VERSION` and `PARTY_PLAYER_RELEASE_BUILD` in Android and desktop
     release scripts; set `TAURI_CONFIG` with `{"version":"x.y.z"}` merged with the
     prebuilt-web guard.
   - Android APK filenames use the resolved build version.
   - SBOM generator uses `PARTY_PLAYER_VERSION` when present.
3. **Runtime/display**
   - `build.rs` reads `PARTY_PLAYER_VERSION`, embeds branch/commit for non-release builds
     and omits them on tag releases; `get_app_info` and updater code use the compile-time
     app version.
   - Settings shows `-dev` plus branch/commit badge for development builds.
4. **Release workflow**
   - Trigger on tag push only (plus non-tag `workflow_dispatch` rehearsal); remove
     `workflow_run` release matrix.
   - `verify-source` validates plain `vX.Y.Z`, `main` ancestry and successful `main` CI.
   - Frontend/desktop/Android/SBOM jobs build with tag-derived version; publish job
     assembles/verifies/publishes from the same run. Remove main-matrix restage path.
5. **CI docs-only push classification**
   - Classify push events against `github.event.before`; docs/spec-only changes run fast
     repository checks and skip heavy jobs, falling back to full CI when the diff cannot
     be computed.
6. **Docs, specs and tests**
   - Update `docs/developer/release-ci.md`, `docs/developer/updates.md`,
     `docs/developer/spec-kit.md`, and `specs/039-tag-versioned-release/`.
   - Unit tests for version resolution, tag validation, Tauri config injection, workflow
     shape and build-script injection.
