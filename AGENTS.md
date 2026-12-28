# Party Player agent instructions

This file is the operational contract for coding agents working in this repository.
Read `CONTRIBUTING.md` for the human contribution workflow and
`.specify/memory/constitution.md` for the non-negotiable product principles.

## Project

Party Player is a local-first, democratic party music player. The Master app is a
Tauri 2 + SvelteKit desktop/mobile application with a Rust workspace for domain,
media, audio, analysis, server, tunnel and updater logic. Guests use a zero-install
web app served by the Master. See `docs/developer/architecture.md`.

## Non-negotiable rules

- The Master is the single authority for party state, media resolution and playback.
  Guests only send validated commands and receive snapshots/events.
- The guest listener must never expose host/admin operations or trust loopback,
  `Host` or forwarding headers.
- Code, comments, commits, documentation, specs and issues are in English.
- Prefer stable releases for tools and dependencies; do not adopt alpha/beta/RC/nightly versions unless explicitly approved and documented in `docs/developer/versions.md`.
- User-facing strings stay externalized and i18n-ready with English as source locale.
- Never commit secrets, passwords, private keys, keystores or local filesystem paths.
- Never write a local path to a private signing-key directory in any tracked file.
  If a local signing recipe needs keys, pass `keys_dir` explicitly as a `just`
  argument or `PARTY_KEYS_DIR` environment variable; never provide a default path.
- Do not modify `docs/website/`; it is local-only and ignored by Git.

## Spec-driven workflow (mandatory)

- Every feature must use Spec Kit: `specify -> plan -> tasks -> implement -> converge`
  with artifacts under `specs/<feature>/` and the commands in `.opencode/commands/`.
- Do not implement a new feature without a spec, plan and task list.
- Keep `.specify/memory/constitution.md` as the source of truth; update it only with a
  documented amendment.
- Update `specs/` and active documentation when behavior changes.
- Automated dependency-maintenance PRs from Dependabot do not need a new spec unless
  they require functional or code adaptation.

## Git workflow

- Follow git-flow: `main` holds releases, `develop` integrates features, work happens
  on `feature/<id>-<slug>`, `bugfix/*`, `release/*` or `hotfix/*`.
- Use Conventional Commits in English, small and focused.
- Merge with `--no-ff` after CI is green; delete finished branches.
- Never rewrite Git history, force-push, delete branches/worktrees, create tags or
  publish releases without an explicit human request.
- Preserve unrelated local changes, especially untracked website work.

## Single entry point: `just`

All project actions go through the root `justfile`. Do not bypass it with direct
`cargo`, `pnpm`, `node` build/test commands or raw build scripts.

- Discover recipes with `just --list`; recipes are grouped and prefixed by theme:
  `env-*`, `dev-*`, `check-*`, `test-*`, `build-*`, `assets-*`, `release-*`,
  `gh-*`, `git-*`, `clean-*`, `docs-*`.
- Run `just check-all` and `just test-all` before declaring work complete.
- Workflows orchestrate GitHub-specific setup (checkout, toolchains, caches, secrets,
  artifact upload/download) but call `just` for every project command.
- Recipes that need Rust/Tauri load `scripts/host-env.sh` automatically.
- Destructive `clean-*` and `git-branch-prune` actions require explicit intent.

## Documentation

- Keep user-facing guides in `docs/users/` and technical guides in `docs/developer/`.
- `docs/README.md` is the documentation index; never recreate obsolete handoff,
  research, M0-gate or old architecture dumps.
- The GitHub Wiki is a generated mirror of `docs/users/`, `CONTRIBUTING.md` and
  `docs/wiki/Home.md`; edit the canonical source and run `just docs-wiki-sync`.
- Keep `README.md` short, product-oriented and aimed at new users.
- Run `just check-docs` after documentation changes. It rejects broken relative links,
  local paths and leaked secret patterns.

## Build and release constraints

- Supported artifacts: Linux amd64/arm64 (binary + AppImage), Windows x64/arm64
  (raw `.exe` + NSIS installer) and four Android ABIs. Do not add Apple builds.
- Release artifacts must be signed where supported, include `.sig` files, `latest.json`,
  release manifest, SBOM and `SHA256SUMS-<suffix>`.
- Signing secrets are injected only through GitHub Actions secrets. Never print,
  copy or commit them.
- Do not create releases, tags or force-push from an agent session unless explicitly
  requested by a maintainer.

## Definition of done

- Relevant `just` checks and tests pass sequentially.
- Spec Kit artifacts and docs are updated.
- No secrets, local paths or obsolete references were introduced.
- Report what changed, what was validated and any known limitations.
