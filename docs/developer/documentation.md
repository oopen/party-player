# Documentation

Documentation is canonical in this repository and reviewed with code changes. It is
split by audience so users never need crate names or build details, and contributors
can find technical references quickly.

## Layout

- `README.md` — short product-oriented landing page (features, screenshots, downloads,
  links).
- `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `SUPPORT.md` — community and
  contribution policies.
- `AGENTS.md` — concise operational contract for coding agents.
- `docs/README.md` — documentation index split into users and developers.
- `docs/users/` — installation, host guide, guest guide, updates, FAQ, support.
- `docs/developer/` — setup, Spec Kit, architecture, playback/Auto-DJ, build, testing,
  updates, funding, release/CI, troubleshooting and this guide.
- `docs/wiki/Home.md` — template for the GitHub Wiki home page.
- `docs/assets/screenshots/` — lightweight tracked screenshots used in README/Wiki.

`docs/website/` is intentionally untracked/ignored local staging for the separate
website repository session. Do not commit it or use it as a documentation source.

## Writing rules

- Write in English.
- Keep user docs free of internal crate names, local paths, secrets and implementation
  details.
- Link to existing files with relative Markdown links. Do not link to removed handoff,
  M0-gate, research or old architecture documents.
- Never commit a path to a private signing-key repository or any signing secret. Use
  generic wording and secret names only.
- Prefer links to canonical documents over copying large sections.
- Update specs and docs together when behavior changes.

## GitHub Wiki mirror

The Wiki is generated from:

- `docs/users/*.md` -> `Installation`, `Host-Guide`, `Guest-Guide`, `Updates`, `FAQ`,
  `Support`;
- `CONTRIBUTING.md` -> `Contributing`;
- `docs/wiki/Home.md` -> `Home`;
- plus generated `_Sidebar.md` and `_Footer.md`.

Commands:

```bash
just docs-wiki-build   # build build/wiki/ and validate links/content
just docs-wiki-sync    # check docs, build, clone and push to the Wiki remote
```

Links inside generated pages are rewritten: user-page links become Wiki page links;
repository asset links become raw GitHub URLs; other repository links become GitHub blob
URLs. The sync script fails if a source link is broken or forbidden content appears.
GitHub only creates the Wiki git repository after the first page exists; create one page
in the GitHub UI once if cloning the Wiki remote fails.

## Validation

```bash
just check-docs
just check-scripts
```

`just check-docs` scans tracked and untracked non-ignored files for forbidden local
paths, private-key repository references, private key blocks and hardcoded signing
passwords. It also checks relative Markdown links and heading anchors. CI runs
`just check-docs` in the JavaScript job, and `just check-all` includes it.

When adding a new user guide, update:

1. the page under `docs/users/`;
2. `docs/users/` links/index if needed;
3. `scripts/sync-wiki.mjs` source/page mapping;
4. the sidebar in `scripts/sync-wiki.mjs`;
5. `docs/README.md`;
6. run `just docs-wiki-build`.
