# Tasks: Smart Auto-DJ DSP, Bolder Transitions and Loudness Normalization

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (manual audio listening verification pending)

**Execution note**: Tasks marked **[Wave 2]** are implemented by the parallel Auto-DJ/DSP agent
inside `crates/party-audio/**` and `crates/party-core/src/autodj.rs`. Tasks marked **[Integration]**
touch `apps/master/src-tauri/src/lib.rs`, `crates/party-analysis/**`, `apps/master/src/**`,
`justfile` or docs and are scheduled by the lead/later waves to keep files disjoint. No builds,
tests or commits in Wave 2 agents; the lead/validator runs sequential `just` commands per roadmap.

## Phase 1 - Audit, dependency decision and contracts

- [ ] T001 **[Wave 2]** Record the FR-001 audit baseline in implementation notes (planned for
  `docs/developer/playback-and-autodj.md` by T030): current fades/filters/bass-swap/echo behavior
  and allocation points, dual-player/scheduler timing jitter, synchronous incoming preparation,
  legacy RMS/peak gain, offline real-time factor, live CPU/xruns/starved frames, attach latency,
  memory, planner call counts; record representative baseline numbers for FR-010 (FR-001).
- [ ] T002 **[Wave 2]** Run the time-boxed stable DSP library evaluation spike (`fundsp` latest
  stable vs custom DSP on pinned `biquad` 0.6.0) against FR-006 criteria (license, stable version,
  Rust 1.101 MSRV, Android aarch64/arm64 build, zero-allocation/real-time behavior, deterministic
  offline output, API/algorithm control, binary/compile footprint, maintainability); record exact
  version/date/metrics and decision for `docs/developer/versions.md`; default to extending custom
  DSP (FR-006).
- [x] T003 **[Wave 2]** Add additive `TransitionEffect` variants/optional fields in
  `crates/party-core/src/autodj.rs` (retain existing variants/JSON; add `Delay`, `Reverb`,
  `Saturation`, `Riser`, optional resonant Q where applicable) with documented sanitization ranges,
  serde defaults and legacy JSON parse tests (FR-007).
- [x] T004 **[Wave 2]** Add/additive document DSP algorithm version constants
  (`DSP_ALGORITHM_VERSION`, `EFFECTS_VERSION`, `LOUDNESS_ALGORITHM_VERSION`) and shared schedule/
  cache-key types; verify old serialized decisions/effects parse and round-trip unchanged (FR-006,
  FR-007).

## Phase 2 - Pure DSP effects and shared render core (``crates/party-audio``)

- [x] T005 **[Wave 2]** Implement `party-audio::effects` with preallocated per-channel state for
  sanitized delay/ping-pong/damped delay, reverb network (bounded tail), saturation (optional 2x
  oversampling), riser (seeded oscillator/noise + band sweep) and resonant biquad filters; enforce
  bounds, fixed processing order, wet fade/tail decay, finite sanitization and state flush; add
  unit tests for sanitization, bounds, memory caps, impulse/sine/noise behavior and determinism
  (FR-007, FR-008).
- [x] T006 **[Wave 2]** Extend `TransitionAutomation`/`DeckProcessor` or new effect schedules to
  consume the new effects and precompute control-rate curves (fixed control interval) for gains,
  filter cutoffs/Q, bass-swap steps and effect envelopes; keep legacy accessor semantics/tests and
  sanitization deterministic (FR-002, FR-008).
- [x] T007 **[Wave 2]** Introduce `TransitionMixRenderer` (pure block-based dual-deck mix, one
  sample clock, shared scratch/control tables, master limiter hook) and make
  `render_transition_pcm` a thin wrapper over it; preserve sequential/overlap timing, incoming
  continuation, mono/stereo and 44.1/48 kHz behavior; add tests matching existing render tests and
  no-limiter/unlimited test hook if needed for equivalence checks (FR-002, FR-004, FR-009).
- [x] T008 **[Wave 2]** Implement `party-audio::loudness` streaming EBU R128 meter (K-weighting,
  400 ms/75% overlapping blocks, absolute/relative gating, short/silence/non-finite handling,
  multichannel downmix rules) and 4x oversampled true-peak detector with preallocated state; add
  synthetic reference-vector tests (`-23 LUFS` 1 kHz sine, gated bursts, inter-sample peaks,
  mono/stereo, short/invalid input) with documented tolerances (FR-015).
- [x] T009 **[Wave 2]** Implement pure `GainPlan`/gain calculation and cache key/value types
  (target `-16 LUFS`, `-9..+6 dB`, `-1.5 dBTP` predicted headroom, linear clamp `0.25..=2.0`,
  legacy RMS/peak fallback, version/source fields) plus unit tests for clamping/fallback/invalid
  inputs/consistency with legacy behavior when loudness is absent (FR-016).
- [x] T010 **[Wave 2]** Implement `party-audio::limiter` deterministic lookahead true-peak
  limiter (4x oversampled detection, ~5 ms lookahead, ~100 ms release, `-1.0 dBTP` default,
  transparent below ceiling, finite clamp and deterministic diagnostics); add tests for
  correlated full-scale overlap, impulses, wet-effect peaks, bypass transparency, bounded output
  and NaN/Inf safety (FR-017).
- [x] T011 **[Wave 2]** Integrate the limiter and per-deck gain plan into `TransitionMixRenderer`
  output (after mix/effects, before user volume) and add tests that correlated/wet full-scale
  transitions stay at or below the ceiling while quiet material remains transparent; document
  limiter placement/order and single-track usage behavior (FR-008, FR-017).

## Phase 3 - Bounded preload and real-time guarantees

- [x] T012 **[Wave 2]** Implement `party-audio::preload` core limits/state/handle APIs
  (`PreloadLimits`, cancellation token, bounded frame/byte caps, at most one active preload,
  state transitions) with pure tests for caps/cancel/replace/drop memory release (FR-005).
- [x] T013 **[Wave 2]** Implement the rodio-feature preload worker path: open/seek to
  `incoming_start_secs`, decode up to the bounded window into recycled preallocated chunks,
  prepare incoming curves/DSP/gain, and expose adoption by `start_tail_transition*` without
  reopening/restarting the cue; fall back cleanly when pending/failed/not ready; tests for
  cancellation mid-decode, adoption equivalence, no full-track read and race fallback (FR-005).
- [x] T014 **[Wave 2]** Replace live transition playback in `playback.rs` with the shared
  sample-clocked renderer on the producer thread feeding bounded recycled PCM blocks to the output
  path; preserve `AudioPlayer` public APIs (play/start tail transition, promote incoming, cancel
  pending, chain, pause/resume, volume, stop, seek outcomes/promotion, transition status) and add
  state-machine tests including sample-accurate incoming start, promotion and chained
  transitions (FR-003, FR-004, FR-018).
- [x] T015 **[Wave 2]** Remove blocking/allocating operations from the steady-state live and
  render paths: preallocate all buffers/effects/limiter/scratch, replace producer hook mutex
  cloning with bounded non-blocking/atomic update, bound supported channels/sample rates/memory
  with clear preflight errors; add a counting-allocator test asserting zero steady-state
  allocations/frees in block render and live source pulls (FR-003, FR-004).
- [x] T016 **[Wave 2]** Implement bounded plan/curve caching types in `party-core`/`party-audio`:
  `PlanCacheKey` + bounded LRU (`plan_cached`/cache wrapper) and `AutomationCacheKey` + byte-capped
  curve cache with Arc sharing, deterministic hit/miss counters and key/invalidation/bounds/
  determinism tests (FR-014).

## Phase 4 - Bolder Smart planner, mix modes and new styles

- [x] T017 **[Wave 2]** Add `AutoDjMixMode::{Balanced, Bold}` (default Balanced),
  settings/plan/decision/options additive fields and serde defaults; resolve mode precedence
  (forced style > forced mode > party mode), document Smooth/Off ignore mode and keep existing
  planner function wrappers backward compatible; add serialization/backward-compat/mode-precedence
  tests (FR-011, FR-013).
- [x] T018 **[Wave 2]** Add `TransitionStyle::ReverbBlend` and `TransitionStyle::RiserBuild`
  appended to `ALL` with stable keys/labels/priorities and candidate generation using the new
  effects, respecting existing grid/cue/cut/min-play/overlap/BPM/key/vocal gates; add legacy
  `ALL`/key/label/JSON compatibility tests (FR-013).
- [x] T019 **[Wave 2]** Implement the richer Smart recipe/scoring model: multiple feasible
  recipe/effect-stack variants per style, deterministic score components (BPM/key/grid/cue/energy
  trajectory/bass/vocal/effect fit/novelty-history/risk), bounded recent-history input, Bold vs
  Balanced weights, stable tie-breaks and explainable score/effects reasons; keep Smooth/Off exact
  and all Smart safety gates hard; add unit/property tests for determinism, safety gates unchanged,
  Balanced/Bold distinctions, diversity and new recipes (FR-012).
- [x] T020 **[Wave 2]** Update Smart decision/options explainability and forced-style/mode
  behavior (manual selection reasons, unavailable reasons, score breakdown/effect listing),
  ensuring legacy decision fixtures and future/seek replan behavior remain valid; add/adjust
  planner tests (FR-011, FR-012, FR-018).

## Phase 5 - Golden audio tests and performance benchmarks

- [x] T021 **[Wave 2]** Build the offline golden-render test suite and compact fixtures under
  `crates/party-audio/tests/fixtures/golden/`: all existing styles, each new effect/recipe,
  limiter/clip cases, mono/stereo, 44.1/48 kHz, silence/impulse/sine/deterministic-noise/edge
  sanitization; versioned reference hashes + tolerance metrics; same-platform determinism and
  fixture/version documentation; keep tests fast/hardware-free and provide fixture-generation
  procedure (FR-009, FR-019).
- [x] T022 **[Wave 2]** Add golden/planner/effects tests for new styles/recipes, EBU R128/true-peak
  vectors, limiter ceilings/transparency, loudness gain fallback, cache invalidation/bounds,
  preloader cancellation/adoption, zero-allocation path and legacy JSON; verify no audio hardware
  or network is required (FR-015, FR-017, FR-019).
- [ ] T023 **[Wave 2]** Add the lightweight benchmark harness (built-in timing/`black_box`, no new
  dependency by default) covering single/dual deck, each effect/recipe, limiter, loudness meter,
  plan/curve cache hit/miss, preload decode/seek, allocations/memory; output table and coarse
  budgets/baseline comparison; provide invocation notes for the lead to wire `just bench-audio`
  (FR-001, FR-010).
- [x] T024 **[Integration — lead/justfile]** Add the `just bench-audio` recipe (and any test
  wiring for new party-audio suites if needed) and run benchmark/baseline comparisons on the
  reference environment; record results (FR-010).

## Phase 6 - Master, analysis and UI integration (lead/later waves)

- [x] T025 **[Integration — analysis]** Wire the pure loudness meter into the existing
  `party-analysis` DSP decode pass (no second full decode), add optional serde-defaulted
  `integrated_lufs`, `true_peak_dbfs`, `loudness_version` fields to `TrackAnalysisData` and keep
  sidecar schema v2 compatibility/validation; implement lazy/background measurement path for
  legacy records without rewriting sidecars in place; add analysis tests (FR-015, FR-016).
- [x] T026 **[Integration — Master]** Wire settings/DTO/commands for `mix_mode` and per-handoff
  mode override beside existing style override (same next-track lifecycle, precedence,
  sanitization, guest isolation); expose effective mode/source, score components and effects in
  transition insights/options; keep existing override API and plan behavior compatible; add Tauri
  tests (FR-011, FR-018).
- [x] T027 **[Integration — Master]** Integrate bounded plan/curve caches, bounded preload
  lifecycle into `PlannedMix`/controller ticks (cancel on plan/next/seek/queue/profile/override
  changes, adopt on attach, fallback on not ready/error), and cached loudness gains with fallback
  for single playback/transition decks; replace per-tick replanning where inputs are unchanged;
  keep seek/replan/promotion/chaining/fallback behavior and Off/Smooth unchanged; add integration
  tests for cache reuse/invalidation, preload cancellation/adoption/fallback, gain cache and
  limiter path (FR-004, FR-005, FR-014, FR-016, FR-017, FR-018).
- [x] T028 **[Integration — Master UI]** Add localized (English source, i18n-ready) mix-mode
  selection and per-handoff mode/style override controls plus effective mode/effect/score
  diagnostics where appropriate; ensure Smooth/Off presentation remains unchanged and no guest
  surface exposes admin operations (FR-011, FR-018).
- [x] T029 **[Integration — Master]** Confirm single-track output uses the shared renderer/limiter
  semantics with exact seek/promotion/volume behavior and no reported-position drift; verify live
  transition start alignment is sample-accurate and no XRUN/starved-frame regression (FR-003,
  FR-004, FR-017, FR-018).

## Phase 7 - Documentation, version record and validation

- [x] T030 **[Integration — docs]** Update `docs/developer/playback-and-autodj.md` with the audit
  baseline, DSP processing order/effects/limits, shared sample-clocked renderer, preload bounds/
  cancellation/fallback, mix modes/scoring/recipes/new styles, plan/curve/gain cache keys and
  invalidation, EBU R128/gain/limiter behavior, golden render/bench procedure and remaining
  limitations (FR-001, FR-020).
- [x] T031 **[Integration — docs]** Update `docs/developer/versions.md` with the stable `fundsp`
  evaluation date/version/outcome (or exact-pinned adopted version), `biquad` 0.6.0 pinned status,
  algorithm/effects/loudness version constants and cache schema/version notes; update
  `docs/users/host-guide.md` for mix modes/overrides, richer effects, loudness/limiting and
  fallback/limitations; ensure no secrets/local paths (FR-006, FR-020).
- [x] T032 **[Integration — validator]** Run sequential validation: `just check-rust`,
  `just test-rust`, `just check-js`, `just test-js`, `just check-all`, `just test-all`,
  `just build-web`, `just check-docs`, and `just bench-audio`; fix failures sequentially; confirm
  golden fixtures/tolerances and version constants are consistent (FR-019, FR-020).
- [ ] T033 **[Integration — manual verification]** Perform local dev verification with real audio
  output: mixed-loudness tracks consistent without clipping, Smart Balanced/Bold and forced
  style/mode overrides selecting expected effects, sample-aligned transitions with bounded preload
  and clean cancellation/fallback on queue/seek changes, no XRUN/starved-frame regression, and
  Off/Smooth unchanged; record results (FR-019, FR-020).

## Convergence notes

Convergence notes: 10 transition styles, Balanced/Bold modes (persisted `mix_mode`, Transition sheet selector), delay/ping-pong/reverb/saturation/riser/filter effects, deterministic renderer, EBU R128 loudness/limiter/gain cache, bounded preload and golden/RT tests are implemented. The custom DSP path on pinned biquad 0.6.0 was kept instead of adopting fundsp; a dedicated `just bench-audio` benchmark recipe and manual listening verification remain open.
