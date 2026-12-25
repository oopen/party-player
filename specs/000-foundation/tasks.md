# Tasks: M0 Foundation and Walking Skeleton

**Input**: Design documents from `specs/000-foundation/`

**Prerequisites**: plan.md, spec.md

## Phase 1: Repository and governance

- [x] T001 Initialize git repository with `main`, configure git-flow (`main`, `develop`, `feature/*`, `release/*`, `hotfix/*`) and create `feature/000-foundation`.
- [x] T002 Initialize Spec Kit 1.5.1 with the `opencode` integration; track `.specify/` and `.opencode/commands/`.
- [x] T003 Write `.specify/memory/constitution.md` v1.0.0 (English, no placeholders).
- [x] T004 Create `specs/000-foundation/spec.md`, `plan.md`, `tasks.md`.
- [x] T005 Write `docs/architecture.md`, `docs/adr/0001-foundation-decisions.md`, `docs/m0-gates.md`.
- [x] T006 Add root tooling: `justfile`, `.editorconfig`, CI workflow skeleton (`.github/workflows/ci.yml`).

## Phase 2: Workspace foundation

- [x] T007 Create root `Cargo.toml` workspace with shared lint/profile settings and `rust-toolchain.toml` pinned to 1.100.1.
- [x] T008 Create `pnpm-workspace.yaml` and root `package.json` with placeholder scripts (documented as M0 scaffolding; apps/packages arrive in later specs).
- [x] T009 Create `crates/party-core` manifest and module layout (`ids`, `party`, `scheduler`, `vote`, `audit`).

## Phase 3: party-core domain (P1)

- [x] T010 Implement deterministic ID newtypes and core entities (`Participant`, `Proposal`, `PlaybackId`, `TrackRef`) in `party-core` [FR-002].
- [x] T011 Implement `FairTurnScheduler`: rounds, rotating start, one turn per participant per round, skip empty participants, pending cap, newcomer rule [FR-003].
- [x] T012 Implement `SkipMotion`/`SkipVote`/`VoteOutcome`: current playback scope, grace window, strict-majority-of-active threshold, early rejection, expiry [FR-004].
- [x] T013 Implement `AuditEntry`/`HostAction` and event emission [FR-005].
- [x] T014 Unit tests for scheduler and voting edge cases [SC-002, SC-003].
- [x] T015 Property tests (`proptest`) for fairness and majority invariants [SC-001].

## Phase 4: M0 gates and verification

- [x] T016 Run `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`; record results.
- [x] T017 Run `pnpm install` and `pnpm -r test` (root placeholder) and record results.
- [x] T018 Fill `docs/m0-gates.md`: mark environment-executable gates passed with evidence; audio/network/mobile gates pending with next action [FR-009, SC-005].
- [x] T019 Review constitution compliance and commit tasks; update README status/commands.

## Dependencies and order

- T005–T009 can run in parallel after T004.
- T010 → T011/T012/T013 → T014/T015 → T016.
- T018 after T016/T017.

## Implementation strategy

M0 delivers a compiling, tested `party-core` crate and the documented engineering foundation.
No audio, media, network or UI implementation is started here; each subsequent spec creates its
crate/app and runs its own Spec Kit flow on a `feature/<id>-<slug>` branch from `develop`.
