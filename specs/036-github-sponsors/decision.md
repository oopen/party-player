# Decision Note: Enable GitHub Sponsors (`oopen`)

**Date**: 2026-12-31
**Status**: Implemented locally; secret-backed supporter refresh pending

## Context

The maintainer activated the public GitHub Sponsors profile at
https://github.com/sponsors/oopen and requested that the project expose it.

## Decision

- Enable the `github_sponsors` channel in `apps/master/src/lib/funding/config.json`
  with username `oopen` and URL `https://github.com/sponsors/oopen`.
- Uncomment the matching `github: oopen` declaration in `.github/FUNDING.yml` so
  `just check-funding` parity passes.
- Keep every other funding channel disabled and keep the existing empty
  `supporters.json` / `contributors.json` snapshots.
- The Master Support page now shows the GitHub Sponsors link and support reminders
  become eligible under the existing local policy (grace period, snooze/opt-out,
  playback/party exclusions).

## Supporter list refresh

The weekly/manual `Funding supporters` workflow queries GitHub Sponsors only when the
repository secret `FUNDING_SPONSORS_TOKEN` is configured with read access to the
maintainer's public sponsorships. Until that secret exists, the workflow skips GitHub
Sponsors with a warning and preserves the empty snapshot; no private sponsorship data,
amounts or emails are ever stored.

## Validation

- `just check-funding`
- `just test-js` / `just check-js`
- `just check-docs`, `just docs-wiki-build`
- `just check-all` and `just test-all` (bounded, sequential)
- 2026-12-31 validation on Fossibot (build `g0fd4ba2`): Support page shows the GitHub
  Sponsors channel (`oopen`) with its external-link action.
