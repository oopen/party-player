# Feature Specification: Funding, Support and Contributors

**Feature Branch**: `feature/019-roadmap`

**Created**: 2026-12-29

**Status**: Specified (implementation pending)

**Input**: Roadmap 025 — add privacy-respecting funding/support entry points and
contributor/sponsor recognition to Party Player: official funding links in
`.github/FUNDING.yml`, a public supporter-data pipeline using GitHub Actions and public
Liberapay data, in-app Support and Contributors & Sponsors pages in the Master, and
discreet, frequency-capped, dismissible support reminders that never interrupt a party.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Discover official ways to support the project (Priority: P1)

A Master user opens **Support** from the navigation or Settings and sees only the funding
channels that maintainers have actually configured (GitHub Sponsors, Ko-fi, Liberapay,
and optionally Open Collective or Buy Me a Coffee), plus non-financial ways to help.
Unconfigured channels are omitted cleanly instead of showing empty or placeholder links.

**Why this priority**: Users who want to support the project need trustworthy, official
destinations without dead links or misleading accounts.

**Independent Test**: Load the Support page with all optional channel URLs absent, then
with a subset present, and verify that only valid HTTPS destinations appear, external
links are opened safely, and non-financial contribution options remain available.

**Acceptance Scenarios**:

1. **Given** no funding URLs are configured, **When** the user opens Support, **Then** no
   dead/placeholder channel link is rendered and non-financial ways to help are shown.
2. **Given** GitHub Sponsors and Liberapay are configured, **When** the user opens
   Support, **Then** both appear with clear labels and open externally.
3. **Given** Ko-fi is configured only in the repository funding file, **When** the app
   validates its public config, **Then** maintainers are warned about any app/FUNDING.yml
   mismatch.

### User Story 2 - Recognize public contributors and opt-in sponsors (Priority: P1)

A user opens **Contributors & Sponsors** and sees the maintainers' curated contributor
list and public supporter names from GitHub Sponsors, Liberapay, and optionally Open
Collective. Only supporters who explicitly chose public recognition are listed; no
amounts, emails, payment identifiers or private sponsorships are shown. If the generated
data is missing or invalid, the app shows its embedded last-known-good snapshot or a clean
empty state without blocking or making runtime network requests.

**Why this priority**: Recognition must be opt-in, accurate, privacy-preserving and
available offline like the rest of the Master.

**Independent Test**: Parse a valid snapshot containing public names, then malformed or
missing snapshots; verify fallback behavior, deterministic ordering, and absence of
private fields. Verify a sponsor marked private in a fixture never appears.

**Acceptance Scenarios**:

1. **Given** a generated snapshot with public sponsors and contributors, **When** the page
   loads, **Then** both groups are shown with safe profile links where available.
2. **Given** the snapshot is missing, invalid or empty, **When** the page loads, **Then**
   the embedded fallback/empty state renders without errors or network calls.
3. **Given** a sponsorship is private, **When** the update job builds the snapshot, **Then**
   that sponsor is excluded from the public JSON.

### User Story 3 - Receive discreet, optional support reminders (Priority: P2)

After using the Master for a while, the user may occasionally see a small, non-blocking
support reminder linking to the Support page. Reminders are randomized, frequency-capped
and never shown during active playback or an active party. The user can snooze or
permanently opt out; both choices persist locally across restarts.

**Why this priority**: The project should be discoverable for support without nagging or
interrupting the core party experience.

**Independent Test**: With an injectable clock and RNG, exercise eligibility across time,
caps, snooze, opt-out, playback-active and party-active states; verify no reminder fires
when any suppression rule applies and that state persists via `settings.json`.

**Acceptance Scenarios**:

1. **Given** a reminder is eligible and the party/playback is idle, **When** the
   randomized window has elapsed, **Then** at most one discreet reminder is shown.
2. **Given** music is playing or a party is active, **When** the window elapses, **Then**
   no reminder is shown and eligibility is re-evaluated later.
3. **Given** the user chooses "Not now" or "Don't remind me again", **When** the app
   restarts, **Then** the snooze or permanent opt-out is still respected.
4. **Given** no funding channel is configured, **When** eligibility is evaluated, **Then**
   no reminder is ever shown.

### User Story 4 - Maintainers keep public funding data current safely (Priority: P1)

A maintainer configures public funding accounts and a GitHub Actions secret for a
least-privilege Sponsors token. A scheduled or manually dispatched workflow refreshes the
tracked public supporter JSON from GitHub Sponsors GraphQL, Liberapay public JSON and
(optionally) Open Collective's public GraphQL API. The token exists only in CI, failures
preserve the last-known-good snapshot, and no private data is written.

**Why this priority**: The in-app data must stay fresh without shipping credentials or
coupling the desktop app to third-party network calls.

**Independent Test**: Run the updater against recorded fixtures (success, partial failure,
malformed response, private sponsor) and verify deterministic output, fallback retention,
redacted logs and no writes when only timestamps would change.

## Requirements

- **FR-001 Funding channels**: Support GitHub Sponsors, Ko-fi and Liberapay as the
  primary channels; Open Collective and Buy Me a Coffee are optional. Track official
  links in `.github/FUNDING.yml` using GitHub's supported keys (`github`, `ko_fi`,
  `liberapay`, optional `open_collective`, `buy_me_a_coffee`, and `custom` only for a
  verified project-owned URL).
- **FR-002 Config placeholders and omission**: Channel accounts/URLs that do not exist
  yet MUST be represented as absent/null/commented placeholders in tracked
  configuration, never as fake usernames or dead URLs. The Master MUST omit any channel
  without a valid configured HTTPS URL and MUST still offer non-financial contribution
  actions (star/share the project, report bugs, contribute code/docs/translations).
- **FR-003 Sponsors update workflow**: Add a scheduled and `workflow_dispatch` GitHub
  Action that queries GitHub Sponsors via GraphQL using a maintainer-provided token stored
  only as a GitHub Actions secret. The workflow MUST NOT run on `pull_request`, must use
  least-privilege permissions and concurrency, must redact tokens/response bodies in
  logs, and must commit or propose an update only when the normalized public JSON
  actually changes.
- **FR-004 Liberapay and optional platforms**: Fetch Liberapay public JSON endpoints
  (`/{username}/public.json` and `/{username}/patrons/public.json`) in the update job,
  validate tolerantly and cache/retain the previous snapshot on failure or schema drift.
  Ko-fi is link-only because its public API is webhook-only; no hosted webhook receiver
  is added. Open Collective, if enabled, is fetched via its public GraphQL API in the
  same workflow; Buy Me a Coffee is link-only.
- **FR-005 Public data contract**: The generated supporter JSON is versioned, deterministic
  and contains only public, opt-in display data: platform, public display name and
  optional public profile URL. It MUST NOT contain emails, payment amounts, tiers unless
  explicitly public, transaction IDs, private sponsorship flags, tokens or raw API
  payloads. Contributors come from a maintained public list containing name, optional URL
  and optional role, with no emails.
- **FR-006 Privacy and opt-out**: Only sponsors whose visibility is public are included.
  Maintainers can remove a supporter or contributor on request by editing the curated
  list/config and rerunning validation/update; removal is documented. The app performs no
  tracking, analytics, pixels or runtime calls to funding platforms.
- **FR-007 Support page**: Add a Master **Support** page reachable from primary
  navigation and Settings. It lists configured channels from local config, opens external
  URLs safely through the app's allowlisted external-link mechanism, and is keyboard
  accessible, screen-reader labelled, reduced-motion friendly and i18n-ready with English
  as the source locale.
- **FR-008 Contributors & Sponsors page**: Add a Master **Contributors & Sponsors** page
  or combined accessible view reachable from Support/Settings/navigation. It renders the
  embedded public supporters and curated contributors, handles empty/fallback states, and
  never blocks startup or playback.
- **FR-009 Reminder behavior**: Add discreet randomized support reminders only in the
  Master (never guest or party screen). Eligibility requires at least one configured
  channel, no permanent opt-out, no active snooze, first-use age of at least 7 days,
  minimum 72 hours between impressions and no more than 3 impressions in any rolling
  30-day period; inter-impression timing is randomized between 72 and 168 hours.
  Reminders MUST NEVER show during active playback (any loaded/playing/paused current
  track) or an active party/session, and MUST NOT be modal or interrupt focus/playback.
- **FR-010 Persistent reminder controls**: Provide "Not now" (persisted snooze, default
  14 days), "Don't remind me again" (persistent permanent opt-out) and a matching
  opt-out/toggle in Settings. State lives only in local `settings.json` with serde
  defaults for older settings files; no server/account/network state is involved.
- **FR-011 Guest isolation**: Funding config, supporter data, pages, Tauri commands and
  reminder state MUST NOT be exposed through the guest listener, guest UI or party screen,
  and must not alter party authority or guest APIs.
- **FR-012 Validation and tests**: Cover config loading/placeholder omission, JSON schema
  and privacy filtering, fallback behavior, reminder eligibility/caps/suppression/
  persistence with deterministic clock/RNG, legacy settings migration, frontend component
  behavior and workflow syntax. Add a `just check-funding` validation recipe and wire it
  into existing checks.
- **FR-013 Documentation and Wiki index**: Document user-facing Support & Sponsors
  behavior in `docs/users/support.md`, maintainer setup/pipeline/privacy in
  `docs/developer/funding.md`, update `docs/README.md`, `SUPPORT.md`, `README.md` and the
  generated Wiki sources/index (`docs/wiki/Home.md`, `scripts/sync-wiki.mjs`), and run
  `just check-docs` / `just docs-wiki-build`.

## Success Criteria

- `.github/FUNDING.yml`, app config and optional workflow pass `just check-funding` with
  valid channels only; missing accounts are cleanly omitted and documented as pending.
- GitHub Sponsors GraphQL update uses a secret token only in CI, excludes private
  sponsorships and preserves last-known-good data on failure.
- Liberapay public JSON is fetched/cached by the updater with a static embedded fallback;
  Ko-fi and Buy Me a Coffee require no scraping; Open Collective is optional.
- Master displays Support and Contributors & Sponsors pages with no runtime network
  requests from funding UI and no guest/TV exposure.
- Reminder logic is deterministic under injected clock/RNG tests, never fires during
  active playback/party, respects persistent snooze/opt-out and never shows if no channel
  is configured.
- `just check-all`, `just test-all`, `just build-web`, `just check-docs` and
  `just docs-wiki-build` pass in the lead's sequential validation; documentation and
  Spec Kit indexes are updated.

## Decisions and Assumptions

- **Channels**: Open GitHub Sponsors, Ko-fi and Liberapay as the simplest/essential
  channels; keep Open Collective and Buy Me a Coffee optional. Ko-fi's public API is
  webhook-only, so only its link is supported; no webhook backend is introduced.
- **Data flow**: All third-party fetching happens in the GitHub Action using public
  endpoints/token-in-secret; the app reads a bundled/embedded public snapshot. This keeps
  the app offline-first, avoids tracking and avoids secrets in the desktop binary.
- **Liberapay**: Public JSON endpoints are used defensively because they are not fully
  documented; parser errors/timeouts retain the previous valid snapshot.
- **Reminders**: Local-only, randomized and capped; dismissed/snoozed/opted-out state is
  persisted in existing local settings, and no reminders appear on guest/TV surfaces.
- **Accounts pending**: Funding usernames/URLs will be supplied later by maintainers;
  until then the repository uses commented placeholders and the app omits absent links.

## Out of Scope

- Hosting a donation backend, payment processing, receipts/tax handling or a Ko-fi webhook
  receiver.
- Tracking, attribution, analytics, referral parameters or personalized fundraising.
- Automatically importing private sponsors, emails, amounts or payment identifiers.
- Funding UI or data in the guest app, party screen, CLI or guest listener.
- Automated contributor scraping from commit emails.

## Risks and Mitigations

- **Token exposure**: Only GitHub Actions secrets are used; workflows skip PR/fork
  triggers, request minimal permissions and avoid printing responses.
- **Third-party API drift**: Fixtures, tolerant parsing, bounded timeouts and retain-last-
  good semantics prevent empty or broken pages.
- **Reminder annoyance**: Pure policy logic with caps/suppression, non-modal UI and
  persistent opt-out; tests verify every suppression path.
- **Placeholder links**: Config validation rejects placeholder strings/non-allowlisted
  URLs and the UI omits unconfigured channels.
