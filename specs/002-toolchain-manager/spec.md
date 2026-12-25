# Feature Specification: Managed Media Toolchain

**Feature Branch**: `feature/002-toolchain-manager`

**Created**: 2026-12-25

**Status**: Draft

**Input**: Managed media toolchain: verified downloads, versioned installs, smoke tests, activation, update freeze and rollback for yt-dlp, Deno and FFmpeg

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Verified, atomic install of a tool (Priority: P1)

The host app downloads a pinned artifact for the current platform from an app-owned manifest,
verifies its SHA-256 before doing anything with it, extracts the declared binary(ies), runs a
smoke test, and atomically activates the new version while keeping the previous known-good
version for rollback.

**Why this priority**: yt-dlp, Deno and FFmpeg are required before any music can be resolved or
played; unverified downloads would be a critical supply-chain flaw.

**Independent Test**: `cargo test -p party-toolchain` with fake fetcher/smoke tester proves the
install state machine, tamper rejection, failed-smoke rejection, rollback and update freeze.

**Acceptance Scenarios**:

1. **Given** a valid manifest entry matching the current target, **When** the host installs it,
   **Then** the artifact is downloaded to staging, its SHA-256 matches the pinned value, the
   declared binaries are installed with executable permissions, smoke tests pass, and state.json
   records the new active version.
2. **Given** an artifact whose bytes do not match the pinned SHA-256, **When** installed,
   **Then** the install fails with `ChecksumMismatch`, staging is cleaned up, and active/previous
   state is unchanged.
3. **Given** a binary whose smoke test fails, **When** installed, **Then** activation is refused,
   the previous active version stays active, and no stale state is written.

### User Story 2 - Update freeze during a party and rollback (Priority: P1)

The app freezes updates for the duration of a party. When unfrozen, installing a new version
moves the prior active version to `previous`; rollback switches back to it atomically.

**Independent Test**: Tests toggle `set_updates_frozen(true)`, verify install is refused with
`UpdatesFrozen`; install two versions, call rollback, verify active/previous swap and binary
resolution.

**Acceptance Scenarios**:

1. **Given** updates are frozen, **When** any install is requested, **Then** it fails before
   downloading anything.
2. **Given** v1 active and v2 installed, **When** rollback is requested, **Then** v1 becomes
   active again, v2 becomes previous, and `resolve_binary` returns the v1 path.

### User Story 3 - Run the real M0 extraction spike (Priority: P2)

A developer can install the pinned yt-dlp nightly binary for Linux aarch64 from the official
release, verify the official SHA-256, run `--version`, and use it to collect G1 extraction
evidence.

**Independent Test**: `party-toolchain --root <dir> --manifest manifests/dev-linux-aarch64.json install yt-dlp`
followed by `party-toolchain run yt-dlp --version`.

**Acceptance Scenarios**:

1. **Given** network access and the dev manifest, **When** `install yt-dlp` runs, **Then** the
   official nightly artifact is downloaded, checksum-verified, smoke-tested and reported active.
2. **Given** a valid installation, **When** `run yt-dlp --version` runs, **Then** the managed
   binary executes and prints its version.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: `party-toolchain` MUST define a pinned manifest schema (`ToolchainManifest`,
  `ComponentManifest`, `ArtifactManifest`, `BinarySpec`, `ArchiveKind`, `Channel`) loadable
  from JSON with validation (semver-like version non-empty, 64-hex SHA-256, https URLs,
  non-empty binaries, unique component ids).
- **FR-002**: The manager MUST select the artifact matching the current target triple mapped
  from OS/arch (`linux/x86_64`, `linux/aarch64`, `macos/x86_64`, `macos/aarch64`,
  `windows/x86_64`, `windows/aarch64`); missing target MUST be `NoArtifactForTarget`.
- **FR-003**: Every downloaded artifact MUST be verified against the pinned SHA-256 before
  extraction or execution; mismatches MUST be rejected and cleaned.
- **FR-004**: Downloads and smoke tests MUST be abstracted behind `Fetcher` and `SmokeTester`
  traits; production implementations use `ureq` (HTTPS) and process execution with args.
- **FR-005**: Installations MUST be staged under `<root>/staging`, activated into
  `<root>/components/<component>/<version>/<target>/`, and only become active via an atomic
  state.json write (temp file + rename). No running-file overwrite is performed.
- **FR-006**: Installing a different version MUST move the prior active version to `previous`;
  `rollback` MUST swap active and previous atomically; rollback without previous MUST error
  `NoPreviousVersion`.
- **FR-007**: `set_updates_frozen(true)` MUST cause `install` to return `UpdatesFrozen` before
  any network access; the freeze flag MUST persist in state.json.
- **FR-008**: Archive kinds MUST support `raw` (single executable download), `zip` and `tar_xz`;
  archive extraction MUST reject path traversal and locate binaries by declared relative paths.
- **FR-009**: No `unwrap`/`expect`/panic in library code paths for untrusted manifest, path or
  network input.
- **FR-010**: A CLI binary `party-toolchain` MUST expose `install <component>`, `status`,
  `rollback <component>`, `run <component> <binary> [args...]` and `set-frozen <true|false>`
  with `--root` and `--manifest` options.

### Key Entities

- **Manifest / Component / Artifact / BinarySpec**: pinned, app-owned description of a tool.
- **ToolchainState / ComponentState / InstalledRef**: active and previous versioned installs.
- **ToolchainManager**: orchestrates fetch, verify, extract, smoke-test, activate, rollback.

## Success Criteria *(mandatory)*

- **SC-001**: At least 12 tests cover manifest validation, target selection, raw/zip installs,
  checksum mismatch, smoke failure, freeze, rollback, state persistence and path traversal.
- **SC-002**: A tampered artifact never reaches extraction, smoke execution or state.json.
- **SC-003**: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace` pass.
- **SC-004**: Real spike evidence for yt-dlp nightly install/version is recorded in
  `docs/m0-gates.md` (G1 partial / G5 partial), with pending gates still marked pending.
