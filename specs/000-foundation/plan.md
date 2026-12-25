# Implementation Plan: M0 Foundation and Walking Skeleton

**Branch**: `feature/000-foundation` | **Date**: 2026-12-25 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `specs/000-foundation/spec.md`

## Summary

Bootstrap the party-player monorepo and lock the engineering foundation: constitution, Spec Kit,
git-flow, workspace layout, documentation, CI-ready commands, and a pure Rust `party-core`
walking skeleton covering the fair-turn scheduler and current-track-only skip voting. Record
M0 go/no-go gates and run the subset that is executable in the current headless environment.

## Technical Context

**Language/Version**: Rust 1.100.1 (Cargo workspace) + TypeScript on Node 26.15.1 (pnpm 12.30.1)

**Primary Dependencies**: `party-core` is dependency-light (serde, thiserror, uuid or ULID-style
ids if needed; prefer no random ids in core for determinism — callers supply ids). Frontend
scaffold deferred to its spec; M0 defines workspace plumbing only.

**Storage**: none in M0 (SQLite WAL arrives with `party-node` persistence spec)

**Testing**: `cargo test --workspace`, property-based tests via `proptest` for scheduler/voting
invariants.

**Target Platform**: desktop Master (Linux/Windows/macOS); M0 verified on Linux aarch64.

**Project Type**: monorepo — Rust workspace (`crates/`) + pnpm workspace (`apps/`, `packages/`).

**Performance Goals**: scheduling/vote resolution is O(participants + proposals) and pure; no I/O.

**Constraints**: deterministic core; no panics on malformed/empty input; English artifacts;
no secrets; no assumptions about external libraries without official docs.

**Scale/Scope**: M0 only: constitution, Spec Kit flow, workspace scaffold, `party-core` domain
skeleton + tests, architecture/ADR/M0 gate docs. No audio, media, network or UI implementation yet.

## Constitution Check

- Local-first, single authority: core types encode Master authority; no guest mutation logic.
- Fairness/transparency: scheduler and vote rules are pure and audited via domain events.
- Test-first: every core rule has unit/property tests; no hardware/network required.
- Security/privacy: no secrets in fixtures/logs; no external exposure in M0.
- Documentation-first: versions/paths recorded; spikes with pending status explicitly tracked.
- Scope: no feature outside M0; future crates are placeholders only if they compile and are
  documented as scaffolding, otherwise created by their own specs.

## Project Structure

### Documentation (this feature)

```text
specs/000-foundation/
├── plan.md
├── spec.md
└── tasks.md
docs/
├── architecture.md
├── m0-gates.md
└── adr/0001-foundation-decisions.md
.specify/memory/constitution.md
```

### Source Code (repository root)

```text
Cargo.toml                      # workspace manifest, shared lints/profile
crates/
└── party-core/
    ├── Cargo.toml
    └── src/
        ├── lib.rs
        ├── ids.rs              # ParticipantId, TrackId, ProposalId, PlaybackId
        ├── party.rs            # Participant, TrackRef, Proposal, state enums
        ├── scheduler.rs        # FairTurnScheduler, Round, Turn, queue derivation
        ├── vote.rs             # SkipMotion, SkipVote, VoteOutcome, grace logic
        └── audit.rs            # AuditEntry, HostAction
pnpm-workspace.yaml
package.json                    # root scripts (placeholder for apps/packages)
justfile                        # documented dev commands
```

Not in M0: `apps/master`, `packages/ui`, other crates — created by their own specs. The README
layout describes the target; M0 creates only `party-core`.

## Phase 0 — Research and gates

- Record validated stack/version snapshot (2026-12-25) and reference links in `docs/architecture.md`.
- Create `docs/m0-gates.md` with seven gates, thresholds, statuses and fallbacks.
- Execute only environment-feasible checks: workspace build/tests, license/version metadata.
  Gates requiring audio hardware, network extraction, OpenTunnel, mobile devices stay `pending`
  with explicit next actions (never marked passed by assumption).

## Phase 1 — Design

### Domain model (pure Rust)

- `ParticipantId`, `TrackId`, `ProposalId`, `PlaybackId` newtypes over strings for deterministic
  tests (no RNG in core).
- `Participant { id, display_name, active, pending: Vec<Proposal> }`; active status is supplied
  by the application layer.
- `Round { number, order: Vec<ParticipantId>, cursor }`; initial order supplied (drawn by the app
  layer); each next round rotates the order left by one, newcomers appended according to a
  documented rule (inserted after rotation, before shuffle-free stable order).
- `FairTurnScheduler` owns rounds/turns and derives the upcoming queue:
  - each participant gets at most one turn per round (their oldest pending proposal);
  - participants with no pending proposals are skipped without blocking;
  - proposal cap per participant (default 3) enforced on submission;
  - deterministic `next_turn()` returns `Option<Turn>` or `EndOfRound`.
- `SkipMotion` state: `Open`, `Passed`, `Rejected`, `Expired`. Scoped to `PlaybackId`.
  - `open(playback, elapsed, active_participants, grace)` -> error if within grace, if motion
    already open/closed for this playback, or no active participants.
  - `cast_vote(participant, choice)` -> validates participant is in the active snapshot; one
    final vote per participant; recompute outcome: `yes > active / 2` => Passed;
    `yes + remaining <= active / 2` => Rejected; else Open.
  - `expire_on_track_change()` -> Expired.
- `AuditEntry` records host overrides, vote opened/passed/rejected/expired, proposal added /
  played / skipped.

### Tests

- Unit tests for rotation, skip of empty participants, newcomer handling, cap enforcement.
- Property tests (proptest): no participant gets two turns before every eligible participant has
  had one; total turns per round == eligible participants; vote never passes unless
  `yes > active / 2`; passed motion always has majority; removal of a voter never turns a
  rejection into a pass.
- `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace`.

## Risks

- Domain rules may evolve when persistence/Auto-DJ arrive; keep `party-core` I/O-free and version
  its serialized events so later crates can migrate.
- Concrete "active participant" definition (presence heartbeat vs recent interaction) is left to
  `party-node`/guest-web; core accepts an explicit active set.
- M0 hardware/network gates cannot be executed in this environment; documented as pending.

## Complexity Tracking

No constitution violations.
