# Contributing to Party Player

Thanks for helping improve Party Player. The project is open source under
AGPL-3.0-or-later and welcomes bug reports, documentation improvements, tests and
well-scoped features.

## Before you start

- Read the [Code of Conduct](CODE_OF_CONDUCT.md) and [Security Policy](SECURITY.md).
- Read the project [constitution](.specify/memory/constitution.md).
- For usage questions, start with the [user guides](docs/users/) or the
  [GitHub Wiki](https://github.com/oOpen/party-player/wiki).
- For an installation or troubleshooting issue, check the
  [FAQ](docs/users/faq.md) and existing issues first.

## Spec Kit is mandatory

Party Player uses Spec Kit for every feature. Do not open a feature pull request without
specification artifacts:

1. Open an issue or start a feature branch from `develop`.
2. Run the Spec Kit workflow in OpenCode:
   `speckit.specify` -> `speckit.plan` -> `speckit.tasks` -> `speckit.implement` ->
   `speckit.converge`.
3. Keep `spec.md`, `plan.md` and `tasks.md` under `specs/<id>-<slug>/`.
4. Keep specs, plans and tasks in English and update them when scope changes.

Small bug fixes, documentation-only changes and dependency maintenance are exempt from a
new feature spec, but must still follow the code, testing and review requirements below.

See [docs/developer/spec-kit.md](docs/developer/spec-kit.md) for the detailed workflow.

## Development workflow

1. Fork or clone the repository and install prerequisites described in
   [docs/developer/setup.md](docs/developer/setup.md).
2. Create a branch from `develop` using git-flow naming:
   `feature/<id>-<slug>`, `bugfix/<slug>`, `release/<version>` or `hotfix/<slug>`.
3. Use the root [`justfile`](justfile) as the single entry point for all commands.
   Run `just --list` to discover recipes.
4. Keep commits focused, in English and in Conventional Commits format
   (`feat:`, `fix:`, `docs:`, `test:`, `chore:`, `refactor:`, `ci:`).
5. Open a pull request against `develop` with the pull request template completed.

Useful commands:

```bash
just env-doctor      # check host prerequisites
just check-all       # formatting, lint, docs, versions and offline tests
just test-all        # all offline Rust and JavaScript tests
just dev-native      # run the Tauri Master with Vite HMR
just build-web       # build the SvelteKit frontend
```

Do not call `cargo`, `pnpm`, `node` or low-level build scripts directly as a workflow
entry point; add or adjust a `just` recipe instead.

## Quality and review expectations

- CI must pass on your pull request.
- Run `just check-all` locally before pushing.
- Add or update tests for behavior changes. Audio/DSP changes need offline golden-render
  coverage; protocol changes need contract tests.
- Update user and developer docs when behavior or commands change.
- Update `specs/` artifacts and `docs/` together.
- Keep user documentation free of internal crate names, implementation details and local
  paths.
- Do not commit secrets, signing keys or private signing-key paths.
- For UI changes, include before/after screenshots in the pull request.

## Releases and dependency updates

Release workflow, artifact naming and signing policy are documented in
[docs/developer/release-ci.md](docs/developer/release-ci.md). Maintainers publish tags
and GitHub releases manually.

Dependabot proposes weekly maintenance pull requests against `develop`. They must pass
CI before merge and are not auto-merged. A dependency bump that requires functional
changes needs a Spec Kit spec like any other feature.

## Documentation and Wiki

- User guides live in `docs/users/`; developer guides live in `docs/developer/`.
- The GitHub Wiki is generated from `docs/users/`, `CONTRIBUTING.md` and
  `docs/wiki/Home.md`. Edit those sources, then run `just docs-wiki-sync` (maintainers).
- Run `just check-docs` to validate links and prevent forbidden local-path or secret
  references.

## Reporting bugs and security issues

- Bugs and feature requests: use the GitHub issue forms.
- Security vulnerabilities: follow [SECURITY.md](SECURITY.md); do not open a public issue.
- Community standards: see [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
