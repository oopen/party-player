# Spec Kit workflow

Spec Kit is mandatory for feature work in Party Player. The project follows:

```text
speckit.specify -> speckit.plan -> speckit.tasks -> speckit.implement -> speckit.converge
```

The OpenCode command definitions live in `.opencode/commands/`. Configuration, templates
and the constitution live under `.specify/`. Specs, plans and tasks are written in
English under `specs/<id>-<slug>/`.

## Constitution

[`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) is the
source of truth for product and engineering principles. It covers local-first single
authority, zero-install guests, fairness and security, English-first content, quality
gates and governance. Do not weaken those principles without an explicit amendment.

## Feature workflow

1. **Start from `develop`** and create a feature branch such as
   `feature/011-my-feature`.
2. **Specify** with `/speckit.specify`: describe user scenarios, requirements,
   constraints and independent test criteria in `specs/<id>-<slug>/spec.md`.
3. **Plan** with `/speckit.plan`: record architecture, crate/UI impact, data model,
   contracts, validation and risks in `plan.md`.
4. **Tasks** with `/speckit.tasks`: produce an ordered, testable checklist in
   `tasks.md` with requirement references.
5. **Clarify / analyze / checklist** when needed using the corresponding commands.
6. **Implement** with `/speckit.implement`; keep tasks checked and scoped to the spec.
   Follow `AGENTS.md`, run `just` checks and update documentation in the same branch.
7. **Converge** with `/speckit.converge`: verify coverage, tests and docs, then open a
   pull request against `develop`.

`.specify/feature.json` is a machine-local pointer ignored by Git; switching features
updates it locally. Do not commit it.

## Existing specs

| Spec | Scope |
| --- | --- |
| `specs/000-foundation` | Workspace, governance, foundation walking skeleton |
| `specs/001-core-fair-queue` | Fair rounds, lobby, skip voting, Auto-DJ Director |
| `specs/002-toolchain-manager` | Managed verified toolchain |
| `specs/003-ux-stability` | Master layout, guest and playback stability |
| `specs/004-responsive-ui` | Desktop and mobile Master console |
| `specs/005-sliding-rounds-autodj` | Sliding rounds, ordering and Smart Auto-DJ |
| `specs/006-realtime-ws-ui` | WebSocket-first guest UI, unified screen, analysis reliability |
| `specs/007-anticipatory-mixed-autodj` | Anticipatory preparations and real transitions |
| `specs/008-ui-build-matrix-mobile` | Party screen, moderation, cached builds, mobile targets |
| `specs/009-release-updater` | Release checks, signed desktop updater and Android APK updater |
| `specs/010-docs-community-tooling` | Documentation, community files, Dependabot, `justfile` |
| `specs/011-player-ux` | Player dock, Up next, Now Playing and guest UX polish |
| `specs/012-sounds-collection` | Sounds/Collection library, local folders, persisted analysis and cached music |
| `specs/013-history-workspace` | History workspace, deduplicated plays, Up next layout and analysis progress |
| `specs/014-soundcloud-preview-seek` | Reject SoundCloud preview snippets, heal preview caches and clamp hardened seeks |
| `specs/015-room-reliability` | Domain-event notifications, heartbeat presence, offline grace, stable server endpoint/restart reconnects (implemented locally) |
| `specs/016-guest-relay` | Automatic salted-hash IPv4/IPv6 + throughput detection, consent-based browser Audio Fetch Relay, IPv4/IPv6 relay lanes, optional native helper and Master fallback (pure core + detection/consent/privacy UI and host panel implemented, feature OFF; provider probe/offload and helper pending) |
| `specs/017-smart-transition-cuts` | Smart Auto-DJ early intro/outro cuts, outro-aware handoffs, Echo out timing and long-cue analysis (implemented locally) |
| `specs/018-party-ux-fixes` | Automatic search pagination, cached/local result badges, leave-party playback preservation, skip-vote guest notifications, guest search concurrency, party-screen HUD and Android folder-picker build fix (implemented locally) |
| `specs/019-ci-flow` | CI/release deduplication, dependency caching, shared frontend build and main-artifact reuse for tag publishing implemented locally (CI/release matrix pending) |
| `specs/020-mobile-sessions-notifications` | Desktop/Android update lifecycle, Media3/Mpris controls, SAF folders, persistent guest sessions, online-only skip quorum and mobile UX fixes implemented locally (SAF audio analysis and manual device audit pending) |
| `specs/021-search-discovery` | Unlimited search pagination, cross-source merge, clickable artists/album grouping, artist filters and quality labels implemented locally |
| `specs/022-library-autofill` | Extended local formats/tags, low-priority analysis, SQLite index, Sounds liked filter, queue-empty auto-fill and custom host name implemented locally (benchmark harness and SAF analysis pending) |
| `specs/023-autodj-dsp` | Richer deterministic DSP effects, bolder Smart mixing, mode overrides, loudness normalization and plan caching implemented locally (manual audio verification pending) |
| `specs/024-shared-ui-guest-redesign` | Shared Svelte UI/logic packages, embedded Guest/TV apps, CSP/PWA, accessibility, i18n and full Guest redesign implemented locally (partial Master decomposition/ts-rs and thumbnail variants deferred) |
| `specs/025-funding-support` | GitHub Funding config, public sponsor data, Support/Contributors pages and discreet local reminders implemented locally (GitHub Sponsors `oopen` configured in spec 036; token secret pending) |
| `specs/026-post-v020-fixes` | Auto-fill lifecycle/manual action, permanent Host label, YouTube/SoundCloud URL paste/share/open, shared search/quality badges and Android SAF reliability fix implemented locally (device SAF audit pending) |
| `specs/027-ci-pipeline-flow` | Git-flow CI triggers, `develop -> main` reuse/coalescing, concurrency isolation, CI-sequenced Release `workflow_run` with frontend artifact reuse and tag publish provenance hardening (remote pipeline validation pending) |
| `specs/028-background-local-folder-analysis` | Background folder scan queue with non-blocking folder dialog, global top activity progress bar, complete Android SAF streaming analysis/waveforms and legacy SAF failure healing implemented locally (device SAF audit pending) |
| `specs/029-master-guest-ux-artists` | Master/Guest viewport scrolling, shared autocomplete arrow-preview and artist suggestions, artist subscriptions with daily/manual refresh, shared waveform, Keep removal, auto-fill disable toggle and restored Party screen with QR fix (implemented locally, device validation pending) |
| `specs/030-large-library-saf-import` | Streaming SAF scan without 10 000 cap or scan-time file probing, official `tauri-plugin-fs` SAF reader, lightweight metadata worker, on-demand queue-only heavy DJ analysis, legacy migration and large-library Master UI (implemented locally, device validation pending) |
| `specs/031-post-release-ux-fixes` | Confirm-dialog stacking, honest on-demand analysis progress/snapshots, durable always-visible Followed artists, app-data settings migration and single load-more indicators (implemented locally) |
| `specs/032-collection-metadata-performance` | Lightweight collection progress/delta events, batched low-priority metadata worker, no full-snapshot metadata flood, and frontend lazy delta merging for 12k-track responsiveness (implemented locally, device validation pending) |
| `specs/033-metadata-throughput` | Persistent low-priority metadata worker pool with larger DB batches restoring tag-reading throughput while keeping progress/delta UI responsiveness (implemented locally, device validation pending) |
| `specs/034-analysis-model-and-controls` | Unified File scan / Tag reading / DJ analysis / DJ-ready terminology, strict on-demand bounded DJ window, playback pause/stop resume fix, removal of manual full DJ analysis with residual purge/Stop, activity bar click to Music folders and tag reading controls (validated on Fossibot, `g0fd4ba2`; see convergence note) |
| `specs/035-ci-profile-artifact` | Decision note: upload a single canonical Cargo timing HTML report from the Profile workflow instead of duplicating `cargo-timing.html` and its timestamped copy (validated in Profile run `53027572115`) |
| `specs/036-github-sponsors` | Decision note: enable GitHub Sponsors `oopen` in `.github/FUNDING.yml` and the embedded app funding config; public supporter snapshot remains empty until the optional `FUNDING_SPONSORS_TOKEN` Actions secret is configured |
| `specs/037-saf-scan-background` | Decision note: run Android SAF tree scan batches on a dedicated background executor so folder rescans do not block the UI thread or cause ANRs (validated on Fossibot, `g0fd4ba2`) |
| `specs/038-scan-rescan-race` | Decision note: ignore a folder rescan while that folder is already queued/running so rescanning during the post-scan import phase cannot leave it orphaned as `Queued` (validated on Fossibot, `g0fd4ba2`) |
| `specs/039-tag-versioned-release` | Tag-driven release version injection, tag-only Release matrix + publish, dev branch/commit display, optional version bump and docs-only push classification (validated by CI + Release rehearsal `53047065332`) |
| `specs/040-analysis-window-order` | Decision note: keep the bounded on-demand DJ analysis window (current + next 2) in exact Up-next queue order instead of reordering later rounds by submission time (implemented locally; validation pending) |
| `specs/041-preserve-offline-guest-queue` | Decision note: never auto-remove offline guests, preserve guests' pending Up-next tracks and session cookies across offline/leave, allow rejoin with the same identity, and focus the guest name field when a QR/invite opens |
| `specs/042-analysis-local-preload` | Decision note: rehydrate persisted local DJ analysis records into the Up-next window and self-heal when the collection says done but the full record is missing (implemented locally; validation pending) |
| `specs/043-guest-local-queue` | Decision note: allow guests to queue host-verified available local library tracks from search while still rejecting unknown local ids and guest-spoofed availability flags |
| `specs/044-party-session-resume` | Resume Room and Up next across Master restarts from versioned SQLite party state, keep guest sessions bound, and add a confirmation-guarded Start new room action clearing guests and queue |
| `specs/045-release-version-injection` | Decision note: pass the tag-derived Tauri config via explicit `--config` for desktop/Android bundles and fail release verification when updater signature version metadata disagrees with the tag |
| `specs/046-apk-version-gate` | Decision note: fix the Android APK `aapt2` badging version gate (`versionCode=`/`versionName=` syntax and no `pipefail` SIGPIPE pipeline) |
| `specs/047-runtime-memory` | Reduce Linux desktop idle memory with override-safe WebKitGTK/glibc defaults and a bounded in-memory analysis record cache |

Historical specs are retained as the feature record. Do not rewrite merged specs to match
later behavior; add a new spec or an architecture/decision note instead.

## Exceptions

Small bug fixes, documentation-only changes and Dependabot maintenance pull requests do
not need a new feature spec. They still require:

- the relevant `just` checks and tests;
- updated active documentation;
- no secrets, local paths or unrelated changes;
- CI green before merge.

## Quality gates for a feature

- `just check-all` passes.
- Relevant tests cover the new behavior, including offline golden-render tests for
  audio/DSP changes and contract tests for protocol changes.
- User docs (`docs/users/`) and developer docs (`docs/developer/`) are updated when
  behavior, configuration or commands change.
- `just check-docs`, `just check-versions` and `just check-scripts` pass.
- `tasks.md` reflects completed work and any deliberate follow-up is documented in the
  PR or a new issue.
