# Feature Specification: Documentation Cleanup, Community Readiness and `just` Entry Point

**Feature Branch**: `feature/010-docs-community-tooling`

**Created**: 2026-12-28

**Status**: Implemented

**Input**: Clean obsolete documentation, split user/developer docs, add GitHub Wiki and
community files, enable Dependabot, and make the `justfile` the single entry point for
local development, CI, release builds and maintenance actions.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Find clear product and user guides (Priority: P1)

A new user lands on the repository and quickly sees what Party Player does, downloads a
build, and finds installation, host, guest, update and FAQ guides without internal
jargon. Contributors find a separate, current developer documentation set.

**Why this priority**: The public repository must be understandable and welcoming before
community contributions can scale.

### User Story 2 - Use one command interface everywhere (Priority: P1)

A developer or workflow maintainer runs `just --list` to discover all actions. Local
checks, builds, CI jobs, release assembly and branch cleanup all go through prefixed,
grouped recipes; Rust recipes automatically resolve host ALSA metadata.

**Why this priority**: A single entry point prevents command drift between local and CI
and keeps contributor onboarding simple.

### User Story 3 - Contribute with Spec Kit and community standards (Priority: P1)

A contributor reads `CONTRIBUTING.md`, `AGENTS.md`, the issue/PR templates and the Spec
Kit guide, opens a spec-driven branch, runs `just check-all`, and gets community/security
support through standard GitHub files.

**Why this priority**: Spec Kit is mandatory and the project needs clear public community
and security processes.

### User Story 4 - Keep the public project clean (Priority: P2)

Maintainers use Dependabot for grouped dependency updates, keep the Wiki generated from
repository docs, clean merged branches and ensure no local signing paths or secrets are
committed.

**Why this priority**: Public supply-chain hygiene and documentation accuracy reduce
maintenance risk.

## Requirements

- **FR-001 Documentation split**: user docs under `docs/users/`, developer docs under
  `docs/developer/`, short product-oriented README, docs index, no obsolete handoff or
  research dumps in the active tree.
- **FR-002 Wiki mirror**: generate GitHub Wiki pages from canonical repository docs via
  `just docs-wiki-build` / `just docs-wiki-sync`, with link rewriting and forbidden
  content checks.
- **FR-003 Unique entry point**: rewrite `justfile` with grouped, prefixed recipes for
  `env-*`, `dev-*`, `check-*`, `test-*`, `build-*`, `assets-*`, `release-*`, `gh-*`,
  `git-*`, `clean-*`, `docs-*`; workflows call only `just` recipes for project actions.
- **FR-004 Host environment**: Rust/Tauri recipes load `scripts/host-env.sh`
  automatically, fixing ALSA bootstrap failures in `just` checks.
- **FR-005 Agent rules**: root `AGENTS.md` documents project rules for coding agents,
  including mandatory Spec Kit, `just`, secrets and documentation rules.
- **FR-006 Community files**: `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`,
  `SUPPORT.md`, issue forms, PR template and `AGENTS.md`.
- **FR-007 Dependabot**: enable Cargo, npm/pnpm workspace and GitHub Actions weekly
  updates targeting `develop`, grouped minor/patch; document security update settings.
- **FR-008 Release tooling**: move desktop/Android build/stage/SBOM/assemble/publish/site
  steps behind `just` recipes; add version consistency/bump checks, release verification
  and script syntax checks.
- **FR-009 Security guard**: `just check-docs` rejects local paths, private signing-key
  repository references, private key blocks and hardcoded signing passwords in tracked
  files and Wiki staging.
- **FR-010 Repository hygiene**: `.gitattributes`, ignore `docs/website/` and build
  staging, clean merged branches, keep `docs/website/` untracked.

## Success Criteria

- `just --list` shows grouped recipes and `just check-all` passes locally.
- `just build-web` and `just build-tauri-debug` pass.
- `just check-docs` passes with no forbidden paths/secrets and no broken links.
- `just docs-wiki-build` produces a valid Wiki mirror.
- CI and release workflows call `just` recipes and maintain existing artifact matrix and
  signing behavior.
- Dependabot configuration is valid and targets `develop`; repository security settings
  are enabled where credentials allow.

## Out of Scope

- Rewriting old Git history (only the current tree and future commits are cleaned).
- Apple builds or new runtime features.
- Auto-merging Dependabot PRs.
