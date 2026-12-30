# Implementation Plan: Funding, Support and Contributors

**Branch**: `feature/019-roadmap` | **Date**: 2026-12-29 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Master frontend: SvelteKit static SPA under `apps/master/src/` (`routes/+page.svelte`,
  `lib/api.ts`, `lib/components/`), with external links, Settings, notifications and
  workspace navigation already in the Master; strings must remain externalized/i18n-ready
  and accessible.
- Master backend: Tauri 2 shell in `apps/master/src-tauri/src/lib.rs` holding
  `AppSettings`, `persist_settings`, existing `settings.json` loading/roundtrip tests and
  Tauri command registration.
- Repository automation: GitHub Actions in `.github/workflows/` call `just` recipes;
  Node scripts live in `scripts/`; `justfile` provides grouped `check-*` recipes;
  `scripts/check-docs.mjs` scans tracked text for links, paths and secrets;
  `scripts/sync-wiki.mjs` mirrors canonical docs into the Wiki.
- Funding platforms: GitHub FUNDING.yml supports `github`, `ko_fi`, `liberapay`,
  `open_collective`, `patreon`, `buy_me_a_coffee`, `custom`. GitHub Sponsors GraphQL needs
  an authenticated maintainer token (secret only in CI). Ko-fi public API is webhook-only.
  Liberapay exposes public JSON (`/{username}/public.json` and
  `/{username}/patrons/public.json`) without a full stability guarantee. Open Collective
  has a public GraphQL API.
- Trust boundary: no funding data, network calls, secrets or reminder logic may enter the
  guest listener, guest UI, party screen or party state snapshots.

## Design

1. **Channel config and validation**
   - Add `.github/FUNDING.yml` with the configured primary channels and commented
     placeholders for Open Collective/Buy Me a Coffee/custom until maintainers supply
     accounts. Do not invent usernames or dead URLs.
   - Add a single canonical app config at `apps/master/src/lib/funding/config.json`
     (public, no secrets) with `schema_version` and channel entries carrying `id`,
     optional `username` and `url` (null/absent until configured). Allowed IDs:
     `github_sponsors`, `ko_fi`, `liberapay`, optional `open_collective`,
     `buy_me_a_coffee`. Validate URLs are HTTPS on expected provider hosts (GitHub
     Sponsors/`github.com/sponsors`, `ko-fi.com`, `liberapay.com`,
     `opencollective.com`, `buymeacoffee.com`).
   - Add `scripts/check-funding.mjs` and a `just check-funding` recipe (also invoked from
     `just check-scripts` or `just check-all`) to reject placeholder strings, non-HTTPS
     or non-allowlisted URLs, malformed JSON, schema/privacy violations and practical
     mismatches between configured channels in `FUNDING.yml` and app config. An empty
     channel set is valid while accounts are pending.
   - Add `apps/master/src/lib/funding/contributors.json` as a tracked, curated public list
     (`name`, optional `url`, optional `role`, no emails) maintained by maintainers with
     opt-out/removal documented.

2. **Public supporter data pipeline**
   - Add `apps/master/src/lib/funding/supporters.json` as the committed, public,
     generated snapshot embedded by the frontend. Schema (versioned) includes
     `schema_version`, `updated_at` (only changes when data changes) and deterministic
     arrays of supporters: `{ platform, name, url? }`; only public/opt-in supporters,
     no amounts/emails/payment IDs/private fields.
   - Add `scripts/update-supporters.mjs`:
     - **GitHub Sponsors**: GraphQL query with token from an Actions secret (e.g.
       `FUNDING_SPONSORS_TOKEN`), filtering active public sponsorships, mapping to public
       login/display name and profile URL; never log token/raw response; bounded timeout.
     - **Liberapay**: when configured, fetch public `public.json` and
       `patrons/public.json` with HTTPS validation and tolerant field extraction; cache/
       retain existing entries on failure, timeout or shape change, and never wipe data
       on partial failure.
     - **Open Collective** (optional): public GraphQL fetch only when configured; same
       failure/retention semantics. Ko-fi and Buy Me a Coffee are not polled (Ko-fi is
       webhook-only; Buy Me a Coffee stays link-only).
     - Normalize, deduplicate, sort deterministically, validate schema/privacy, and write
       atomically only if the meaningful content changed.
   - Add `.github/workflows/funding-supporters.yml` with `schedule` (weekly) and
     `workflow_dispatch`, concurrency group, `permissions: contents: write` (or a PR
     fallback if branch protection blocks commits), and token passed only via secret env
     to a `just funding-update` recipe. It must not run on `pull_request`/forks, must use
     the canonical repository branch policy, call `just` for project commands, and skip
     commits/PRs when unchanged.
   - Add fixtures/tests for the updater/checker logic under `scripts/` (using existing
     Node test conventions) covering success, privacy filtering, malformed/partial
     responses and retain-last-good behavior.

3. **Backend settings and reminder policy**
   - Extend `AppSettings` in `apps/master/src-tauri/src/lib.rs` with a serde-defaulted
     `support_prompts` object (`opt_out`, `snoozed_until_unix`,
     `next_eligible_unix`, `recent_impressions_unix`, `first_seen_unix`) so older
     `settings.json` files deserialize cleanly and persist through `persist_settings`.
   - Extract a pure, testable reminder policy (dedicated module in the Tauri crate, e.g.
     `support.rs`, or minimal functions in `lib.rs`) that takes now, injected RNG output,
     settings state, configured-channel presence, and live playback/party status, and
     returns eligible/ineligible. Rules: require at least one channel; first eligibility
     at least 7 days after `first_seen_unix`; randomized interval 72–168 hours; minimum
     72 hours between impressions; max 3 impressions per rolling 30 days; snooze blocks
     until `snoozed_until_unix`; opt-out blocks forever; never eligible while a current
     track/playback is active or a party/session is running.
   - Add Tauri commands (registered and typed in `apps/master/src/lib/api.ts`):
     `get_support_prompt_state`, `record_support_prompt_shown`,
     `snooze_support_prompt` (default 14 days), `set_support_prompt_opt_out`; each mutation
     updates settings and persists immediately, returns the updated state, and is local
     only. Add Rust unit tests for default/migration, deterministic caps, suppression,
     snooze/opt-out and persistence round-trip.

4. **Frontend Support, Contributors & Sponsors, and reminders**
   - Add a typed funding data module (e.g. `apps/master/src/lib/funding.ts`) importing the
     bundled `config.json`, `supporters.json` and `contributors.json`; validate at load,
     drop invalid entries and fall back to empty/last-known-good without any network
     fetch. Export only safe, allowlisted HTTPS links to the UI.
   - Add `SupportPage.svelte` and `ContributorsPage.svelte` (names may be adjusted to
     match the 024 component library if merged; keep Master integration isolated):
     Support lists only configured channels with clear labels, external-link handling via
     the existing safe opener mechanism, and non-financial ways to help; Contributors &
     Sponsors renders public sponsors and curated contributors with empty/fallback states.
     Both use accessible headings/lists, focus states, reduced-motion-safe styling and
     i18n-ready strings.
   - Wire pages into Master navigation and Settings (discreet links, not guest/TV). Add a
     non-modal `SupportPrompt.svelte` card/banner shown only when the backend state says
     eligible and no active playback/party/modal requires attention; actions "Not now"
     (snooze), "Don't remind me again" (opt-out) and "Support" (open Support), with state
     returned from backend commands and Settings offering a persistent reminder toggle.
   - Add Vitest tests for config omission/link allowlisting, fallback/empty rendering,
     privacy field filtering, prompt presentation and accessible labels; keep MSW/network
     unused because these views must not fetch.

5. **Documentation and Wiki**
   - Add `docs/users/support.md` (where to find Support/Contributors, what is public,
     opt-out/removal, no tracking, pending channels) and `docs/developer/funding.md`
     (accounts/placeholder completion, FUNDING.yml, secret/PAT scope, workflow cadence,
     JSON schema, Liberapay/Open Collective notes, manual removal/refresh, failure
     behavior).
   - Update `docs/README.md` indexes, `SUPPORT.md`, `README.md` support section,
     `docs/wiki/Home.md` and `scripts/sync-wiki.mjs` sources so the Wiki includes the
     support page; run `just docs-wiki-build` and `just check-docs`.

6. **Validation and delivery**
   - Targeted: `just check-funding`, `just test-js`, targeted Rust tests, frontend
     typecheck/lint, `actionlint` (or existing workflow check) and fixture runs of the
     updater.
   - Milestone: lead runs sequential niced `just check-all`, `just test-all`,
     `just build-web`, `just check-docs` (and `just docs-wiki-build`); verify no secrets,
     local paths, guest exposure or runtime funding network calls; verify placeholder
     channels are omitted and manual actionlint/workflow review is clean.
   - Rollout: accounts/URLs may remain pending; maintainers fill config/FUNDING.yml and
     add the Sponsors token secret later, then run the workflow manually to replace the
     embedded fallback snapshot.

## Risks and Mitigations

- **Secret leakage in CI/logs**: secret-only env, no PR/fork triggers, response redaction,
  no token in app or tracked JSON.
- **Branch protection blocking workflow commits**: support a documented PR fallback
  (same least-privilege token/branch rules) while keeping default direct commit only if
  permitted.
- **Liberapay/Open Collective API changes**: fixture tests, tolerant parsing, timeout and
  retain-last-good snapshot semantics.
- **Reminder UX regressions**: pure policy tests with injected clock/RNG, UI never modal
  and suppression rechecked at render time; persisted opt-out.
- **Merge overlap with 024 shared UI**: keep funding components/data isolated and adapt
  imports to `packages/ui` only if available; avoid touching guest/TV or `docs/website/`.
- **Placeholder dead links**: validator plus UI omission; documentation lists required
  accounts as pending rather than inventing handles.
