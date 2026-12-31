# Feature Specification: Tag-Versioned Release Builds

**Status**: Complete (rehearsal validated)
**Date**: 2026-12-31

## Problem

Releases currently require a version-bump branch/PR through `develop` and `main`, and
the Release matrix builds on every successful `main` CI run before a tag merely
re-verifies and restages those artifacts. Tagging a release therefore costs several
CI runs and a full matrix build even when no code changed, and docs/spec merges also
trigger full CI.

## Requirements

- A pushed release tag `vMAJOR.MINOR.PATCH` is the source of truth for the release
  version; no manifest version-bump branch or commit is required before tagging.
- Release builds inject the tag version into Tauri config, Android
  `versionName`/`versionCode`, Rust runtime/update version, release manifest and SBOM.
- The Release workflow runs on tag pushes (and manual rehearsal dispatch), builds the
  complete Android/desktop/SBOM matrix with the version derived from the tag, verifies
  tag provenance (plain semver tag on `main` with successful `main` CI), then
  assembles, verifies and publishes from the same run's artifacts.
- No Release matrix runs after ordinary `main` merges or docs-only pushes.
- Non-release builds (local debug/release builds, manual rehearsal dispatch, PR CI)
  display the base version plus branch/commit where available, marked as development.
- Docs/spec-only branch pushes run the fast repository checks instead of the full CI
  matrix, falling back to full CI when the before-SHA cannot be compared.
- Version manifests remain consistent for development builds and `just check-versions`
  keeps validating them; `just release-bump` becomes an optional base-version update.
- Tag provenance must still refuse tags not on `main` or without successful `main` CI.

## Out of scope

- Publishing pre-release tags; tags remain plain `vMAJOR.MINOR.PATCH`.
- Changing signing material or artifact naming conventions.
