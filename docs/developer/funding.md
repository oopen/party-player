# Funding and support maintenance

This guide is for maintainers who configure funding accounts, maintain public
contributor and supporter data, or review the support reminder pipeline. User-facing
behavior is described in [the support guide](../users/support.md).

## Principles

- The Master is the only app surface with funding or contributor UI. Guest pages, the
  guest listener and the party/TV screen never receive funding config, supporter data,
  reminder state or related Tauri commands.
- The running app is local-first and offline-capable: it embeds public JSON snapshots at
  build time and makes no network requests to funding platforms, no analytics calls and
  no click tracking.
- Funding accounts are maintained explicitly. Until accounts exist, every channel stays
  disabled with `null` fields in app config and commented out in `.github/FUNDING.yml`.
  Never invent usernames, placeholder URLs or dead links.
- Only public, opt-in sponsorship data and public contributor data are stored. Private
  sponsorships, amounts, tiers, emails, payment identifiers, tokens and raw API responses
  never enter tracked files.

## Files and ownership

| Path | Purpose |
| --- | --- |
| `.github/FUNDING.yml` | Public GitHub funding declaration for the repository. |
| `apps/master/src/lib/funding/config.json` | Canonical app funding channel config, embedded by the Master frontend and backend. |
| `apps/master/src/lib/funding/contributors.json` | Curated public contributor list (`name`, optional `url` and `role`). |
| `apps/master/src/lib/funding/supporters.json` | Generated public opt-in supporter snapshot (`schema_version`, `updated_at`, `supporters`). |
| `apps/master/src/lib/funding.ts` | Defensive loader/validator and safe link helpers used by the Master UI. |
| `apps/master/src/lib/components/SupportPage.svelte` | Master Support page, configured channels and non-financial help actions. |
| `apps/master/src/lib/components/ContributorsPage.svelte` | Master Contributors & Sponsors page with empty/fallback states. |
| `apps/master/src/lib/components/SupportPrompt.svelte` | Non-modal, dismissible Master support reminder. |
| `apps/master/src-tauri/src/support.rs` | Pure reminder policy, config channel detection and shared DTO/settings structs. |
| `scripts/funding-lib.mjs` | Shared schema, privacy, URL allowlist and `FUNDING.yml` parity validators. |
| `scripts/check-funding.mjs` | Repository funding validation entry point (`just check-funding`). |
| `scripts/update-supporters.mjs` | Public supporter snapshot updater (`just funding-update`). |
| `scripts/funding.test.mjs` | Fixture tests for validators and updater failure/privacy behavior. |
| `.github/workflows/funding-supporters.yml` | Weekly and manually dispatched supporter refresh workflow. |

## Configuring funding accounts

A channel is configured only when **both** files declare it with the same provider
username and the app config entry has `enabled: true` plus an allowlisted HTTPS URL:

1. Set the channel in `.github/FUNDING.yml` using GitHub's supported keys:
   `github`, `ko_fi`, `liberapay`, and optionally `open_collective` or
   `buy_me_a_coffee`. `custom` is intentionally rejected until a verified project-owned
   URL exists.
2. In `apps/master/src/lib/funding/config.json`, set that channel's `enabled` to `true`,
   set `username` to the provider handle (optional but must match the URL path when
   present), and set `url` to the official HTTPS destination.
3. Run `just check-funding`. It validates both files, their parity, URL hosts/paths,
   placeholders and privacy rules.

Supported channels and URL forms:

| Channel id | FUNDING.yml key | Allowed destination |
| --- | --- | --- |
| `github_sponsors` | `github` | `https://github.com/sponsors/<username>` |
| `ko_fi` | `ko_fi` | `https://ko-fi.com/<username>` |
| `liberapay` | `liberapay` | `https://liberapay.com/<username>` |
| `open_collective` | `open_collective` | `https://opencollective.com/<slug>` |
| `buy_me_a_coffee` | `buy_me_a_coffee` | `https://buymeacoffee.com/<username>` |

URLs must use HTTPS, use only the expected provider host and path, contain no query
string, fragment, port, credentials or placeholder text, and have a valid username or
slug. `config.json` keeps one entry per channel; disabled entries must leave `username`
and `url` null. Keeping the app config and `.github/FUNDING.yml` in sync is mandatory:
`just check-funding` fails if a configured channel is missing from either file or if the
usernames differ.

To remove or disable a channel, set `enabled: false`, `username: null` and `url: null`
in `config.json`, remove or comment out the matching line in `.github/FUNDING.yml`, and
run `just check-funding`. The Master omits disabled or invalid channels and shows a
pending-accounts notice when none are configured. Reminders are also suppressed until at
least one channel is configured.

## JSON schemas

All three files are versioned with `schema_version: 1` and reject unknown fields.

### `config.json`

```json
{
  "schema_version": 1,
  "updated_at": "2026-12-29T00:00:00Z",
  "channels": [
    {
      "id": "github_sponsors",
      "enabled": false,
      "username": null,
      "url": null
    }
  ]
}
```

`updated_at` is optional and may be an ISO-8601 date or UTC timestamp.

### `contributors.json`

```json
{
  "schema_version": 1,
  "contributors": [
    { "name": "Display Name", "role": "Maintainer", "url": "https://github.com/<username>" }
  ]
}
```

`role` and `url` are optional. Names and roles have length/control-character limits,
must not be placeholders and must not contain emails or secret-like strings. URLs must
be safe public HTTPS links.

### `supporters.json`

```json
{
  "schema_version": 1,
  "updated_at": "2026-12-29T00:00:00Z",
  "supporters": [
    {
      "platform": "github_sponsors",
      "name": "Public Sponsor",
      "url": "https://github.com/<username>"
    }
  ]
}
```

`platform` is one of `github_sponsors`, `liberapay` or `open_collective`; `url` is
optional. Entries are filtered for privacy/URL safety, deduplicated and sorted
deterministically by platform, name and URL. `updated_at` changes only when meaningful
supporter content changes; an unchanged refresh leaves the file untouched.

## Supporter update pipeline

`just funding-update` runs `scripts/update-supporters.mjs`. The updater reads
`config.json` and the existing `supporters.json`, fetches only configured platforms and
writes the snapshot atomically only when normalized content changes.

### GitHub Sponsors

GitHub Sponsors is fetched through the GraphQL API using the
`FUNDING_SPONSORS_TOKEN` environment variable. The token is a maintainer-provided
credential with read access to the maintainer's sponsorships; grant only the scopes
needed to read Sponsors data and avoid broad repository or admin scopes. Store it only
as a GitHub Actions repository secret named `FUNDING_SPONSORS_TOKEN`; never commit it,
print it or pass it on a command line.

The GraphQL query requests `sponsorshipsAsMaintainer` with `includePrivate: false` and
`activeOnly: true`, then maps public sponsors to display name and profile URL. Private
sponsorships and non-public privacy levels are excluded before output. The
updater paginates with a bounded page limit and request timeout. If the token is missing,
the platform is skipped with a warning and existing GitHub Sponsors entries are retained;
if the account is not found, the request fails/timeouts or the response is malformed, the
existing entries are also retained.

### Liberapay

When configured, the updater fetches both public JSON endpoints:
`https://liberapay.com/<username>/public.json` and
`https://liberapay.com/<username>/patrons/public.json`. Parsing is deliberately tolerant
of common array/object shapes and minor field-name variations, validates usernames,
requires matching public profile usernames when present and retains the previous
Liberapay entries on failure, schema drift, malformed responses or zero valid entries
from malformed data. No credentials are required.

### Open Collective

Open Collective is optional and fetched only when its channel is enabled in
`config.json`. The updater queries its public GraphQL API for `BACKER` members, skips
incognito accounts, maps public names/slugs to profile URLs and paginates with bounded
limits. Failures and malformed responses retain the existing Open Collective entries.

### Ko-fi and Buy Me a Coffee

Ko-fi and Buy Me a Coffee are link-only channels. Ko-fi's public API is webhook-only and
no hosted webhook receiver is added; Buy Me a Coffee has no public supporter-list polling
here. Their configured URLs are shown on the Support page, but they are never polled by
the updater and do not populate `supporters.json`.

### Failure behavior and options

- Failures are isolated per platform: a failed platform retains its previous public
  entries while other configured platforms can still refresh.
- Missing `FUNDING_SPONSORS_TOKEN` skips GitHub Sponsors and retains existing entries
  with a warning rather than deleting data.
- Errors and warnings redact configured tokens and secret-like patterns and truncate
  detail before logging.
- Request timeouts default to 15 seconds; GitHub Sponsors and Open Collective pagination
  are bounded.
- The updater supports `node scripts/update-supporters.mjs --dry-run` (fetch and report
  without writing) and `--check` (exit non-zero if the snapshot would change).
- If the existing snapshot or config is invalid, the updater fails before writing.
- If normalized content is unchanged, `updated_at` is preserved and the workflow skips
  committing.

## GitHub Actions workflow

`.github/workflows/funding-supporters.yml` refreshes the snapshot weekly on Monday at
06:00 UTC (`cron: "0 6 * * 1"`) and can be run manually via `workflow_dispatch`. It does
not run on `pull_request` or forks; jobs are guarded to the canonical repository and
call project commands through `just`:

1. `just funding-update` with `FUNDING_SPONSORS_TOKEN` scoped only to that step's `env`.
2. `just check-funding` to validate config, snapshot schema/privacy and parity.
3. Commit and push only when `apps/master/src/lib/funding/supporters.json` actually
   changed.

Workflow permissions start read-only; the update job requests `contents: write` only so
it can push the snapshot commit. The workflow uses a fixed concurrency group with
`cancel-in-progress: false` to avoid overlapping updates.

By default the workflow commits directly to `main` when branch protection and Actions
permissions allow it. If `main` blocks direct workflow pushes, dispatch the workflow
manually with `use_pr=true`: the `update-pr` job pushes a `funding-supporters-<run-id>`
branch and opens a pull request against `main` using the workflow's `github.token` with
`pull-requests: write` and `contents: write` scoped to that job. Review privacy and
opt-in data before merging a generated PR.

Only `supporters.json` is generated by the workflow. `config.json`,
`contributors.json` and `.github/FUNDING.yml` are maintained by hand in reviewed pull
requests.

## Validation and tests

Use the root `justfile` recipes:

- `just check-funding` — validates `config.json`, `contributors.json`,
  `supporters.json` and `.github/FUNDING.yml`, including parity, URL allowlists,
  placeholders, privacy fields and secret patterns. Also invoked by `just check-all`.
- `just check-scripts` — shell/Node script syntax checks.
- `just test-js` — runs root script tests (`scripts/funding.test.mjs`, covering
  validators, privacy filtering, GitHub Sponsors/Liberapay/Open Collective fixtures,
  redaction, retention and atomic change-only writes) plus workspace tests, including the
  Master's `apps/master/src/lib/funding.test.ts` data/link/reminder-normalization tests.
- `just check-js` — Master type checking and formatting.
- `just check-all` and `just test-all` — full sequential quality gates.

Rust unit tests in `apps/master/src-tauri/src/support.rs` and `lib.rs` cover the reminder
profile policy, configured-channel detection, legacy `settings.json` defaults and
persistence round-trips via `just test-rust`.

## Reminder backend and Master integration

`AppSettings` includes a serde-defaulted local `support_prompts` object (`opt_out`,
`snoozed_until_unix`, `next_eligible_unix`, `recent_impressions_unix`, `first_seen_unix`)
so older settings files load cleanly. Mutations persist `settings.json` immediately.

The Master-facing Tauri commands are local-only and registered in `lib.rs`:

- `get_support_prompt_state()` returns `SupportPromptStateDto`.
- `record_support_prompt_shown()` records an impression and returns the updated state.
- `snooze_support_prompt(days)` snoozes (default 14 days, accepted range 1–365).
- `set_support_prompt_opt_out(opt_out)` persistently enables or disables reminders.

The DTO contains `eligible`, `opt_out`, `snoozed_until_unix`,
`next_eligible_unix`, `blocked_reason` (one of `opted_out`,
`no_configured_channel`, `snoozed`, `playback_active`, `party_running`,
`first_use_grace`, `scheduled`, `rolling_cap` or `null`) and
`configured_channel_present`.

Policy rules mirror the user guide: at least one configured channel, 7-day first-use
grace, randomized 72–168 hour intervals, minimum 72-hour gap, maximum 3 impressions in a
rolling 30 days, 14-day default snooze, permanent opt-out and suppression while any
track is loaded/playing/paused or a party/guest server is active. Backend channel
presence is parsed conservatively from the embedded `config.json`.

In the Master, `SupportPrompt.svelte` is non-modal and only rendered when the backend
state is eligible, unblocked, has a configured channel and an opt-out is false, plus
caller-side suppression is false (above modals, search focus, active playback/party or an
ineligible workspace). The first time an eligible reminder is actually displayed,
`+page.svelte` calls `record_support_prompt_shown` once per eligibility window. "Not
now" calls `snooze_support_prompt` (14 days), "Don't remind me again" calls
`set_support_prompt_opt_out(true)`, **Support** opens the Support page and all actions
dismiss the reminder for the current session. Reminder state is refreshed at startup and
when playback/party transitions back to idle without polling loops. Settings exposes the
persistent opt-out switch, reminder status/date copy and links to both pages.

There is no guest API, party snapshot field or party-screen exposure for funding config,
pages, reminders or supporter data. Older backend builds without these commands are
handled defensively in `apps/master/src/lib/api.ts` (null results, no UI errors).

## Removing a contributor or supporter

- **Contributor:** remove the entry from `apps/master/src/lib/funding/contributors.json`
  (or fix its public link/role), run `just check-funding`, and commit the change in a
  reviewed pull request. The next app build embeds the updated list.
- **Supporter:** ask the sponsor to make the sponsorship private or opt out upstream, or
  update the source platform's public list. Run `just funding-update` (or dispatch the
  workflow) and verify with `just check-funding`. If immediate removal is required before
  the next successful upstream refresh, remove the entry from
  `apps/master/src/lib/funding/supporters.json` in a reviewed change and coordinate with
  the next refresh so a still-public upstream entry does not re-add it. Failed fetches
  retain previous entries by design, so confirm the source reflects the removal before
  refreshing.
- **Funding channel:** disable it in `config.json` and remove/comment it in
  `.github/FUNDING.yml`, then run `just check-funding`.

## Current pending accounts

All funding channel entries are currently disabled/`null` in both config files because
official accounts are pending. The repository intentionally ships an empty supporter
snapshot and empty contributor list; the Master shows clean pending/empty states and no
reminders are eligible until a valid channel is configured. When accounts are ready,
complete the steps above, add the `FUNDING_SPONSORS_TOKEN` secret in GitHub Actions
settings if GitHub Sponsors is enabled, and dispatch `funding-supporters.yml` to populate
the first public snapshot.
