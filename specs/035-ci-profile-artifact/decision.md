# Decision Note: Single Cargo Timing Report per Profile Artifact

**Date**: 2026-12-31
**Status**: Validated locally; post-merge Profile re-dispatch pending

## Context

The manually dispatched `Profile` workflow run (`#52993776095`) succeeded and uploaded
`cargo-timings-52993776095`, but Cargo 1.101 writes both `target/cargo-timings/cargo-timing.html`
and a timestamped `cargo-timing-<timestamp>.html` copy. Uploading the whole directory
therefore duplicated the same 714 KB report in the artifact.

## Decision

Upload only the canonical `target/cargo-timings/cargo-timing.html` file. The artifact keeps
its run-scoped name (`cargo-timings-<run_id>`), so each run still has a unique report.

## Validation

- `just check-workflows`
- Re-dispatch `Profile` after the change lands on `main` to confirm the artifact contains a
  single HTML report.
