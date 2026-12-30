# Tasks: CI and Release Flow Optimization

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (CI/release matrix validation pending next PR/tag)

> Execution note: subagents edit only their assigned files, make no builds/tests, and
> never create/delete branches, tags or commits. The lead validates sequentially with
> the roadmap's niced/flock procedure; remote GitHub CI may run in parallel. Never
> modify `docs/website/`.

## Phase 1 - Triggers, required checks and path filtering

- [x] T001 Update `.github/workflows/ci.yml` triggers to `push` only on `main` and
  `develop`, and `pull_request` on `main`/`develop`; key concurrency by
  `github.event.pull_request.number || github.ref` with `cancel-in-progress: true`
  (FR-001).
- [x] T002 Add a `changes` job and conservative docs-only classifier (`docs/**`
  excluding `docs/website/**`, `specs/**`, root `*.md`; PR events only; all other paths
  and `push` runs are full CI) with `docs_only` output (FR-003).
- [x] T003 Make heavy `rust`/`js`/`tauri` steps conditional on `docs_only != 'true'`
  while keeping the three existing required check names and job-level reporting intact;
  docs-only PRs run `just check-scripts` and `just check-docs` in `js` (FR-002, FR-003).
- [x] T004 Add a quick `ci-changes` recipe or checked-in helper script test path and
  ensure workflow/script/manifest changes are never classified docs-only (FR-003).

## Phase 2 - Composite setup, apt caching and cache efficiency

- [x] T005 Create `.github/actions/setup-node-pnpm`, `setup-rust`, `setup-linux-deps`
  and `setup-tauri-linux` (plus `setup-android` as needed), using pinned existing
  actions and calling `just` recipes; replace duplicated setup blocks in `ci.yml` and
  `release.yml` (FR-004, FR-008).
- [x] T006 Add apt package/list caching keyed by Ubuntu runner + package definition
  hash in `setup-linux-deps`; update `scripts/install-linux-deps.sh` to propagate
  `DEBIAN_FRONTEND=noninteractive`, `NEEDRESTART_MODE=a`, `NEEDRESTART_SUSPEND=1`
  through `sudo` while keeping `--no-install-recommends` and dnf fallback (FR-004).
- [x] T007 Configure Rust caches with per-purpose/per-target keys, toolchain/lock
  inputs and `save-if` limited to `main`/`develop` (and release caches to `main`);
  ensure tag publish never saves caches (FR-006).
- [x] T008 Optimize pnpm caching/install flow (`cache: pnpm`, `--prefer-offline`,
  avoid duplicate installs in release build scripts while keeping direct local script
  use) (FR-006).
- [x] T009 Consolidate Android Gradle dependency cache into one shared cache across
  all four ABIs; keep Android SDK/NDK cache shared and Rust Android caches per target
  (FR-006).
- [x] T010 Add version/schema prefixes (`v1-...` or `CACHE_SCHEMA`) for all caches and
  document rotation (FR-007).
- [x] T011 Add `.github/workflows/cache-maintenance.yml` (weekly schedule +
  `workflow_dispatch`, `actions: write`) pruning caches unused >30 days and caches for
  closed PRs, preserving current `main`/`develop` caches and logging deletions
  (FR-007).

## Phase 3 - Frontend build once and artifact sharing

- [x] T012 Add a `web` job to `ci.yml` running `just build-web` and uploading
  `master-frontend`; have `rust`, `js` and `tauri` download it to `apps/master/build`
  and remove duplicate frontend builds (FR-005).
- [x] T013 Add the `PARTY_PREBUILT_WEB=1` (or equivalent explicit flag) path in
  `justfile`/Tauri build scripts that validates the downloaded build and overrides
  Tauri's `beforeBuildCommand` so it does not rebuild; keep local defaults unchanged
  (FR-005).
- [x] T014 Add a single `frontend` job to the `main` release build path, upload it,
  make `desktop`/`android` jobs consume it, and document the artifact contract
  (FR-005, FR-009).
- [x] T015 Extend `just build-tauri-debug` / release desktop and Android scripts to
  skip redundant `pnpm install` when the workflow already ran `just env-js` (FR-005,
  FR-006).

## Phase 4 - Release artifact reuse for tags

- [x] T016 Split `.github/workflows/release.yml` conditions: build matrix on `main`
  push and non-tag `workflow_dispatch`; tag push runs only `verify-source` and
  `publish`; `workflow_dispatch` never publishes; increase main artifact retention to
  30 days (FR-009, FR-011).
- [x] T017 Implement `verify-source` for tag pushes: check tag commit reachable from
  `origin/main`, find successful `ci.yml` and `release.yml` `push` runs for the exact
  SHA on `main`, verify expected artifact set is present/unexpired, and export
  `source_run_id`/`source_suffix` (FR-010).
- [x] T018 Implement `publish` with `contents: write` and `actions: read`, downloading
  the verified run's artifacts via `actions/download-artifact` using the workflow
  token (FR-011).
- [x] T019 Add `just release-restage-artifacts <source-suffix> <target-suffix>` (script)
  that renames exact suffix matches from `g<short-sha>` to tag suffix without altering
  bytes or `.sig` files, rejects unexpected/duplicate files, and validates SHA
  provenance; wire it before `just release-assemble` and `just release-verify`
  (FR-011).
- [x] T020 Add a release-reuse dry check using downloaded main artifacts with
  `release-assemble`/`release-verify` (no publishing, no tags created) (FR-010,
  FR-011).

## Phase 5 - Linting, profiling and optional nextest

- [x] T021 Add `just check-workflows` using pinned stable `actionlint`, add
  `.github/actionlint.yaml` for runner labels/custom patterns, include it in
  `just check-all` and CI, and document the pinned version/setup (FR-012).
- [x] T022 Add `just profile-rust-timings` running `cargo build --workspace --timings`
  and a manual/scheduled profiling workflow uploading `target/cargo-timings/` with
  14-day retention; no PR trigger (FR-015).
- [ ] T023 Record baseline Rust check/test and workflow wall times; evaluate
  nextest/2-way sharding with the plan's threshold. If adopted, add pinned
  `cargo-nextest`, `just test-rust-nextest` (including rodio lib test and separate
  doctests), and CI matrix partitioning; otherwise document keeping `just test-rust`
  (FR-013).

## Phase 6 - Release profile and artifact size reporting

- [x] T024 Add root `Cargo.toml` `[profile.release]` with `strip = "symbols"`,
  `lto = "thin"`, `codegen-units = 1`; keep `opt-level = 3` and panic behavior;
  validate desktop/Android builds, signatures and size impact (FR-014).
- [x] T025 Add `just release-size-report <dir>` and
  `scripts/release-size-report.mjs` reporting per-file/total bytes as Markdown to
  `$GITHUB_STEP_SUMMARY` plus `size-report.json`; run it for matrix artifacts and
  publish artifacts and upload it as a workflow artifact only (FR-014).
- [ ] T026 Compare pre/post profile artifact sizes and matrix timings; if
  `codegen-units = 1` materially regresses build time, record the measured tradeoff
  and adjust per plan (FR-014).

## Phase 7 - Documentation, validation and convergence

- [x] T027 Update `docs/developer/release-ci.md` with triggers, required checks,
  docs-only behavior, composites/caches, artifact reuse/provenance, retention, size
  reporting, profiling and actionlint (FR-012, FR-015).
- [x] T028 Update `docs/developer/versions.md` (actionlint, nextest if adopted) and
  `docs/developer/setup.md`/`CONTRIBUTING.md` only where tool install or PR/check
  wording changed (FR-012, FR-013).
- [x] T029 Run local validation sequentially as lead: `just check-docs`,
  `just check-scripts`, `just check-workflows` (and `just check-all` if code/scripts
  changed); verify no `docs/website/` changes and no secrets/local paths added;
  confirm no build/test commands were run by subagents (FR-016).
- [ ] T030 Validate remote CI on the feature branch: one PR run (no duplicate push
  run), required check names reported, docs-only PR path behavior, composite
  actions/caches, frontend artifact consumption and timing/artifact size output.
- [ ] T031 Maintainer release rehearsal: after merging to `main` and confirming CI +
  release matrix green, verify tag publish downloads/restages main artifacts and
  publishes without rebuilding (only with explicit maintainer request to create a tag).

## Convergence notes

Convergence notes: CI workflow/cache/artifact reuse, actionlint, profiling, release profile/size reporting and tag artifact restaging are implemented. Timing baseline/nextest evaluation, pre/post artifact size comparison and remote CI/maintainer rehearsal remain to be recorded on the PR/tag run.
