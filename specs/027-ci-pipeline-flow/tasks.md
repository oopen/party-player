# Tasks: Git-Flow CI Pipeline, Concurrency and Deduplication

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (remote pipeline verification pending)

> Execution note: edit only assigned files; validate sequentially through `just` with the
> repository's bounded/niced/flock procedure. Never modify `docs/website/`; no secrets or
> local paths in tracked files.

## Phase 1 - Helper scripts and tests

- [x] T001 Update `scripts/release-suffix.sh` to prefer `RELEASE_COMMIT_SHA` for
  non-tag builds with validation and preserve tag behavior (FR-007, FR-011).
- [x] T002 Add `scripts/ci-classify-changes.sh` implementing the conservative docs-only
  path allowlist (`docs/**` excluding `docs/website/**`, `specs/**`, root `*.md`) with
  `true|false` output (FR-003, FR-011).
- [x] T003 Add `scripts/ci-workflow.test.mjs` covering docs-only classification and
  release-suffix tag/commit/override behavior; update root `package.json` test script to
  run it (FR-011).

## Phase 2 - CI workflow

- [x] T004 Update `.github/workflows/ci.yml` triggers with `workflow_dispatch`, add
  `actions: read`, and use isolated concurrency groups for PR, push ref and dispatch
  with cancellation, including the shared `ci-promote-develop` group for `push develop`
  and same-repository `develop -> main` promotion PRs (FR-001, FR-004).
- [x] T005 Extend the `changes` job to call `scripts/ci-classify-changes.sh` and to
  verify a successful completed `develop` push CI run for same-repository
  `develop -> main` PRs, outputting `run_heavy`, `docs_only`, `reuse_ci` with full-CI
  fallback on API errors (FR-003).
- [x] T006 Gate heavy steps in `web`/`rust`/`js`/`tauri` on `run_heavy`, preserve
  required check names and docs-only fast checks, and add explicit docs/reuse skip
  notices (FR-002, FR-003).
- [x] T007 Add CI job `timeout-minutes` and extend frontend artifact retention to 7 days
  for release workflow_run reuse (FR-006, FR-010).

## Phase 3 - Release workflow

- [x] T008 Update `.github/workflows/release.yml` triggers to CI `workflow_run` on
  `main`, tags `v*` and `workflow_dispatch`; remove direct `main` push trigger (FR-005).
- [x] T009 Add top-level permissions `actions: read`, `RELEASE_COMMIT_SHA`, and
  isolated concurrency groups: cancel stale main workflow_run/dispatch runs, never cancel
  tag runs (FR-008, FR-009).
- [x] T010 Gate build jobs on successful CI workflow_run `main` push or non-tag manual
  dispatch; checkout `workflow_run.head_sha`; make frontend job lightweight on
  workflow_run and self-building on dispatch (FR-005, FR-006, FR-007).
- [x] T011 Reuse CI `master-frontend`/`guest-web` artifacts from `workflow_run.id` in
  matrix jobs; use release artifacts on dispatch; use `RELEASE_COMMIT_SHA` in size
  report artifact names (FR-006, FR-007).
- [x] T012 Update `verify-source` to accept successful exact-SHA Release matrix runs from
  both `workflow_run` and legacy `push` events while preserving CI success and unexpired
  artifact checks (FR-008).
- [x] T013 Add release job `timeout-minutes` and keep publish concurrency isolated
  (FR-009, FR-010).

## Phase 4 - Documentation

- [x] T014 Update `docs/developer/release-ci.md` with git-flow branch coverage,
  trigger/concurrency tables, develop→main reuse, workflow_run release sequencing,
  frontend artifact reuse, exact SHA/`RELEASE_COMMIT_SHA`, provenance and manual
  rehearsal semantics (FR-012).
- [x] T015 Add spec 027 row to `docs/developer/spec-kit.md` (FR-012).

## Phase 5 - Validation and convergence

- [x] T016 Run sequential local validation: `just check-scripts`, `just test-js`,
  `just check-js`, `just check-docs`, `just check-workflows` and relevant broader
  checks; fix failures (FR-011, FR-012).
- [x] T017 Verify helper script fixtures manually, review workflow diff, ensure no
  `docs/website/` changes or secrets/local paths (FR-011, FR-012).
- [ ] T018 Merge to develop/main, verify remote develop→main reuse, workflow_run main
  matrix frontend reuse, and tag publish provenance on next release (FR-001–FR-009).
