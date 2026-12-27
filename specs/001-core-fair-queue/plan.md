# Implementation Plan: Core Fair Queue — Lobby and Auto-DJ Director

**Branch**: `feature/001-core-fair-queue` | **Date**: 2026-12-25 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `specs/001-core-fair-queue/spec.md`

## Summary

Extend the pure `party-core` crate with (1) a deterministic lobby for host-approved admission and
(2) the pure Auto-DJ Director that scores feasible transition strategies and returns explainable
timing/effects decisions. No audio, I/O, network or UI code is added here.

## Technical Context

**Language/Version**: Rust 1.100.1, edition 2024. Existing dependencies only (`serde`,
`thiserror`, `proptest` for tests). No new runtime dependency.

**Storage**: none (core stays I/O-free).

**Testing**: unit tests + property tests over timing invariants and candidate gating.

**Constraints**: determinism (integer scores, fixed candidate order), no panics on user input,
no time-stretch, always-fade invariant, English docs/comments.

## Constitution Check

- Fairness/transparency: decisions include reasons; lobby validates names and arrival order.
- Audio integrity: overlapping candidates gated by BeatGrid confidence and BPM tolerance; no
  time-stretch; FadeOutIn always available.
- Test-first: pure functions fully tested without hardware.
- Security/privacy: no secrets handled; deterministic identifiers.

## Design

### Lobby (`crates/party-core/src/lobby.rs`)

- `JoinPolicy::{Open, ApprovalRequired, Closed}` (default `ApprovalRequired`).
- `JoinRequest { participant, display_name, sequence }`.
- `Lobby`:
  - `request_join(&mut self, participant, display_name) -> Result<JoinOutcome, LobbyError>`:
    trim and validate display name (1..=32 chars after trim), reject closed, duplicate pending,
    already approved; `Open` admits immediately, `ApprovalRequired` queues by `sequence`.
  - `approve(&mut self, participant) -> Result<JoinRequest, LobbyError>` (pending -> approved).
  - `reject(&mut self, participant) -> Result<JoinRequest, LobbyError>` (pending removed).
  - `pending_requests() -> Vec<&JoinRequest>` (arrival order), `approved_members()`.
- Audit events: `JoinRequested`, `JoinAdmitted`, `JoinRejected` added to `AuditEvent`.

### Auto-DJ (`crates/party-core/src/autodj.rs`)

Data:
- `BeatGrid { bpm, beats, downbeats, confidence }`.
- `CuePoint { time_secs, confidence }`.
- `TrackAnalysis { duration_secs, grid: Option<BeatGrid>, intro_cue: Option<CuePoint>,
  intro_energy: f32, outro_energy: f32, low_band_energy: f32 }` (energies clamped 0..=1 at use).
- `AutoDjSettings { profile, intro_cut_enabled, crossfade_bars, bpm_tolerance_pct, fade_in_secs,
  fade_out_secs, min_grid_confidence, min_intro_cue_confidence, max_early_cut_secs }`.
- `TransitionDecision { style, outgoing_start_secs, outgoing_end_secs, incoming_play_at_secs,
  incoming_start_secs, overlap_secs, fade_in_secs, fade_out_secs, crossfade_bars, effects, score,
  reasons }`.
- `TransitionEffect::{BassSwap, FilterSweep}`.

Timing helpers:
- Crossfade length = `crossfade_bars * 4 * 60 / bpm_out` clamped to 2..=6 s.
- Outgoing handoff downbeat `D`: latest downbeat `<= duration_out - crossfade_len`; require
  early cut `duration_out - (D + crossfade_len) <= max_early_cut_secs` (8 s).
- Phrase bonus if downbeat index `% 4 == 0`.
- Incoming start: 0.0 unless `intro_cut_enabled` and trusted cue within `min(30 s, 20 % duration)`.
- Candidate rules:
  - `FadeOutIn`: always; outgoing fade `[max(0, dur - fade_out), dur]`, incoming plays at
    outgoing end, incoming start = effective cue, fade-in 1.5 s, score 0 (fallback).
  - `BeatAlignedFade` (Smooth/Smart): outgoing last downbeat near natural end (early cut <=
    max_early_cut_secs); fade-out ending on that downbeat, incoming plays there, no overlap.
  - `CrossfadeBarAligned` (Smooth/Smart): overlapping preconditions + handoff downbeat.
  - `BassSwapCrossfade` (Smart): crossfade preconditions + low_band_energy >= 0.35 on both
    tracks; effect `BassSwap { low_shelf_hz: 200, cut_db: -12, swap_at_fraction: 0.5 }`.
  - `FilterSweepCrossfade` (Smart): crossfade preconditions + outro_energy >= 0.65 (and incoming
    intro_energy >= 0.4? use only outro energy to keep simple) with effect
    `FilterSweep { low_pass_start_hz: 20000, low_pass_end_hz: 1000 }`.
  - `DownbeatCut` (Smart): outgoing downbeat within last 8 s, outro_energy >= 0.65, incoming
    intro_energy >= 0.5, incoming start near 0 or trusted intro cue; outgoing fade 0.6 s ending
    at downbeat, incoming starts there; incoming fade-in 0.3 s; no overlap.
- Scoring (integer): base points per style + BPM proximity (overlap) + grid confidence + phrase
  bonus + energy/bass gates. Highest score wins; ties broken by fixed priority order:
  BassSwap > Crossfade > FilterSweep > DownbeatCut > BeatAlignedFade > FadeOutIn.
- Serialization: all public types derive `Serialize`/`Deserialize`.

### Files

- `crates/party-core/src/lobby.rs` (new)
- `crates/party-core/src/autodj.rs` (new)
- `crates/party-core/src/audit.rs` (add join events)
- `crates/party-core/src/lib.rs` (exports)
- `crates/party-core/tests/autodj_properties.rs` (new property tests)

## Risks

- Scoring weights are heuristics; kept explicit and testable so tuning does not change invariants.
- Actual intro/outro cue extraction belongs to `party-media`; core only validates supplied cues.
- Real-world BPM/downbeat accuracy is an M0 gate (G3); fallback FadeOutIn remains guaranteed.
