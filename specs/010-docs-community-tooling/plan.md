# Implementation Plan: Documentation, Community Readiness and `just`

**Branch**: `feature/010-docs-community-tooling` | **Date**: 2026-12-28 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Repository: Rust workspace + Tauri/SvelteKit Master + pnpm workspace.
- Existing automation: GitHub Actions CI and release workflows, Bash/Node build scripts,
  Spec Kit under `.specify/` and `.opencode/commands/`.
- Need: documentation restructure, GitHub community metadata, Dependabot, and a unified
  `justfile` entry point mapping local and CI actions to tested recipes.

## Design

1. Replace stale docs with `docs/users/`, `docs/developer/`, `docs/wiki/Home.md`,
   concise README and tracked lightweight screenshots. Remove obsolete handoff, M0,
   research, old architecture and ADR dumps (Git history preserves them).
2. Add repository community/process files (`AGENTS.md`, `CONTRIBUTING.md`, `SECURITY.md`,
   `CODE_OF_CONDUCT.md`, `SUPPORT.md`, issue forms, PR template) and `.github/dependabot.yml`.
3. Add helper scripts:
   - `check-docs.mjs` for links, forbidden local paths and secrets;
   - `sync-wiki.mjs` for deterministic Wiki generation and optional push;
   - `doctor.sh`, `install-linux-deps.sh`, `keys-env.sh`;
   - version helpers (`check-versions.mjs`, `bump-version.mjs`, `version-lib.mjs`);
   - release helper scripts for suffix/build/stage/assemble/verify/publish/dispatch;
   - `git-branch-prune.sh`.
4. Rewrite `justfile` with grouped/prefixed recipes and automatic host-env loading for
   Rust commands. Add `keys_dir`/`PARTY_KEYS_DIR` with no default.
5. Rewrite CI/release workflows to install `just` and call recipes for all project
   commands while keeping GitHub-specific orchestration, secrets, caches and matrix.
6. Add Spec Kit records for 009 (retrospective updater record) and 010, and document
   Spec Kit as mandatory in contributor/agent documentation.
7. Validate locally, clean merged branches, configure repository security settings where
   credentials allow and publish the Wiki mirror when initialized.

## Validation

- `just --list`, `just check-scripts`, `just check-docs`, `just check-versions`.
- `just check-all`, `just test-all`, `just build-web`, `just build-tauri-debug`.
- `just docs-wiki-build`.
- Review workflows for recipe parity with previous CI/release behavior.

## Risks

- Release workflow changes could break artifact staging or signing; keep job structure
  and expected asset names identical and verify scripts with synthetic fixtures/dry runs.
- Wiki remote may not exist until the first page is created in GitHub.
- Some repository security settings require maintainer/admin API permissions.
