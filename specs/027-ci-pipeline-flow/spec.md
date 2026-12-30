# Feature Specification: Git-Flow CI Pipeline, Concurrency and Deduplication

**Feature Branch**: `feature/027-ci-pipeline-flow`

**Created**: 2026-12-30

**Status**: Draft

**Input**: User request: review and improve the build process, job management, concurrency and deduplication so it is compatible with git-flow and every branch up to the tagged release.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - One CI run per change with git-flow coverage (Priority: P1)

A contributor pushes a `feature/*`, `bugfix/*`, `release/*` or `hotfix/*` branch and opens a pull request against `develop` or `main`. CI runs once for that pull request. New pushes cancel only the superseded pull-request run. Pushes to `main` and `develop` still run full CI, and maintainers can manually dispatch CI on any branch or commit for pre-PR validation.

**Why this priority**: Every git-flow branch must be validated without spending duplicate runner time or leaving required checks missing.

**Independent Test**: Open PRs from each git-flow branch type, push follow-up commits, and inspect the Actions run list and check names. Only one active run exists per PR and superseded runs are cancelled.

**Acceptance Scenarios**:

1. **Given** a PR from `feature/027-ci-pipeline-flow` to `develop`, **When** the PR is opened, **Then** one CI run starts and reports the required `Rust workspace (fmt, clippy, tests)`, `JavaScript workspace and repository checks` and `Tauri Linux debug build` checks.
2. **Given** an active PR CI run, **When** a new commit is pushed to the PR, **Then** the previous PR run is cancelled and the new head SHA runs CI.
3. **Given** a workflow dispatch on a git-flow branch, **When** the maintainer starts it, **Then** full CI runs for that branch without cancelling PR or integration-branch runs.
4. **Given** a release/* or hotfix/* branch, **When** it targets `main`, **Then** its PR receives the same required checks as a feature PR to `develop`.

### User Story 2 - No duplicate CI when promoting develop to main (Priority: P1)

After a pull request is merged into `develop`, the resulting `develop` push runs full CI. If a release pull request `develop -> main` is opened for that exact commit while or after the push CI runs, the pull-request workflow reuses the completed successful `develop` push validation for the same SHA instead of rebuilding the project, while still reporting the required check names as successful.

**Why this priority**: This was the observed duplicate run: the same SHA was built twice, once by `push` and once by the `develop -> main` pull request.

**Independent Test**: Merge a change to `develop`, open a `develop -> main` pull request both while the `develop` push CI is still running and after it completes, and verify only one heavy CI run executes per case while the PR checks are green. If the `develop` push CI failed, was cancelled or is missing, the PR must run full CI.

**Acceptance Scenarios**:

1. **Given** a successful completed CI push run on `develop` for SHA `X`, **When** a same-repository PR from `develop` to `main` at SHA `X` triggers CI, **Then** the classifier marks the PR as reusable, heavy jobs are skipped, and the required checks report success with an explicit reuse notice.
2. **Given** a still-running CI push run on `develop` for SHA `X`, **When** a same-repository PR from `develop` to `main` triggers CI, **Then** both share one concurrency group so the PR run supersedes the push run and executes full CI once instead of running twice concurrently.
3. **Given** a failed, cancelled or missing CI push run on `develop` for SHA `X`, **When** the PR triggers CI, **Then** the PR runs full CI.
4. **Given** a PR from a fork or from a branch other than `develop`, **When** CI triggers, **Then** reuse is not attempted and the PR runs normal classification/full CI.
5. **Given** a docs/spec-only PR, **When** CI triggers, **Then** it still uses the conservative docs-only fast path with only repository script/documentation checks.

### User Story 3 - Release matrix follows CI sequentially and reuses the tested frontend (Priority: P1)

When CI finishes successfully on a `main` push, the Release workflow starts the desktop, Android and SBOM matrix for that exact commit. The matrix reuses the frontend artifacts built by CI instead of rebuilding them, and a failed/cancelled CI run never starts a release matrix. Tag pushes remain publish-only and reuse the verified main matrix artifacts.

**Why this priority**: Eliminates concurrent duplicate CI/release builds on `main` and guarantees that release artifacts come from a commit whose CI passed.

**Independent Test**: Push/merge to `main`; observe CI runs first, then one Release run triggered from that CI run with its matrix downloading the CI frontend artifacts. Confirm no frontend rebuild occurs in the Release run. Separately push a `v*` tag and confirm only provenance and publish jobs run.

**Acceptance Scenarios**:

1. **Given** a successful CI push run on `main` for SHA `X`, **When** CI completes, **Then** one Release run starts for SHA `X`, checks out `X`, and builds the full matrix with the CI frontend artifacts.
2. **Given** a failed or cancelled CI run on `main`, **When** CI completes, **Then** no Release build jobs run.
3. **Given** a `v*` tag on a main commit with successful CI and Release matrix artifacts, **When** the tag is pushed, **Then** only `verify-source` and `publish` run and publish restaged artifacts without rebuilding or changing bytes.
4. **Given** a manual non-tag Release dispatch, **When** started on a branch, **Then** the workflow builds its own frontend and full matrix as a rehearsal and never publishes.

### User Story 4 - Safe concurrency isolation through tag publishing (Priority: P2)

Concurrency groups isolate pull requests, branch pushes, manual dispatches, the main release matrix and tag publishing. Superseded PR/branch/main runs cancel automatically, while tag publish runs are never cancelled by newer main builds or another manual dispatch.

**Why this priority**: Cancellation must protect expensive stale builds without breaking release provenance or cancelling an in-flight publish.

**Independent Test**: Start overlapping runs on a PR, on `develop`, on `main`, via dispatch and on a tag; verify only intended runs cancel and tag publishing remains isolated.

**Acceptance Scenarios**:

1. **Given** two pushes to a PR, **When** the second arrives, **Then** the first PR run is cancelled and unrelated branch runs continue.
2. **Given** a newer `main` push while an older Release matrix is running, **When** the newer CI succeeds and its Release run starts, **Then** the older main matrix run is cancelled.
3. **Given** an in-progress tag publish, **When** a main push or manual dispatch starts, **Then** the tag run is not cancelled.
4. **Given** a manual Release dispatch, **When** it starts, **Then** it uses its own concurrency group and cannot cancel the main matrix.

### Edge Cases

- CI API classification call fails or is rate-limited: default to full CI rather than assuming reuse.
- `workflow_run` Release starts after a newer main commit was pushed: it checks out and builds the triggering `head_sha`, and its concurrency group still prevents overlapping main matrices.
- Release matrix retry/manual dispatch: artifacts are scoped to the workflow run; tag provenance accepts only successful main push/workflow-run Release matrices with the complete unexpired artifact set.
- Tag pushed on a commit whose CI or Release matrix was superseded/cancelled: provenance fails with an actionable message; tag must target a main commit whose CI and Release matrix succeeded.
- Manual `workflow_dispatch` on a tag ref builds nothing and never publishes.
- `RELEASE_COMMIT_SHA` override must ensure artifact names use `g<short-sha>` of the triggering commit even when the Actions-provided `GITHUB_SHA` points to the default branch.

## Requirements

- **FR-001 Git-flow CI triggers**: `.github/workflows/ci.yml` runs on pushes to `main` and `develop`, pull requests targeting `main` and `develop` from any git-flow branch (`feature/*`, `bugfix/*`, `release/*`, `hotfix/*`, `develop`), and manual `workflow_dispatch`. Feature/bugfix pushes without a PR do not trigger duplicate push+PR CI; maintainers can dispatch CI manually for unopened branches.
- **FR-002 Stable required checks**: Existing required check names remain on pull requests, including docs-only and reused-`develop` PRs; heavy steps are conditional at step level so jobs still report success.
- **FR-003 Develop-to-main reuse**: A classifier job runs on PR events only; when the PR is same-repository, head ref is `develop`, base ref is `main`, and GitHub Actions API confirms a completed successful `ci.yml` push run on `develop` for the PR head SHA, heavy jobs are skipped with an explicit reuse message. Failed/cancelled/missing/pending runs and API errors fall back to full CI.
- **FR-004 CI concurrency groups**: Same-repository `develop -> main` PR runs and `push develop` runs share one promotion group so an in-flight promotion cannot duplicate the `develop` push run; other PR runs use a PR-number group, branch pushes use a ref group, and manual dispatches use a dispatch ref group; `cancel-in-progress: true`. New PR pushes cancel only the previous run for that PR; new `main`/`develop` pushes cancel their superseded branch push run; dispatch runs cannot cancel PR/branch runs.
- **FR-005 Sequential release pipeline**: `.github/workflows/release.yml` builds the matrix only from a successful CI `workflow_run` on `main` (exact triggering `head_sha`) or non-tag `workflow_dispatch`; it no longer triggers directly on `main` push. Tag pushes trigger only `verify-source` and `publish`. Failed/cancelled CI never starts matrix builds.
- **FR-006 Frontend artifact reuse**: On `workflow_run`, Release matrix jobs download `master-frontend` and `guest-web` from the triggering CI run (`run-id`) with `actions: read`; the lightweight release frontend job does not rebuild. On manual dispatch, the Release workflow builds and uploads its own frontend artifacts. CI frontend artifact retention is sufficient for release reruns (7 days).
- **FR-007 Exact commit identity**: Release checkout uses the triggering `head_sha` for `workflow_run`, and `RELEASE_COMMIT_SHA` drives `just release-suffix` so artifact names use that exact commit's `g<short-sha>`. Tag builds keep using the tag name.
- **FR-008 Release provenance compatibility**: Tag `verify-source` requires tag commit reachable from `origin/main`, a successful `ci.yml` push run on `main` for the exact SHA, and a successful `release.yml` main matrix run for exact SHA/artifacts. It accepts both the new `workflow_run` Release runs and legacy main `push` Release runs, verifies artifact names/unexpired status, and remains pinned to exact SHA.
- **FR-009 Release concurrency isolation**: Main `workflow_run` Release runs use one group with `cancel-in-progress: true` so a newer main commit cancels a stale matrix once its CI succeeds; non-tag manual dispatches use separate dispatch-ref groups and cancel superseded dispatches; tag runs use per-tag groups with `cancel-in-progress: false` so publishing is never cancelled by main/dispatch activity.
- **FR-010 Job hygiene**: CI and Release jobs declare bounded `timeout-minutes`, preserve matrix `fail-fast: false`, keep least-privilege permissions (`contents: read`, `actions: read`; `publish` adds `contents: write`), and continue to call `just` for project commands.
- **FR-011 Helper scripts and tests**: `scripts/release-suffix.sh` accepts `RELEASE_COMMIT_SHA` override for non-tag runs. CI path classification is extracted into a testable helper script (`scripts/ci-classify-changes.sh` or equivalent). Root script tests cover classification/reuse identity rules and release suffix behavior and run through `just test-js`.
- **FR-012 Documentation**: `docs/developer/release-ci.md` documents git-flow branch coverage, trigger table, concurrency groups/cancellation policy, develop→main reuse, workflow_run release sequencing, frontend artifact reuse, tag provenance, manual rehearsal and `RELEASE_COMMIT_SHA`. `docs/developer/spec-kit.md` lists spec 027. Documentation checks pass without local paths/secrets.

## Decisions and Assumptions

- **Git-flow branch coverage**: Feature/bugfix/release/hotfix pushes without a PR stay quiet; opening a PR to `develop`/`main` runs CI, and `workflow_dispatch` covers pre-PR validation. This avoids duplicate push+PR runs on short-lived branches.
- **Develop→main reuse**: Reuse is limited to same-repository `develop -> main` PRs with an API-verified successful push run for the exact head SHA. This preserves required check reporting on the promotion PR without rebuilding identical code.
- **Sequential Release via `workflow_run`**: Release matrix starts only after CI succeeds on `main`, removing concurrent duplicate frontend/Tauri/Rust work and guaranteeing release artifacts are built from a CI-validated commit. The trade-off is that release artifacts appear after CI rather than in parallel with it.
- **CI frontend artifact reuse**: Release `workflow_run` consumes the CI run's frontend artifacts instead of building again; manual Release dispatch remains self-contained and builds its own frontend.
- **Legacy tag provenance**: `verify-source` accepts both `workflow_run` and `push` successful Release main runs so tags can still be cut for main commits built before this workflow change, while always verifying exact commit and complete artifact set.
- **Superseded main runs**: Newer main pushes cancel superseded CI/Release runs. Tags must target a main commit whose CI and Release matrix completed successfully; cancelled/superseded commits fail provenance with guidance.
- **Version pins**: No new third-party tool is introduced. Existing pinned actions and `actionlint` 1.7.7 remain.
