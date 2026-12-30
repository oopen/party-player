# Implementation Plan: CI and Release Flow Optimization

**Branch**: `feature/019-roadmap` (spec `019-ci-flow`) | **Date**: 2026-12-29 |
**Spec**: [spec.md](spec.md)

## Technical Context

- **CI workflow**: `.github/workflows/ci.yml` currently triggers on pushes to `main`,
  `develop`, `feature/**`, `release/**`, `hotfix/**` and PRs to `main`/`develop`; it has
  jobs `rust`, `js` and `tauri`, each repeating checkout, just, toolchains, Node/pnpm,
  apt (`just env-linux-deps`) and frontend build. `rust` builds the frontend for
  `tauri::generate_context!`, `js` builds it again, and `tauri` builds it through
  Tauri's `beforeBuildCommand` (`pnpm build` in `apps/master/src-tauri/tauri.conf.json`).
- **Release workflow**: `.github/workflows/release.yml` triggers on `main` pushes, `v*`
  tags and `workflow_dispatch`; the desktop (4 targets), Android (4 ABIs) and SBOM jobs
  run for every trigger, so a tag duplicates the full matrix that already ran on
  `main`. Only `publish` is tag-gated. Artifacts are uploaded with 14-day retention and
  filenames carrying `just release-suffix` (`v*` tag on tag runs, `g<short-sha>` on
  `main`/dispatch).
- **Scripts/recipes**: `justfile` owns `env-linux-deps`, `env-js`, `build-web`,
  `build-tauri-debug`, `release-build-desktop`, `release-stage-desktop`,
  `release-build-android`, `release-stage-android`, `release-sbom`, `release-assemble`,
  `release-verify` and `release-publish`. `scripts/install-linux-deps.sh` uses apt
  `--no-install-recommends` (already present) and dnf fallbacks;
  `scripts/release-build-{desktop,android}.sh` call `pnpm install --frozen-lockfile`
  themselves. `scripts/android-env.sh` uses `~/.cache/party-player/gradle` as
  `GRADLE_USER_HOME`.
- **Cargo**: no `[profile.release]` exists in the root `Cargo.toml`; release builds use
  Cargo defaults. Dev profile overrides are intentional for audio/analysis paths.
- **Documentation**: `docs/developer/release-ci.md` documents the old triggers, job
  list, matrix, artifact names and publish flow; `docs/developer/versions.md` pins
  toolchains/actions. `docs/website/` is local-only and must not be touched.

## Design

### 1. CI triggers, concurrency and path classification

`ci.yml`:

- `on.push.branches: [main, develop]`.
- `on.pull_request.branches: [main, develop]` (default activity types cover opened,
  synchronize and reopened). Feature/bugfix/release/hotfix PRs run only on
  `pull_request`, eliminating the duplicate `push` run.
- `concurrency.group: ci-${{ github.event.pull_request.number || github.ref }}` with
  `cancel-in-progress: true`, so new PR pushes cancel the old PR run while `main` and
  `develop` push runs stay isolated.
- New `changes` job on `ubuntu-24.04`, `permissions: contents: read`, checkout with
  full history (or `fetch-depth: 0` enough for merge-base diff). It computes
  `docs_only=true` for `pull_request` events only, using
  `git diff --name-only origin/${{ github.base_ref }}...HEAD`, when every changed path
  matches one of: `docs/**` (excluding `docs/website/**`), `specs/**`, or root-level
  `*.md`. `push` runs always output `docs_only=false`. A small Node script
  (`scripts/ci-changes.mjs`, invoked through a new `just ci-changes` or directly as
  repo tooling with `node --check`) or shell logic can implement the classification;
  keep the allowlist explicit and conservative.
- Preserve the three existing job names as required checks. Jobs are **not** skipped at
  job level. `rust`/`js`/`tauri` `needs: changes`; heavy setup/build/test steps carry
  `if: needs.changes.outputs.docs_only != 'true'`, while a final lightweight conclusion
  still makes the job succeed. On docs-only PRs:
  - `rust`: checkout only (or a short no-op note) → success.
  - `tauri`: checkout only → success.
  - `js`: `setup-node` + `just check-scripts` + `just check-docs` → success (no pnpm
    checks, no tests, no frontend build).
  - Any change outside the allowlist (including `.github/**`, `scripts/**`, `justfile`,
    `.specify/**`, manifests, lockfiles, source, `package.json`, `pnpm-lock.yaml`) is
    full CI.

A new `web` job builds the frontend once (see section 3); on docs-only PRs its steps
are skipped or the job is not needed by the three required jobs; if it runs it
short-circuits. `changes` itself is a helper, not a required check.

### 2. Linux dependency setup and composite actions

Create `.github/actions/`:

- `setup-base` (optional thin wrapper): checkout is left in workflows; setup `just`
  with `extractions/setup-just` pinned SHA.
- `setup-node-pnpm`: `pnpm/action-setup` (pinned), `actions/setup-node` (pinned) with
  `node-version` from env, `cache: pnpm`, `cache-dependency-path: pnpm-lock.yaml`, and
  a `run: just env-js` step (or leave install to recipes; avoid double installs).
- `setup-rust`: `dtolnay/rust-toolchain` with requested components/targets and
  `Swatinem/rust-cache` configured with caller-supplied `key`, `shared-key`, and
  `save-if`.
- `setup-linux-deps`: sets job env `DEBIAN_FRONTEND=noninteractive`,
  `NEEDRESTART_MODE=a`, `NEEDRESTART_SUSPEND=1`; restores `actions/cache` (existing
  pinned v6.1.0) for apt archive/list paths keyed by
  `apt-v1-${{ runner.os }}-<ubuntu-version>-${{ hashFiles('scripts/install-linux-deps.sh') }}`
  (or a new `scripts/linux-deps.txt` manifest hashed together with the script); runs
  `just env-linux-deps`; the post-cache save is automatic. `scripts/install-linux-deps.sh`
  must propagate `DEBIAN_FRONTEND`, `NEEDRESTART_MODE=a` and `NEEDRESTART_SUSPEND=1`
  through `sudo` (e.g. `sudo env ... apt-get`) and keep `--no-install-recommends`;
  preserve dnf support for local hosts.
- `setup-android`: `actions/setup-java` (Temurin 21), shared Android SDK/NDK cache,
  shared Gradle dependency cache (see section 4), plus the Android Rust target in
  `setup-rust` callers. SDK packages are installed by `scripts/android-env.sh` through
  `just env-android`.
- `setup-tauri-linux`: composes `setup-linux-deps`, `setup-rust`, `setup-node-pnpm`
  (composite actions can call other local composite actions with `uses: ./...`).

Use these actions in `ci.yml` and `release.yml` so Linux setup is defined once.
Keep every third-party action pinned to a commit SHA with a version comment; no new
third-party apt action is required. A GHCR builder image is deferred until measurements
show apt setup still dominates after cache hits; if introduced later it should be built
from a pinned Containerfile with the same just recipes.

### 3. Build frontend once and share the artifact

- CI: add a `web` job on `ubuntu-24.04` running checkout, `setup-just`,
  `setup-node-pnpm`, `just build-web`, and `actions/upload-artifact` (name
  `master-frontend`, path `apps/master/build`, `if-no-files-found: error`,
  retention-days 1). `rust`, `js` (for checks that need the build), and `tauri` add
  `needs: [changes, web]` (where relevant) and download the artifact into
  `apps/master/build` with `actions/download-artifact` (pinned v8.0.2).
- `js` no longer runs `just build-web`; it still runs `just check-js`, `just test-js`,
  `just check-scripts`, `just check-versions` and `just check-docs`.
- Release `main`/dispatch: add a `frontend` job that builds once and uploads
  `master-frontend-release` (retention 7 days or the same as matrix artifacts; matrix
  jobs must download it in the same run). `desktop` and `android` jobs add
  `needs: frontend`; `publish` (tag-only) does not build.
- Prebuilt-frontend contract: add an explicit opt-in used by workflows through `just`,
  e.g. `PARTY_PREBUILT_WEB=1` consumed by `just build-tauri-debug` and the release
  build recipes/scripts. When enabled, validate `apps/master/build/index.html` exists
  and invoke Tauri with a config override that empties `build.beforeBuildCommand`
  (for example `tauri build --config '{"build":{"beforeBuildCommand":""}}' ...`), so
  Tauri does not run `pnpm build` again. Local builds keep the default
  `beforeBuildCommand` behavior. No `tauri.conf.json` default change is needed.
- Artifact layout: upload the contents of `apps/master/build` so downloading to
  `apps/master/build` yields the same tree; the contract is documented in
  `docs/developer/release-ci.md` and can later also carry `packages/ui`/Guest/Screen
  builds from spec 024.

### 4. Cache efficiency and cache maintenance

| Cache | Key inputs | Save policy | Notes |
| --- | --- | --- | --- |
| Rust CI debug | toolchain, `Cargo.lock` hash, purpose (`check`/`tauri-debug`), Linux | `main`/`develop` only via `save-if` | Separate purpose keys avoid unrelated target churn; `js`/`web` never write Rust caches. |
| Rust release per target | target name, toolchain, `Cargo.lock` hash, `release` | `main` push only | Tag publish does not build and never writes caches. |
| pnpm store | `pnpm-lock.yaml`, Node version, pnpm version | via `setup-node` cache / `main`+`develop` | Use frozen lockfile with `--prefer-offline`; do not cache `node_modules` across target OS/runners. |
| Android SDK/NDK | `scripts/android-env.sh`, Gradle version, runner OS/arch | `main`/`develop` and main release | Already shared across all ABIs; keep one key. |
| Android Gradle deps | `scripts/android-env.sh`, Gradle files, JDK/AGP inputs | one shared cache across ABIs | Replace per-`matrix.name` keys with a single shared dependency cache; restore prefix for fallback. |

- Remove per-ABI Gradle cache duplication in `release.yml`; use a single key shared by
  all four Android jobs (or a shared read cache with per-ABI build cache excluded from
  the dependency cache to avoid cache thrash).
- Avoid redundant `pnpm install` inside `scripts/release-build-desktop.sh` and
  `scripts/release-build-android.sh`: either let workflows run `just env-js` once
  before matrix jobs and skip the script's install when a marker/env flag confirms the
  frozen install is current, or keep installs idempotent with `--prefer-offline`. Keep
  local script usage working when invoked directly.
- Add `CACHE_SCHEMA`-style prefixes (`v1-...`) in workflow env or composite inputs so
  layout changes can rotate caches by bumping one constant.
- Add `.github/workflows/cache-maintenance.yml`: `schedule` (weekly) +
  `workflow_dispatch`, `permissions: actions: write, contents: read`, single
  Ubuntu job. Use the GitHub REST/`gh cache list` API to list caches, delete entries
  with `last_accessed_at` older than 30 days and entries whose `ref` belongs to a closed
  pull request, log names/sizes before deletion, and skip deleting current
  `refs/heads/main`/`refs/heads/develop` keys. Concurrency group prevents overlapping
  maintenance runs.

### 5. Release workflow: build on `main`, publish from tag

Refactor `.github/workflows/release.yml`:

- **Jobs on `main` push and non-tag `workflow_dispatch`**: `frontend`, `desktop` (4),
  `android` (4), `sbom` (plus size reporting). Artifacts upload with
  `retention-days: 30`. No publish.
- **Jobs on `v*` tag push**: only `verify-source` and `publish`. Tag push must not
  execute desktop/android/SBOM/frontend jobs. Use explicit `if` conditions such as:
  - build jobs: `github.event_name == 'workflow_dispatch' && !startsWith(github.ref, 'refs/tags/') || (github.event_name == 'push' && github.ref == 'refs/heads/main')`
  - `publish`: `github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')`
  - `publish` `needs: verify-source` only (not the matrix jobs, which are skipped on
    tags). Keep matrix jobs independent so a skipped job cannot suppress `publish`.
- `verify-source` (tag only, `permissions: contents: read, actions: read`):
  1. Checkout tag commit with full history; `git fetch origin main`; require
     `git merge-base --is-ancestor "$GITHUB_SHA" origin/main` (tag commit is on `main`;
     allow later `main` commits as long as the exact SHA has successful runs).
  2. Discover via GitHub Actions API the workflow runs for `ci.yml` with
     `event=push`, `branch=main`, `head_sha=$GITHUB_SHA`, `status=completed` and
     `conclusion=success`. Require at least one.
  3. Discover the `release.yml` `push` run on `main` with the same `head_sha` and
     `conclusion=success`, excluding the current tag run. Require exactly the expected
     uploaded artifact names (`party-player-linux-amd64`, `party-player-linux-arm64`,
     `party-player-windows-x64`, `party-player-windows-arm64`,
     `party-player-android-arm64`, `party-player-android-armv7`,
     `party-player-android-x86_64`, `party-player-android-x86`,
     `party-player-sbom`) and all still unexpired. Fail with a clear message if the
     run is missing/failed or artifacts expired (30-day retention).
  4. Export outputs `source_run_id`, `source_suffix=g<short-sha>` (matching
     `just release-suffix`), and `tag_suffix=$GITHUB_REF_NAME`.
- `publish` (`needs: verify-source`, `permissions: contents: write, actions: read`):
  1. `actions/download-artifact` (pinned v8.0.2) with `run-id:
     ${{ needs.verify-source.outputs.source_run_id }}`, `pattern: party-player-*`,
     `path: dist`, `merge-multiple: true`, `github-token: ${{ github.token }}`.
     `actions: read` is required for cross-run access; `contents: write` is only for
     the release upload.
  2. Restage downloaded files from `source_suffix` to `tag_suffix` with a new
     `just release-restage-artifacts <source-suffix> <target-suffix>` recipe/script.
     It must rename only exact suffix-matching filenames (`-<source-suffix>` in
     binaries/APKs/installers, `sbom-<source-suffix>.cdx.json`), reject unexpected or
     duplicate names, never modify bytes or `.sig` files, and verify the tag SHA equals
     the SHA associated with the download run. Then run
     `just release-assemble "${tag_suffix}" "${GITHUB_SHA}"` (existing manifest,
     updater, checksums and `verify-release` validation), `just release-publish`, and
     `just release-dispatch-site`.
  3. Emit the artifact size report to the job summary.
- Keep `workflow_dispatch` matrix builds useful for release rehearsal; they use the
  branch SHA suffix and cannot publish.
- Concurrency stays `release-${{ github.ref }}` with `cancel-in-progress: false`. Main
  and tag runs are separate groups; a tag doesn't cancel or duplicate main builds.

### 6. Workflow linting and test parallelism

- Add `just check-workflows` (e.g. `scripts/check-workflows.sh` or direct recipe)
  invoking a pinned stable `actionlint` binary version and `.github/actionlint.yaml`
  with runner labels (`ubuntu-24.04-arm`, `windows-11-arm`, etc.) and any custom
  configuration. Include the recipe in `just check-all` and in the CI `js` job
  (workflow changes trigger full CI). Document tool version in
  `docs/developer/versions.md` and local setup in `docs/developer/setup.md`; a missing
  `actionlint` binary in local runs should produce an actionable install message.
- Add `just profile-rust-timings` running
  `source scripts/host-env.sh && cargo build --workspace --timings` (through `just`,
  no direct workflow cargo). Add a manual/scheduled profiling workflow (or job in a
  dedicated `profile.yml`) with read-only permissions that uploads
  `target/cargo-timings/` with 14-day retention. No PR trigger.
- Optional nextest/sharding: first capture baseline timings from the `rust` job and
  profiling output. If Rust test time is material (e.g. > 25% of CI wall time or
  > 10 minutes), add a pinned stable `cargo-nextest`, a `just test-rust-nextest` recipe
  (workspace + `party-audio` rodio lib test), and a 2-way `--partition count:k/2` CI
  matrix; keep `cargo test --doc` in one shard because nextest does not run doctests.
  If the gain is small, record the decision and keep `just test-rust` unchanged.

### 7. Release profile and artifact size reporting

- Root `Cargo.toml`:

  ```toml
  [profile.release]
  strip = "symbols"
  lto = "thin"
  codegen-units = 1
  ```

  Keep `opt-level = 3` default and do not set `panic = "abort"` (preserve behavior and
  backtraces/tests). `scripts/release-build-desktop.sh` already exports `NO_STRIP=true`
  for AppImage bundling; that controls bundler stripping, not Cargo's profile stripping.
  Validate desktop and Android release builds plus `.sig` generation; if thin LTO +
  `codegen-units = 1` regresses matrix build time beyond an agreed threshold, keep
  `strip`/`lto="thin"` and evaluate `codegen-units = 16` with measured sizes.
- Add `just release-size-report <dir>` implemented by a Node script
  (`scripts/release-size-report.mjs`) that walks a staging/release-assets directory,
  reports per-file byte sizes and total, writes a Markdown table to
  `$GITHUB_STEP_SUMMARY` (when set), optionally compares with a previous release
  manifest when available, and writes `size-report.json`. Upload it as a workflow
  artifact (`party-player-size-report-<suffix>`); do not include it in
  `release-assets/` or publish it as a release asset.
- Run the report after matrix staging (per target artifact or aggregate job) and after
  `release-assemble` in publish; keep the summary readable and non-failing on size
  changes.

### 8. Documentation and validation

- Update `docs/developer/release-ci.md`: trigger table, required check names and
  docs-only behavior, composite actions, cache keys/retention/purge, frontend artifact
  contract, main-build/tag-publish flow and provenance checks, 30-day retention, size
  reporting, profiling recipe/workflow and actionlint.
- Update `docs/developer/versions.md` with pinned actionlint (and nextest if adopted);
  update `docs/developer/setup.md` if a new local tool install is required.
- Update `CONTRIBUTING.md` only if required check or PR workflow wording needs it.
- Local validation constraints: subagents make no builds/tests and no commits/tags.
  The lead validates sequentially with the roadmap's flock/niced procedure; relevant
  checks are `just check-docs`, `just check-scripts`, `just check-workflows`,
  `just check-js` / `just check-all` as needed; do not run `docs/website` work.
  Full workflow behavior is validated on remote GitHub CI after pushing the feature
  branch; the tag reuse path is validated by a maintainer on the next release (or with
  a temporary tag only on explicit maintainer request) because creating tags or
  releases is out of scope for agents. Keep a local `release-assemble` dry-run using
  downloaded main artifacts as the pre-tag verification.

## Risks and Mitigations

- **Required checks skipped on docs-only PRs**: avoid job-level `if` on required jobs;
  use step-level conditions and test a docs-only PR remotely before relying on it.
- **Cross-run artifact download permissions/expiry**: grant `actions: read` only where
  needed, verify run `head_sha`/event/branch via API before download, and fail loudly
  with 30-day retention expiry guidance.
- **Rename versus signatures**: verify restaging changes names only and re-run
  `release-verify` after assembly; keep `.sig` bytes untouched.
- **apt cache ownership/permissions on Ubuntu runners**: use the composite action with
  the existing `actions/cache`; if restore permissions cause issues, switch the cache
  path to a runner-writable apt cache directory configured via apt options rather than
  adding a new unpinned action.
- **Release profile build-time increase**: measure matrix durations and binary/APK
  sizes before/after; adjust `codegen-units` if needed while keeping size reporting.
- **Actionlint false positives for ARM runner labels**: configure
  `.github/actionlint.yaml` and pin the tool version.

## Phases

1. **Foundations**: `changes` job/path filter, triggers/dedup, required-check stability,
   actionlint recipe/config/docs, update `docs/developer/release-ci.md` incrementally.
2. **Shared setup/caches**: composite actions, apt cache + noninteractive env,
   Rust/pnpm/Gradle cache keys, cache-maintenance workflow, frontend build-once
   artifact contract and prebuilt-frontend Tauri opt-in.
3. **Release reuse**: main/tag job split, `verify-source`, cross-run artifact download,
   restage suffix recipe, publish assembly validation and size reporting.
4. **Performance/quality**: release profile, size report script, timing profiling
   recipe/workflow, optional nextest/sharding evaluation.
5. **Convergence**: docs, checks, remote CI, maintainer release rehearsal.
