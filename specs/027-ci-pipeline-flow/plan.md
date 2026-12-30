# Implementation Plan: Git-Flow CI Pipeline, Concurrency and Deduplication

**Branch**: `feature/027-ci-pipeline-flow` | **Date**: 2026-12-30 |
**Spec**: [spec.md](spec.md)

## Technical Context

- **Workflows**: `.github/workflows/ci.yml` currently triggers on `push` `[main, develop]` and
  `pull_request` `[main, develop]`, with concurrency `ci-${{ github.event.pull_request.number || github.ref }}`
  and `cancel-in-progress: true`. `.github/workflows/release.yml` triggers on `push` `main`,
  `push` tags `v*` and `workflow_dispatch`, with concurrency `release-${{ github.ref }}`
  and `cancel-in-progress: false`.
- **Observed duplication**: A merge into `develop` runs CI for `push develop`; opening
  `develop -> main` on the same SHA starts a second CI run under the PR number group.
  On `main`, CI and the Release matrix start concurrently and both build the frontend
  (and compile Tauri/Rust on overlapping targets).
- **Release provenance**: `verify-source` on tags checks tag ancestry on `origin/main`,
  a successful `ci.yml` push run on `main` for the exact SHA, and a successful
  `release.yml` main run with the nine expected artifact names unexpired. `publish`
  downloads those artifacts, restages suffixes, assembles and publishes.
- **Artifacts**: CI uploads `master-frontend` and `guest-web` with 1-day retention;
  Release main matrix uploads target artifacts with 30-day retention. Tag publish uses
  `actions/download-artifact` with `run-id`.
- **Scripts**: `scripts/release-suffix.sh` uses tag name or `g${GITHUB_SHA:0:7}`;
  it needs an explicit commit override for `workflow_run` events. Root `pnpm test`
  currently runs only `scripts/funding.test.mjs`.
- **Documentation**: `docs/developer/release-ci.md` describes the current triggers and
  flow. `docs/developer/spec-kit.md` lists feature specs.

## Design

### 1. CI triggers, concurrency and classification

`.github/workflows/ci.yml`:

- Triggers:
  - `push.branches: [main, develop]`
  - `pull_request.branches: [main, develop]`
  - `workflow_dispatch`
- Workflow-level permissions add `actions: read` (still read-only) so the classifier
  can query workflow runs with `github.token`.
- Top-level concurrency:
  ```yaml
  concurrency:
    group: >-
      ${{ ((github.event_name == 'push' && github.ref == 'refs/heads/develop')
            || (github.event_name == 'pull_request'
              && github.event.pull_request.head.repo.full_name == github.repository
              && github.event.pull_request.head.ref == 'develop'
              && github.base_ref == 'main'))
          && 'ci-promote-develop'
          || github.event_name == 'pull_request' && format('ci-pr-{0}', github.event.pull_request.number)
          || github.event_name == 'workflow_dispatch' && format('ci-dispatch-{0}', github.ref)
          || format('ci-ref-{0}', github.ref) }}
    cancel-in-progress: true
  ```
  Same-repository `develop -> main` promotion PRs and `develop` pushes share
  `ci-promote-develop`: if the PR opens while push CI is running, the PR run supersedes
  the push run and executes full CI once; if the push already succeeded, the PR skips
  heavy work via reuse. Other PR runs cancel only the same PR; branch pushes cancel the
  same branch push; manual dispatches are isolated by ref.
- Extract docs-only path classification into `scripts/ci-classify-changes.sh` with a
  pure CLI (`--docs-only <paths...>` prints `true|false`). Keep the conservative
  allowlist: `docs/**` excluding `docs/website/**`, `specs/**`, root `*.md`. Empty
  list, non-PR events and any other path are full CI.
- Extend the `changes` job:
  - Outputs `run_heavy`, `docs_only`, `reuse_ci`.
  - On PR, check docs-only using the helper.
  - If not docs-only, same-repository PR head ref `develop`, base ref `main`, call
    `gh api repos/${REPO}/actions/workflows/ci.yml/runs?event=push&branch=develop&head_sha=${HEAD_SHA}&status=completed&per_page=20`
    and require a run with `head_sha == HEAD_SHA`, `event == push`, `head_branch == develop`,
    `status == completed`, `conclusion == success`. On success and not docs-only, set
    `reuse_ci=true`. Any API failure logs a warning and falls back to full CI.
  - `run_heavy = docs_only != true && reuse_ci != true`; `push` and dispatch events are
    always full CI.
- Update `web`, `rust`, `js` and `tauri` heavy step conditions to
  `needs.changes.outputs.run_heavy == 'true'`. Keep the three required check job names
  and step-level skip so jobs succeed on docs-only and reused PRs. Add explicit skip
  notices for docs-only and reused runs. `js` keeps its docs-only fast checks
  (`check-scripts`, `check-docs`).
- Add `timeout-minutes` (changes 10, web 15, rust 30, js 15, tauri 30). Increase CI
  frontend artifact retention to 7 days for release workflow_run reuse.

### 2. Release workflow sequencing and artifact reuse

`.github/workflows/release.yml`:

- Triggers:
  ```yaml
  on:
    workflow_run:
      workflows: [CI]
      types: [completed]
      branches: [main]
    push:
      tags: ["v*"]
    workflow_dispatch:
  ```
- Top-level permissions:
  ```yaml
  permissions:
    contents: read
    actions: read
  ```
  `publish` explicitly adds `contents: write` and `actions: read`.
- Top-level env adds
  `RELEASE_COMMIT_SHA: ${{ github.event.workflow_run.head_sha || github.sha }}`.
- Concurrency:
  ```yaml
  concurrency:
    group: >-
      ${{ github.event_name == 'workflow_run' && 'release-main'
          || (github.event_name == 'push' && startsWith(github.ref, 'refs/tags/')) && format('release-tag-{0}', github.ref_name)
          || format('release-dispatch-{0}', github.ref) }}
    cancel-in-progress: ${{ github.event_name != 'push' }}
  ```
  Main workflow_run matrix runs cancel superseded main matrices; manual dispatches
  cancel their own ref runs; tag publish runs never cancel.
- Define a build condition used by frontend/desktop/android/sbom:
  ```yaml
  if: >-
    ${{
      (github.event_name == 'workflow_run'
        && github.event.workflow_run.conclusion == 'success'
        && github.event.workflow_run.event == 'push'
        && github.event.workflow_run.head_branch == 'main')
      || (github.event_name == 'workflow_dispatch' && !startsWith(github.ref, 'refs/tags/'))
    }}
  ```
- Checkout ref for build jobs:
  `ref: ${{ github.event.workflow_run.head_sha || github.sha }}` so workflow_run
  builds the exact triggering commit.
- `frontend` job:
  - On `workflow_dispatch`: build web once and upload `master-frontend-release` /
    `guest-web-release` (retention 1 day).
  - On `workflow_run`: lightweight job (no checkout/build) logging reuse of the triggering
    CI run id, keeping `needs: frontend` stable for matrix jobs.
- Desktop/android matrix download steps:
  - On `workflow_run`: download `master-frontend` and `guest-web` from
    `run-id: ${{ github.event.workflow_run.id }}` with `github-token: ${{ github.token }}`
    into `apps/master/build` and `build/guest`.
  - On non-`workflow_run`: download `master-frontend-release` / `guest-web-release`
    from the current run.
- Size-report artifact names use `${{ env.RELEASE_COMMIT_SHA }}` instead of
  `github.sha` so provenance stays tied to the triggering commit.
- Add `timeout-minutes` (frontend 15, desktop 90, android 120, sbom 15, verify-source 15,
  publish 30).
- `verify-source` (tag-only):
  - Keep ancestry check against `origin/main` and successful CI push run lookup for exact
    `source_sha` on `main`.
  - Query Release workflow runs on `main` for exact SHA, accepting successful
    `event` in `workflow_run` or legacy `push`, excluding current run and verifying all
    expected artifact names are present, unexpired and non-empty.
  - Export `source_run_id`, `source_suffix`, `source_sha`, `tag_suffix` unchanged.
- `publish` keeps downloading from verified `source_run_id`, restaging suffix to tag,
  assembling/verifying/publishing; no rebuild on tags.

### 3. Commit identity script

Update `scripts/release-suffix.sh`:

- Tag refs (`GITHUB_REF_TYPE=tag`, non-empty `GITHUB_REF_NAME`) print tag name.
- Otherwise use `RELEASE_COMMIT_SHA` if non-empty, else `GITHUB_SHA`, else
  `git rev-parse HEAD`, and print `g<first 7 chars>`.
- Validate non-tag SHA has at least 7 hex characters? Keep simple `[0-9a-f]` guard to
  fail clearly on malformed override. Existing behavior for basic calls preserved.

### 4. Helper tests

- Add `scripts/ci-classify-changes.sh` (POSIX bash) implementing docs-only path
  allowlist; print `true` or `false`.
- Add `scripts/ci-workflow.test.mjs` using `node:test`/`node:assert` and
  `child_process.execFileSync` to test:
  - docs-only classification: docs/**, specs/**, root Markdown vs code, scripts,
    workflows, manifests, `docs/website/**`, empty list;
  - `release-suffix.sh`: tag name, `GITHUB_SHA`, `RELEASE_COMMIT_SHA` override precedence,
    malformed override failure.
- Update root `package.json` test script to run both `scripts/funding.test.mjs` and
  `scripts/ci-workflow.test.mjs`. Existing JS workspace tests remain unchanged.
- Optionally keep workflow static invariants in docs/actionlint; no fragile YAML grep
  tests.

### 5. Documentation

- Rewrite/update `docs/developer/release-ci.md`:
  - Git-flow trigger matrix for feature/bugfix/release/hotfix PRs, develop/main
    pushes, workflow_dispatch, tags.
  - Concurrency groups/cancellation table.
  - Develop→main reuse behavior and fallback conditions.
  - CI → workflow_run Release sequencing, frontend artifact reuse (CI retention 7 days),
    exact SHA checkout and `RELEASE_COMMIT_SHA`.
  - Tag provenance acceptance of `workflow_run` and legacy `push` matrices, 30-day
    retention, failure guidance, manual rehearsal semantics.
  - Job timeouts/permissions.
- Add spec 027 row to `docs/developer/spec-kit.md`.
- Do not rewrite merged historical specs 019/026.

### 6. Validation

- Run sequentially through `just` with niced/flocked environment:
  `just dev-fmt` (if JS formatting changed), `just check-scripts`, `just test-js`,
  `just check-js`, `just check-docs`, `just check-workflows`, `just build-web` /
  `just check-web-build` if frontend untouched not needed; eventually `just check-all`
  and `just test-all` before commit if time allows (workflow/script changes only but
  root package test changed).
- Validate helper scripts manually: `scripts/release-suffix.sh` with tag and
  `RELEASE_COMMIT_SHA`, classifier fixtures.
- Actionlint verifies workflow YAML/shell snippets. Remote CI on the feature PR
  validates concurrency/dedup for normal PR; after merge to develop/main, validate
  develop→main reuse and workflow_run Release matrix, then tag publish.

## Risks and Mitigations

- **workflow_run Release API `head_sha` mismatch**: Matrix checkout explicitly uses
  `workflow_run.head_sha`; `RELEASE_COMMIT_SHA` drives artifact suffixes. Tag publish
  restage verifies exact source suffix/commit and assemble verifies SHAs, failing
  loudly on mismatch.
- **Cross-run artifact download permissions/expiry**: Release workflow sets
  `actions: read`, uses `github-token`, and CI keeps frontend artifacts 7 days. Manual
  dispatch rebuilds its own frontend; tag publish uses 30-day matrix artifacts.
- **Reuse hiding a failed validation**: Reuse only occurs when API confirms a successful
  completed `push` CI run on `develop` for exact head SHA; any doubt falls back to full
  CI, and check names remain reported.
- **Required check jobs skipped**: Heavy steps are conditional, jobs always run and
  print explicit skip/reuse notices so required names stay green.
- **Cancelling a publish**: Tag runs use their own concurrency group with
  `cancel-in-progress: false`, isolated from main workflow_run and dispatch groups.
- **Superseded main commit tagged later**: Tag provenance fails with actionable
  missing-run guidance; latest main commit CI + Release matrix should be green first.

## Phases

1. Helper scripts/tests and `release-suffix` override.
2. CI workflow triggers, concurrency, classifier/reuse and timeouts.
3. Release workflow workflow_run sequencing, artifact reuse, concurrency, exact SHA and
   provenance update.
4. Documentation and Spec Kit updates.
5. Local validation and remote pipeline verification.
