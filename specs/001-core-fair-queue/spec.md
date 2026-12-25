# Feature Specification: Core Fair Queue — Lobby and Auto-DJ Director

**Feature Branch**: `feature/001-core-fair-queue`

**Created**: 2026-12-25

**Status**: Draft

**Input**: Core fair queue completion: lobby and moderation rules plus deterministic Auto-DJ transition director

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Controlled admission to the party (Priority: P1)

A host chooses whether guests join immediately, wait for approval, or are refused. Pending
requests are kept in arrival order and can be approved or rejected deterministically.

**Why this priority**: Lobby approval and moderation are part of the validated MVP security
pack and are needed before the guest web spec can enforce admission.

**Independent Test**: `cargo test -p party-core lobby` covers open, approval-required and closed
policies, duplicate requests, name validation, approval/rejection order and removal from pending.

**Acceptance Scenarios**:

1. **Given** an `ApprovalRequired` lobby, **When** two guests request to join, **Then** both
   are pending in arrival order and cannot submit proposals until approved.
2. **Given** a pending request, **When** the host approves it, **Then** the participant moves to
   the approved set and disappears from pending; rejecting removes it without approving it.
3. **Given** a `Closed` lobby, **When** a guest requests to join, **Then** the request is
   refused with an explicit `LobbyClosed` error; changing policy to `Open` admits new requests
   immediately.

### User Story 2 - Deterministic, explainable Auto-DJ decisions (Priority: P1)

For a pair of analysed tracks, the Auto-DJ Director selects the best feasible transition among
timed fades, beat-aligned fades, bar-aligned crossfades, bass swap, filter sweep and short
downbeat cut, and returns the exact timing, effects, score and reasons.

**Why this priority**: Auto-DJ is a core differentiator and its decision logic is pure domain
logic that must be provable without audio hardware before the playback engine consumes it.

**Independent Test**: `cargo test -p party-core autodj` verifies candidate selection, BPM gates,
profile restrictions, confidence gates, fallback and timing invariants on synthetic analyses.

**Acceptance Scenarios**:

1. **Given** two analyses with compatible BPM, reliable downbeats, near-end handoff and bass on
   both tracks, **When** the profile is `Smart`, **Then** the director selects
   `BassSwapCrossfade` with a 1-bar equal-power crossfade and the documented low-shelf effect.
2. **Given** analyses without a reliable `BeatGrid`, **When** planning any profile, **Then** the
   decision falls back to `FadeOutIn` with outgoing fade over the last 2 s and incoming fade-in
   over the first 1.5 s, never failing or blocking.
3. **Given** `Smooth`, **When** bass/energy conditions would allow `BassSwapCrossfade` or
   `DownbeatCut`, **Then** only fades and plain bar-aligned crossfade are eligible.
4. **Given** `Off`, **When** planning, **Then** the decision is always `FadeOutIn`.
5. **Given** BPM outside the tolerance, **When** planning, **Then** overlapping candidates are
   infeasible and the director selects a non-overlapping fallback (`BeatAlignedFade` or
   `FadeOutIn`).
6. **Given** intro cut enabled and a trusted conservative intro cue, **When** planning, **Then**
   the incoming start cue is used; with intro cut disabled (default), the incoming track starts
   at 0.0 s.

### User Story 3 - Auditable lobby events (Priority: P2)

Every lobby request and decision can be recorded in the append-only audit log.

**Independent Test**: `AuditLog` records join request, admission and rejection with monotonic
sequences.

**Acceptance Scenarios**:

1. **Given** an audit log, **When** lobby events are recorded, **Then** sequence numbers remain
   strictly monotonic and events round-trip through serde.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: `party-core` MUST provide a pure `Lobby` with `JoinPolicy` (`Open`,
  `ApprovalRequired`, `Closed`), pending requests, approved members and deterministic
  approve/reject operations.
- **FR-002**: Display names MUST be trimmed, non-empty and at most 32 characters; duplicate
  pending requests and duplicate admissions MUST be rejected.
- **FR-003**: `party-core` MUST provide `AutoDjProfile` (`Off`, `Smooth`, `Smart`; default
  `Smart`), `AutoDjSettings`, `TrackAnalysis`, `BeatGrid`, `CuePoint`,
  `TransitionDecision`, `TransitionStyle` and `TransitionEffect`.
- **FR-004**: `AutoDjDirector::plan` MUST evaluate candidates in a fixed order and choose the
  highest integer score; ties break by the fixed candidate priority. Every decision MUST include
  human-readable reasons.
- **FR-005**: Overlapping candidates (`CrossfadeBarAligned`, `BassSwapCrossfade`,
  `FilterSweepCrossfade`) require both `BeatGrid`s at or above `min_grid_confidence`, valid BPM,
  and relative BPM difference at or below `bpm_tolerance_pct` (default 4 %).
- **FR-006**: `Smooth` allows only `FadeOutIn`, `BeatAlignedFade` and `CrossfadeBarAligned`;
  `Smart` additionally allows `BassSwapCrossfade` (requires low-band energy on both tracks),
  `FilterSweepCrossfade` (requires energetic outro) and `DownbeatCut` (requires energetic outro
  and intro and a downbeat near the incoming start); `Off` always selects `FadeOutIn`.
- **FR-007**: `FadeOutIn` MUST always be feasible: outgoing fade-out over the last
  `fade_out_secs` (default 2.0 s, clamped to track duration), incoming start at `0.0` (or intro
  cue), incoming fade-in `fade_in_secs` (default 1.5 s).
- **FR-008**: Intro cut MUST be disabled by default; when enabled, it only uses a cue with
  confidence at least `min_intro_cue_confidence` (default 0.8) and time at most
  `min(30 s, 20 % of incoming duration)`; otherwise the incoming start is `0.0`.
- **FR-009**: All decisions MUST be deterministic (no clocks, randomness, I/O) and serializable.
- **FR-010**: Lobby events MUST be representable in `AuditLog`.

### Key Entities

- **Lobby / JoinPolicy / JoinRequest**: admission control with arrival order.
- **BeatGrid / CuePoint / TrackAnalysis**: cached media analysis consumed by Auto-DJ.
- **AutoDjSettings / TransitionDecision / TransitionEffect**: configuration and explainable
  output of the Auto-DJ Director.

## Success Criteria *(mandatory)*

- **SC-001**: `cargo test -p party-core` adds at least 15 new tests covering lobby and Auto-DJ;
  all tests pass without audio hardware or network.
- **SC-002**: Every transition candidate has a passing scenario and an infeasible/fallback
  scenario; `FadeOutIn` is selected for missing grids.
- **SC-003**: For every overlapping candidate, tests assert `outgoing_end_secs <= duration_out`
  and `outgoing_end_secs - outgoing_start_secs == overlap_secs`.
- **SC-004**: No `unwrap`, `expect` or panic in non-test library code paths for user-supplied
  input.
