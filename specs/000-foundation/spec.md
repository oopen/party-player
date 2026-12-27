# Feature Specification: M0 Foundation and Walking Skeleton

**Feature Branch**: `feature/000-foundation`

**Created**: 2026-12-25

**Status**: Draft

**Input**: M0 foundation: repository workspace, governed Spec Kit setup, party-core walking skeleton and go/no-go spikes

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Fair queue domain works offline (Priority: P1)

A developer can exercise the party domain without audio hardware, network, or UI: participants
join, submit proposals, advance through rounds, open a skip motion on the current track only, and
reach a deterministic outcome under the validated majority rules.

**Why this priority**: The fair-turn scheduler and skip rules are the product's differentiator
and the contract every other crate depends on. Proving them first de-risks all later work.

**Independent Test**: Run `cargo test -p party-core` and confirm deterministic unit/property tests
cover rotation, bounded pending proposals, skip threshold, motion expiry and audit entries.

**Acceptance Scenarios**:

1. **Given** four participants with pending proposals, **When** rounds advance, **Then** each
   participant receives at most one turn per round, the starting participant rotates each round,
   and a participant without a proposal is skipped without blocking others.
2. **Given** a currently playing track and an open skip motion, **When** strictly more than half
   of active participants vote yes, **Then** the motion passes; if yes cannot exceed half, it is
   rejected; a motion never applies to a queued track.
3. **Given** a passed skip motion, **When** the track ends or a transition starts, **Then** the
   motion expires and cannot affect the next track.

### User Story 2 - Reproducible workspace and Spec Kit governance (Priority: P2)

A contributor can clone the repository, understand the architecture and rules, install pinned JS
dependencies, and run Rust tests with one documented command per workspace.

**Why this priority**: Parallel crate work and subagent worktrees require stable, documented
contracts and reproducible commands.

**Independent Test**: `cargo test --workspace` passes; `pnpm install` and `pnpm -r test` succeed;
Spec Kit artifacts and ADRs exist and contain no unresolved placeholders.

**Acceptance Scenarios**:

1. **Given** a clean checkout, **When** the contributor runs the documented commands, **Then**
   the workspace builds and tests pass without network access beyond dependency fetch.
2. **Given** the Spec Kit constitution, **When** a new behavior is proposed, **Then** an ADR or
   spec records the decision and the M0 gates that apply.

### User Story 3 - M0 go/no-go evidence is recorded (Priority: P3)

The project owner can read a single M0 gate document showing each spike, its measured result,
its pass threshold, and the fallback if the gate fails.

**Why this priority**: The full MVP is delivered in one block; gates prevent building on an
unproven foundation.

**Independent Test**: `docs/m0-gates.md` lists every gate, owner, method, threshold, status, and
fallback; executed spikes include raw evidence and dates.

**Acceptance Scenarios**:

1. **Given** a spike that is not yet executable in the current environment, **When** the gate
   document is reviewed, **Then** it is explicitly marked pending with the reason and the next
   action, never silently assumed passed.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The workspace MUST be a Cargo workspace with crates `party-core`, `party-node`,
  `party-toolchain`, `party-media`, `party-audio`, `party-protocol`, `party-server`, and
  `party-sim`; M0 MUST deliver compiling, tested `party-core` logic and minimal compiling stubs
  for the remaining crates (or omit a stub until its spec starts, documented in the plan).
- **FR-002**: `party-core` MUST implement `ParticipantId`, `TrackId`, `Proposal`, `Round`,
  `Turn`, `FairTurnScheduler`, `SkipMotion`, `SkipVote`, `VoteOutcome`, and `AuditEntry` as pure,
  serializable domain types with no I/O.
- **FR-003**: Scheduling MUST assign at most one turn per participant per round, rotate the
  starting position each round, skip participants with no pending proposal without blocking,
  preserve submission order within a participant, and cap pending proposals per participant.
- **FR-004**: Skip voting MUST be scoped to the currently playing track instance, enforce the
  grace window, open only one motion per track instance, pass on `yes > active / 2`, reject when
  the threshold becomes unreachable, and expire on track change or transition start.
- **FR-005**: `party-core` MUST expose deterministic audit entries for host overrides, vote
  outcomes, and motion lifecycle events.
- **FR-006**: The repository MUST use git-flow (`main`, `develop`, `feature/*`, `release/*`,
  `hotfix/*`), Spec Kit, English artifacts, and Conventional Commits.
- **FR-007**: A root README, architecture document, ADR log, and M0 gate document MUST exist and
  be consistent with the constitution; no placeholders may remain in the constitution.
- **FR-008**: CI-ready commands MUST be documented for Rust (fmt, clippy, test) and JavaScript
  (pnpm workspace install, test); a local `justfile` MAY wrap them.
- **FR-009**: `docs/m0-gates.md` MUST enumerate extraction, audio/Opus, rhythm analysis,
  OpenTunnel WebSocket longevity, toolchain verification/rollback, mDNS conflict handling, and
  QR join usability, each with method, threshold, status, and fallback.
- **FR-010**: No secrets, invite tokens, or personal data may be present in logs, fixtures, mDNS
  TXT records, or committed files.

### Key Entities

- **Participant**: party-scoped identity that may propose and vote; has presence/active status.
- **Proposal**: pending submission of a track by a participant.
- **Round / Turn**: fairness cycle and the grant for one proposal to play.
- **SkipMotion / SkipVote**: current-track-only ballot with grace window, threshold and expiry.
- **AuditEntry**: immutable record of host override, vote outcome or lifecycle event.
- **M0 Gate**: a measurable assumption with pass threshold and fallback.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: `cargo test -p party-core` passes with at least 15 focused tests, including
  property tests over scheduler fairness and majority outcomes.
- **SC-002**: A participant with no proposal never delays a round; every participant with a
  pending proposal gets exactly one turn per round (verified by tests).
- **SC-003**: Every skip vote scenario (pass, reject, unreachable, wrong track, expiry after
  transition) has an explicit automated test.
- **SC-004**: A new contributor can go from clone to passing `cargo test --workspace` and
  `pnpm -r test` using only the README commands.
- **SC-005**: The M0 gate document covers all seven gates with a status and fallback; no gate is
  marked passed without recorded evidence.

## Assumptions

- Planning decisions from the discovery phase are authoritative: Web-first guests, no libp2p or
  native guest app in the MVP, yt-dlp nightly default with full self-managed toolchain, optional
  Invidious, Tauri 2 + SvelteKit 3 SPA, Auto-DJ Smart profile without time-stretch.
- M0 runs in a Linux development environment (aarch64) without speakers; audio-device dependent
  gates may be marked pending with a concrete follow-up.
