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
- Small bug fixes or documentation-only changes may use a lighter spec/decision note
  when appropriate, but must remain traceable.
- Do not silently change merged/historical specs; record new behavior in a new spec or
  decision note.
- Automated dependency-maintenance PRs from Dependabot do not need a new spec unless
  they require functional or code adaptation.

## Git workflow

- Follow git-flow: `main` holds releases, `develop` integrates features, work happens
  on `feature/<id>-<slug>`, `bugfix/*`, `release/*` or `hotfix/*`.
- Use Conventional Commits in English, small and focused.
- Merge with `--no-ff` after CI is green; keep the working tree clean and preserve
  unrelated local changes.
- Never rewrite Git history, force-push, delete branches/worktrees, create tags or
  publish releases without an explicit human request.
- Preserve unrelated local changes, especially untracked website work.
- Never commit secrets, passwords, private keys, keystores, local paths or generated
  local files.

## Workdir and worktree isolation

- For parallel agents, use isolated Git worktrees/workdirs or strictly disjoint file
  ownership. Never let multiple agents edit the same files or share an uncoordinated
  working directory.
- Prefer a dedicated worktree outside the primary working directory for isolated tasks;
  keep all changes scoped to the assigned branch/workdir and preserve unrelated untracked
  files.
- Do not clean, delete or reset a worktree/branch unless explicitly requested. The lead
  agent owns integration and resolves conflicts.
- Keep temporary artifacts in the project's approved temporary location, not in tracked
  files or source directories.

## Single entry point: justfile

- Every project action goes through the root `justfile`; discover recipes with
  `just --list` (recipes are grouped and prefixed by theme: `env-*`, `dev-*`,
  `check-*`, `test-*`, `build-*`, `assets-*`, `release-*`, `gh-*`, `git-*`,
  `clean-*`, `docs-*`).
- Do not bypass it with direct compiler, package-manager, test, build, lint or raw
  script commands (for example direct `cargo`, `pnpm`, `node` build/test commands).
  Use an existing recipe or add one so local validation and CI share the same commands.
- Workflows orchestrate GitHub-specific setup (checkout, toolchains, caches, secrets,
  artifact upload/download) but call `just` for every project command.
- Recipes that need Rust/Tauri load `scripts/host-env.sh` automatically.
- Run full check/test recipes (`just check-all` then `just test-all`) sequentially
  through `just` before declaring work complete.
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

## Parallel work and validation

- Use parallel subagents for independent work (exploration, audits, reviews and edits on
  disjoint files) and maximize safe parallelism without overlapping file ownership.
- Subagents do not run builds, tests, clippy, cargo, pnpm or raw build scripts unless
  explicitly asked; they implement/review only their assigned files and report back.
- The lead agent owns integration and runs all local checks/builds/tests sequentially, one
  command at a time, through the `justfile` (`just`), under a shared lock file with
  lowered process priority and bounded parallelism where supported (`nice -n 19` and
  bounded Rust jobs/threads as documented in `docs/developer/testing.md`). Never run
  concurrent cargo builds/tests or concurrent test/build commands.
- Local checks/builds/tests are strictly single-flight and low priority: use a shared lock
  file and lower the process priority. Bound compiler/test parallelism where the toolchain
  supports it. Remote CI may run jobs in parallel.
- Run the full check recipe (`just check-all`) first, then the full test recipe
  (`just test-all`), sequentially through `just`, before declaring work complete.

## Definition of done

- Relevant `just` checks and tests pass sequentially (lead-owned local validation; see
  `docs/developer/testing.md`).
- Spec Kit artifacts and docs are updated.
- No secrets, local paths, obsolete references or unrelated changes were introduced.
- Report what changed, what was validated and any known limitations.
