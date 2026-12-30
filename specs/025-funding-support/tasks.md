# Tasks: Funding, Support and Contributors

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (funding account URLs and sponsors token secret pending maintainers)

## Configuration, data pipeline and CI

- [x] T001 Add `.github/FUNDING.yml` with GitHub Sponsors, Ko-fi and Liberapay entries and
      commented placeholders for optional Open Collective/Buy Me a Coffee/custom until
      maintainers provide accounts; do not invent URLs/usernames.
- [x] T002 Add `apps/master/src/lib/funding/config.json` schema and channel URL
      allowlist/placeholder rules (HTTPS provider hosts, null/absent unconfigured entries);
      document completion in `docs/developer/funding.md` later.
- [x] T003 Add curated `apps/master/src/lib/funding/contributors.json` (name, optional URL,
      optional role, no emails) and seeded empty/fallback `supporters.json` matching the
      versioned public schema.
- [x] T004 Implement `scripts/update-supporters.mjs` with GitHub Sponsors GraphQL (secret
      token env only, public sponsorships only, redacted logs/timeout), Liberapay public
      JSON (`/{username}/public.json`, `/{username}/patrons/public.json`) tolerant
      fetch/cache/retain-last-good, optional Open Collective public GraphQL, no Ko-fi/BMC
      polling, deterministic normalization/dedup/sort and atomic change-only writes.
- [x] T005 Add `.github/workflows/funding-supporters.yml`: weekly schedule +
      `workflow_dispatch`, concurrency, least-privilege permissions, canonical-repo
      guard, secret only via env to `just funding-update`, no `pull_request`/forks, no
      commit/PR when unchanged, `just` for project commands.
- [x] T006 Add `scripts/check-funding.mjs` and `just check-funding` (+ wire into
      `check-scripts`/`check-all`) validating config/FUNDING.yml parity, placeholders,
      URLs, schema, privacy fields and absence of secrets; add fixtures/tests for updater
      and validator (privacy filter, malformed/partial response, fallback retention).
- [x] T007 Add `just funding-update` recipe that invokes the updater logically and ensure
      existing release/CI workflows remain unchanged; verify workflow syntax with
      `actionlint` if available or existing script checks.

## Backend settings and reminder logic

- [x] T008 Extend `AppSettings` in `apps/master/src-tauri/src/lib.rs` with serde-defaulted
      `support_prompts` persistence fields (opt-out, snooze, next eligibility, recent
      impressions, first seen) and legacy settings round-trip tests.
- [x] T009 Implement pure reminder eligibility/policy logic with injectable clock/RNG:
      channel requirement, 7-day first-use age, randomized 72–168h interval, 72h minimum
      gap, max 3 impressions/30 days, snooze/opt-out and suppression during active
      playback/party; add unit tests for every rule.
- [x] T010 Add Tauri commands `get_support_prompt_state`, `record_support_prompt_shown`,
      `snooze_support_prompt`, `set_support_prompt_opt_out` registering persistence of each
      mutation; expose typed wrappers/types in `apps/master/src/lib/api.ts`; add command
      tests where existing test harness supports them.

## Master frontend

- [x] T011 Add `apps/master/src/lib/funding.ts` (or equivalent) to load/validate bundled
      config, supporters and contributors with safe fallback/empty states and allowlisted
      HTTPS link output; no runtime network calls.
- [x] T012 Add accessible `SupportPage.svelte` and wire it into Master navigation and
      Settings links, rendering only configured channels, external links via existing safe
      opener, plus non-financial ways to help with i18n-ready strings.
- [x] T013 Add accessible `ContributorsPage.svelte` (Contributors & Sponsors) rendering
      public opt-in sponsors and curated contributors with fallback/empty states, no
      amounts/emails/private fields, and wire into Support/navigation.
- [x] T014 Add non-modal, discreet `SupportPrompt.svelte` driven by backend eligibility;
      "Not now" snooze, "Don't remind me again" persistent opt-out, "Support" action;
      suppress during active playback/party, hide when no channel configured, respect
      focus/reduced motion.
- [x] T015 Add Support/reminders section or links in Settings including persistent opt-out
      toggle and manual link to Support/Contributors; keep guest/TV listener and party
      screen untouched.
- [x] T016 Add Vitest tests for funding data loaders/omission/fallback/link validation,
      privacy filtering, Support/Contributors rendering and SupportPrompt behavior/accessibility;
      confirm no network mocks needed.

## Documentation, Wiki and validation

- [x] T017 Add `docs/users/support.md` and update `docs/README.md`, `SUPPORT.md` and
      `README.md` support links/index without adding placeholder URLs.
- [x] T018 Add `docs/developer/funding.md` covering accounts/placeholders, FUNDING.yml,
      GitHub Sponsors token secret/scope, workflow schedule/branch policy, Liberapay/Open
      Collective/Ko-fi/Buy Me a Coffee behavior, JSON schema, removal/opt-out procedure and
      troubleshooting.
- [x] T019 Update `docs/wiki/Home.md` and `scripts/sync-wiki.mjs` sources to include the
      support user guide; run `just docs-wiki-build` and `just check-docs`.
- [x] T020 Lead runs sequential niced validation: `just check-funding`, `just check-js`,
      `just test-js`, `just check-docs`, `just test-rust`, `just check-all`,
      `just test-all`, `just build-web`, `just docs-wiki-build`; verify workflow YAML and
      no secrets/local paths introduced.
- [x] T021 Review privacy/security checklist: no token/app secret, no runtime funding
      network calls, no guest/TV exposure, placeholder omission verified, public opt-in
      only; record pending maintainer accounts/token setup as known limitation.
- [x] T022 Lead reviews diff/spec convergence, updates status/checks, and commits
      separately (subagents do not commit).

## Convergence notes

Convergence notes: FUNDING.yml placeholders, weekly updater workflow/scripts, privacy/schema validators, local settings + pure reminder policy, Tauri commands, Support/Contributors/SupportPrompt UI, Settings controls and docs/Wiki are implemented. All funding channels remain disabled/null and FUNDING_SPONSORS_TOKEN must be added by maintainers; no runtime network calls or tracking exist.
