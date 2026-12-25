# Implementation Plan: Managed Media Toolchain

**Branch**: `feature/002-toolchain-manager` | **Date**: 2026-12-25 | **Spec**: [spec.md](./spec.md)

## Summary

Add `crates/party-toolchain`: a generic, testable manager for pinned media-tool artifacts
(yt-dlp, Deno, FFmpeg), with checksum verification, safe archive extraction, process smoke
tests, versioned installs, atomic state and rollback, plus a CLI used to run M0 spike G1.
A dev manifest for Linux aarch64 pins yt-dlp nightly and Deno from official releases.

## Technical Context

**Language/Version**: Rust 1.100.1, edition 2024.

**New dependencies**: `sha2` 0.11.3, `hex` 0.4.3, `ureq` 3.6.0 (blocking HTTPS client, rustls),
`zip` 9.10.1, `tar` 0.4.47, `xz2` 0.1.7, `tempfile` (dev + runtime staging). Existing: serde,
serde_json, thiserror.

**Storage**: per-user toolchain root (CLI `--root`, app data dir later). Layout:

```text
<root>/
├── state.json
├── components/<component>/<version>/<target>/bin/<binary>
├── staging/            (temporary, cleaned on success/failure)
└── downloads/          (temporary artifact, cleaned)
```

**Testing**: unit/integration tests with `FakeFetcher` + `FakeSmokeTester` + `tempfile::TempDir`;
no network required in tests. CLI smoke against real network is run manually and recorded in
`docs/m0-gates.md`.

## Constitution Check

- Verified media/toolchain: SHA-256 verification is mandatory before extraction/execution; pinned
  hashes live in an app-owned manifest; updates are frozen during parties; rollback keeps
  last-known-good; atomic activation; no overwrite of active binaries.
- No assumptions: production `yt-dlp` checksum is taken from official nightly `SHA2-256SUMS`;
  Deno checksum from official `.sha256sum`; untested FFmpeg/Windows/macOS entries stay pending.
- Test-first: install state machine tested offline.
- Security: archive traversal rejected; HTTPS-only URLs; no secrets; error messages redact
  nothing sensitive (URLs are public release URLs).

## Design

### Manifest (`manifest.rs`)

- `ToolchainManifest { schema_version: u32, components: Vec<ComponentManifest> }`.
- `ComponentManifest { id, version, channel: Channel, license, source_url, artifacts }`.
- `ArtifactManifest { target, url, sha256, archive: ArchiveKind, binaries: Vec<BinarySpec> }`.
- `BinarySpec { name, path, smoke_args: Vec<String> }`.
- `ArchiveKind::{Raw, Zip, TarXz}`; `Channel::{Stable, Nightly, Pinned}`.
- `validate()`: schema_version == 1; unique component ids; sha256 is 64 lowercase/uppercase hex;
  URLs start with `https://`; binaries non-empty, unique names, non-empty paths; raw archives
  have exactly one binary.
- `artifact_for_target(target)`; `current_target()` mapping from `std::env::consts`.

### State (`state.rs`)

- `ToolchainState { schema_version: 1, updates_frozen: bool, components: BTreeMap<String, ComponentState> }`.
- `ComponentState { active: InstalledRef, previous: Option<InstalledRef> }`.
- `InstalledRef { version, target, dir, binaries: BTreeMap<String, String> }` where `dir` is
  relative to root and `binaries` maps logical name to relative path inside `dir`.
- Atomic write: serialize pretty JSON to `state.json.tmp`, `sync_all`, rename over `state.json`.

### Manager (`manager.rs`)

- Traits: `Fetcher::fetch(url, dest) -> Result<u64>`; `SmokeTester::check(binary, args) -> Result<String>`.
- `ToolchainManager<F, S> { root, fetcher, smoke }` with methods `load_state`, `status`,
  `resolve_binary`, `set_updates_frozen`, `install(&manifest, component_id)`,
  `rollback(component_id)`, `run_binary(component, binary, args)` (process, used by CLI).
- Install steps:
  1. reject frozen (`UpdatesFrozen`) before fetching;
  2. validate manifest; find component + artifact for current target;
  3. stage download in `<root>/staging/<random or pid+timestamp>`; fetch; verify SHA-256
     (`ChecksumMismatch`); clean staging on error;
  4. extract binaries into staging `bin/` (`raw` copy, `zip`/`tar_xz` safe extract + locate by
     path suffix; reject traversal and missing binaries);
  5. chmod 0755 on Unix;
  6. smoke test each binary with declared args; failure -> `SmokeTestFailed` and cleanup;
  7. move staging to `components/<id>/<version>/<target>` (replace if same dir inactive);
  8. update state: previous = old active if different, active = new; atomic write.
- Rollback: `previous.take()` required; swap active/previous; atomic write; returns new active.
- Ureq fetcher: agent with global timeout 10 min, streaming response body to file; non-2xx error.
- Process smoke tester: `Command::new(binary).args(args).output()`, success required, returns
  trimmed stdout. `run_binary` similar, inherits stdio? For CLI run, spawn and forward status.
- Fake fetchers/tests live in `#[cfg(test)]` or integration tests.

### CLI (`src/bin/party-toolchain.rs`)

- `party-toolchain [--root DIR] [--manifest PATH] <command>`.
- Default root: `$PARTY_PLAYER_TOOLCHAIN_DIR` or `./.party-player/toolchain`.
- Commands: `install <component>`, `status`, `rollback <component>`, `run <component> <binary> [args...]`,
  `set-frozen <true|false>`, `list-target`.
- Prints human-readable status; exit code 1 with error message on failure. No unwrap/expect in
  production code.

### Dev manifests (`manifests/`)

- `dev-linux-aarch64.json`: yt-dlp nightly `2026.12.22.232701` (`yt-dlp_linux_aarch64`, raw,
  official URL, SHA-256 `f1d318d9...` from nightly `SHA2-256SUMS`), Deno `v2.9.10`
  (`deno-aarch64-unknown-linux-gnu.zip`, official URL, SHA-256 `1bd35139...` from `.sha256sum`).
- FFmpeg source/checksum pinned in the next iteration/gate G5 (FFmpeg-Builds rolling tag lacks a
  stable pinned checksum; documented pending).

## Files

- `crates/party-toolchain/Cargo.toml`
- `crates/party-toolchain/src/{lib.rs,manifest.rs,state.rs,manager.rs,fetch.rs,smoke.rs,error.rs}`
- `crates/party-toolchain/src/bin/party-toolchain.rs`
- `crates/party-toolchain/tests/toolchain_tests.rs`
- `manifests/dev-linux-aarch64.json`
- root `Cargo.toml` members update; README/architecture references.

## Risks

- Network checksum verification against rolling `latest` FFmpeg-Builds assets is not stable;
  pin a dated release / app-owned manifest hash in gate G5.
- ureq brings a TLS stack (aws-lc); if the build environment cannot compile it, switch to
  `native-tls` feature (system OpenSSL) while keeping the `Fetcher` trait unchanged.
- Signature verification of the app-owned manifest is not implemented yet (release signing keys
  are not available); gate G5 remains pending for that piece.
