# Tasks: Documentation, Community Readiness and `just`

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

- [x] T001 Remove obsolete handoff, M0, research, old ADR and superseded architecture docs
      from the active tree; keep Spec Kit records and untouched `docs/website/`.
- [x] T002 Write user guides under `docs/users/`, developer guides under
      `docs/developer/`, docs index and product-oriented README with tracked screenshots.
- [x] T003 Add Wiki home template and generation/sync script with link rewriting and
      forbidden-content checks.
- [x] T004 Add `AGENTS.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`,
      `SUPPORT.md`, issue forms and PR template.
- [x] T005 Add `.github/dependabot.yml` for Cargo, npm/pnpm and GitHub Actions targeting
      `develop`, plus repository security documentation.
- [x] T006 Rewrite `justfile` with grouped, prefixed recipes as the unique project entry
      point and automatic host-env loading.
- [x] T007 Add release/setup/version/docs/branch scripts and wire them through `just`.
- [x] T008 Rewrite CI and release workflows to route project commands through `just`.
- [x] T009 Add `.gitattributes`, ignore `docs/website/`/staging, and clean merged branches.
- [x] T010 Add Spec Kit records for 009 and 010 and document mandatory workflow.
- [x] T011 Run full local validation and enable supported GitHub repository, security
      and discussion settings.
- [ ] T012 Create the first GitHub Wiki page in the GitHub UI, then run
      `just docs-wiki-sync` to publish the generated mirror.
