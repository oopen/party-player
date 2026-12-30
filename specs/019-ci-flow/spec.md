# Feature Specification: CI and Release Flow Optimization

**Feature Branch**: `feature/019-roadmap` (spec `019-ci-flow`)

**Created**: 2026-12-29

**Status**: Draft (spec, plan and tasks only; no implementation yet)

**Input**: Roadmap 019: remove duplicate GitHub Actions runs, speed up Linux/Tauri/AppImage
setup, make Rust/pnpm/Gradle caching efficient, build the frontend once, reuse the
`main` release matrix artifacts for tag publishing without rebuilding, add safe path
filters, composite actions, cache maintenance, workflow linting, optional test
parallelism, compact release profiles, artifact size reporting and Cargo timing
profiling.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - One CI run per change, required checks still reported (Priority: P1)

When a contributor opens or updates a pull request from a feature, bugfix, release or
hotfix branch, CI runs once for that PR head. Pushing another commit to the PR cancels
the superseded PR run. Pushes to `main` and `develop` still run full CI. The three
existing required check names continue to be reported on every PR, including docs/spec
only PRs.

### User Story 2 - Linux jobs stop paying for package installation on every run (Priority: P1)

CI and release Linux jobs reuse a cached apt package set instead of downloading the
GTK/WebKit/ALSA/AppImage prerequisites repeatedly. Package installation is
non-interactive, never restarts services, and does not install recommended extras.
Local `just env-linux-deps` remains the single package-install entry point.

### User Story 3 - The Master frontend is built once per workflow run (Priority: P1)

CI and the release matrix build the Master SvelteKit frontend once in a dedicated job
and pass the built `apps/master/build` directory as an artifact to the Rust, JavaScript
and Tauri jobs. Tauri builds use the prebuilt frontend instead of triggering another
`beforeBuildCommand` build.

### User Story 4 - Tag publishing reuses the verified `main` build matrix (Priority: P1)

Pushing a `v*` tag does not rebuild the desktop or Android matrix. A tag publish job
verifies that the tag commit is on `main`, that CI succeeded for that exact commit, and
that the `main` release matrix run succeeded and still has its artifacts. It downloads
those artifacts with `actions: read`, maps their commit-based suffix to the tag suffix
without changing bytes or signatures, assembles the release and publishes it. The
release workflow therefore builds each target once per `main` commit, not twice.

### User Story 5 - Caches are effective, bounded and rotatable (Priority: P2)

Rust caches are separated by purpose/target and saved only from protected branches;
pnpm uses the lockfile-keyed store cache; Android Gradle dependencies are shared across
ABIs instead of duplicated four times; cache keys carry explicit schema versions and a
scheduled maintenance workflow removes stale/closed-PR caches.

### User Story 6 - Docs/spec-only PRs skip heavy work without breaking branch protection (Priority: P2)

A PR that only touches `docs/**`, `specs/**` or root Markdown files runs the fast docs,
script and workflow checks and lets the required CI checks report success without
building Rust, Tauri or the frontend. Any change to code, workflows, scripts, build
configuration or dependencies triggers the full CI. Push CI on `main`/`develop` is
always full.

### User Story 7 - CI setup is shared and workflow files are linted (Priority: P2)

Repeated checkout/toolchain/cache/apt setup in `ci.yml` and `release.yml` is moved into
composite actions under `.github/actions/`, keeping all project commands in `just`.
`actionlint` validates workflow YAML and shell snippets locally and in CI.

### User Story 8 - Release artifacts are smaller and their size is tracked (Priority: P2)

The Rust release profile uses stripping, thin LTO and a controlled codegen-unit count.
Every release matrix run and publish run writes an artifact size report (per file and
total) to the job summary and uploads it as a workflow artifact, so size changes are
visible without inspecting downloads manually.

### User Story 9 - Build bottlenecks are measured, and test sharding is optional (Priority: P3)

A manual/scheduled profiling job runs `cargo build --timings` and uploads the HTML
timing report. nextest and test sharding are evaluated from measured timings and only
enabled if Rust test wall time justifies the extra complexity.

## Requirements

- **FR-001 Trigger deduplication**: `ci.yml` runs on `push` only for `main` and
  `develop`, and on `pull_request` for PRs targeting `main`/`develop` (covering feature,
  bugfix, release and hotfix branches). Feature branch pushes do not also trigger a
  `push` run. PR concurrency is keyed by PR number; superseded runs are cancelled.
- **FR-002 Stable required checks**: The check names
  `Rust workspace (fmt, clippy, tests)`, `JavaScript workspace and repository checks`
  and `Tauri Linux debug build` remain present on pull requests. Jobs are not skipped
  at job level for docs-only PRs; their heavy steps are conditional so the jobs still
  report success.
- **FR-003 Docs/spec path filtering**: A `changes` job classifies pull requests whose
  changed files are all under `docs/**` (excluding local-only `docs/website/`),
  `specs/**` or root Markdown. Docs-only PRs run `just check-docs` and
  `just check-scripts` only; all other paths, including `.github/**`, `scripts/**`,
  `justfile`, `.specify/**`, manifests, lockfiles and source, trigger full CI. Push CI
  on `main`/`develop` is always full. Workflow-level `paths-ignore` is not used.
- **FR-004 Linux dependency caching**: A composite Linux-deps action caches apt
  packages/lists keyed by runner OS, Ubuntu image and a hash of the package definition
  script/list, and runs `just env-linux-deps`. `scripts/install-linux-deps.sh` exports
  or passes `DEBIAN_FRONTEND=noninteractive`, `NEEDRESTART_MODE=a` and
  `NEEDRESTART_SUSPEND=1` through `sudo`, and keeps `--no-install-recommends`. A GHCR
  builder image is not required initially; it is revisited only if measured apt time
  remains significant after caching.
- **FR-005 Frontend built once**: CI and release workflows have one frontend job that
  runs `just build-web` and uploads `apps/master/build` as an artifact. Rust, JS and
  Tauri jobs download it. Tauri debug and release build recipes/scripts accept an
  explicit prebuilt-frontend mode that suppresses `tauri build`'s `beforeBuildCommand`
  rebuild. The artifact contract is documented so later shared Guest/Screen assets
  (spec 024) can extend it without changing the job graph.
- **FR-006 Efficient caches**: Rust caches use per-purpose and per-target keys with
  toolchain/lock inputs, `save-if` limited to `main`/`develop` (release matrix saves
  from `main`), and no cache writes from tag publish runs. pnpm uses the lockfile-based
  store cache and offline-preferred frozen installs; repeated `pnpm install` calls in
  release scripts are avoided when dependencies are already installed. Android Gradle
  dependencies use one shared cache across all four ABIs, keyed by Gradle/script
  inputs; Android SDK/NDK caching stays shared; Rust Android caches stay per Rust
  target.
- **FR-007 Cache rotation/purge**: All cache keys have a version/schema prefix that can
  be bumped. A scheduled (and manually dispatchable) maintenance workflow with
  `actions: write` prunes stale caches (unused beyond 30 days and caches belonging to
  closed pull requests), logs removed entries/size, and never runs on tag/publish paths.
- **FR-008 Composite setup actions**: Reusable composite actions under
  `.github/actions/` cover Node+pnpm+just setup, Rust toolchain+rust-cache setup, Linux
  apt setup/cache, Android JDK/SDK/NDK/Gradle setup and the composed Linux Tauri setup.
  Third-party actions stay pinned to commit SHAs with version comments, and workflows
  still call `just` for project commands.
- **FR-009 Release artifact reuse**: `release.yml` runs the full desktop/Android/SBOM
  matrix on `main` pushes and non-tag manual dispatches, uploading artifacts with a
  longer retention window (30 days). Tag pushes run only `verify-source` and `publish`.
  No desktop, Android, SBOM or frontend build job runs for a tag.
- **FR-010 Tag provenance verification**: On a `v*` tag push, `verify-source` requires
  the tag commit to be reachable from `origin/main`, finds a successful `CI` push run
  for that exact commit on `main`, and finds a successful `Release` push matrix run for
  that exact commit on `main` with the expected artifact set still present. It fails
  with an actionable message if the commit is not on `main`, CI/matrix is missing or
  failed, or artifacts expired.
- **FR-011 Publish without rebuilding**: The publish job grants `contents: write` and
  `actions: read`, downloads the verified run's artifacts with the workflow token,
  renames/restages files from the commit suffix `g<short-sha>` to the tag suffix
  without altering bytes (including `.sig` files), then runs the existing
  `just release-assemble`, `release-verify`, `just release-publish` and
  `just release-dispatch-site`. Assembly verifies the tag commit SHA matches the
  downloaded build provenance. `workflow_dispatch` never publishes, including when
  dispatched on a tag ref.
- **FR-012 Actionlint**: Add `just check-workflows` using a pinned stable `actionlint`
  version, include it in CI and `just check-all`, document the version/setup, and add
  `.github/actionlint.yaml` for the repository's runner labels and custom workflow
  patterns. Workflow-only changes trigger full CI.
- **FR-013 Optional nextest/sharding**: Baseline Rust check/test timings are recorded
  before changing test execution. After measurement, a pinned nextest-based recipe may
  replace parallel cargo test execution in CI and may be sharded across two jobs; if
  adopted, doctests `cargo test --doc` and the rodio feature test remain covered. If
  measured savings are not material, keep the existing cargo test path and document
  the decision.
- **FR-014 Release profile and size reporting**: Add a workspace `[profile.release]`
  with `strip = "symbols"`, `lto = "thin"` and `codegen-units = 1`, keeping
  `opt-level = 3` and existing panic behavior. Validate both desktop and Android
  release builds and updater signatures. Add a `just release-size-report` recipe/script
  that reports every staged artifact's bytes and total, writes a Markdown table to
  `$GITHUB_STEP_SUMMARY`, and uploads a machine-readable size report workflow artifact
  (not a published release asset) for matrix and publish runs.
- **FR-015 Cargo timing profiling**: Add a `just profile-rust-timings` recipe running
  `cargo build --workspace --timings`, plus a manual/scheduled profiling workflow that
  uploads `target/cargo-timings/` as an artifact. Profiling does not run on normal PRs.
- **FR-016 Validation and constraints**: Subagents do not run builds/tests; the lead
  validates sequentially with the roadmap's `nice -n 19`/bounded-RAM/flock procedure.
  Remote GitHub CI may run in parallel. No file under `docs/website/` is modified, and
  no tags, releases, force-pushes or commits are created by this feature's agents.

## Decisions and Assumptions

- **Triggers**: `push` CI is limited to `main` and `develop`. Feature branches get CI
  through their PR; pushing an unopened feature branch does not start CI. This removes
  the duplicate run without losing required PR checks. Manual `workflow_dispatch` on CI
  is not added unless a maintainer needs it later.
- **Required checks versus path filters**: Keep the existing three job names and make
  heavy steps conditional instead of adding a required aggregator job. This avoids
  changing GitHub branch-protection settings, while docs-only PRs still get required
  check results. Maintainers must not enable workflow-level path filters that leave
  required checks pending.
- **Linux dependency strategy**: Prefer cached apt over a GHCR builder image in this
  iteration. The repository already uses Ubuntu GitHub-hosted runners and a composited
  package install; avoiding a custom container avoids GHCR publishing credentials and
  container-specific AppImage/WebKit quirks. Measure apt time after caching before
  considering a registry-hosted image.
- **Release artifact identity**: A `main` build run is keyed by the exact commit SHA.
  Its staged filenames use the `g<short-sha>` suffix produced by `just release-suffix`.
  Tag publish restages those files to the tag suffix; updater signatures cover file
  bytes, not names, and the release manifest/checksums are generated after restaging.
- **Artifact retention**: Main matrix artifacts stay available for 30 days. Publishing a
  tag later than 30 days after the main build fails clearly and requires a new main
  matrix dispatch/commit rather than silently rebuilding on the tag.
- **Permissions**: CI stays `contents: read`. Release keeps `contents: read` at
  workflow level; `publish` adds `contents: write` and `actions: read`; cache maintenance
  uses `actions: write` only on its scheduled workflow.
- **Version policies**: New tools (actionlint, optional nextest) use stable releases,
  are pinned in workflows/scripts, and are recorded in `docs/developer/versions.md`.
- **Existing constraints**: All project commands continue to go through `just`; release
  artifact formats, signing behavior, supported targets and update manifests do not
  change. Apple builds remain excluded. `docs/developer/release-ci.md` is updated to
  describe the new flow.
