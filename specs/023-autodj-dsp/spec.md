# Feature Specification: Smart Auto-DJ DSP, Bolder Transitions and Loudness Normalization

**Feature Branch**: `feature/023-autodj-dsp`

**Created**: 2026-12-29

**Status**: Draft

**Input**: Roadmap item 023 (`/home/user/.opencode/plan/roadmap-019-025.md`): enrich the custom
Auto-DJ DSP (echo, filters, saturation/effects, preallocation/zero-allocation), evaluate the stable
`fundsp` library versus extending the custom DSP, make Smart transitions bolder (style/effect choice
and scoring), cache mix plans/curves per pair and analysis version, add a bounded next-track
preload, normalize loudness with EBU R128 and clip protection with cached gains, allow explicit mix
mode choice/override, and provide deterministic offline golden renders plus performance benchmarks.

## Context and Problem Evidence

Inspection baseline on 2026-12-29 (details in
`docs/developer/playback-and-autodj.md`, `crates/party-audio/src/{automation.rs,fade.rs,playback.rs}`,
`crates/party-core/src/autodj.rs` and `apps/master/src-tauri/src/lib.rs`):

- **Current DSP**: `fade.rs` provides pure raised-cosine, linear and equal-power gain curves.
  `automation.rs` turns a `TransitionDecision` into deterministic per-deck schedules: gain
  envelopes, bass-swap low shelf (`biquad` 0.6.0 `DirectForm1`), outgoing low-pass sweep, incoming
  high-pass sweep and outgoing feedback echo (per-channel `Vec<f32>` delay line, 80 ms wet fade).
  `DeckProcessor` allocates its filter vectors and echo buffers at construction; the per-frame
  `process_frame` path does not grow collections, but it is tied to a single-deck design and has no
  master-bus protection. `render_transition_pcm` allocates the output/frame buffers and sums both
  decks without a limiter, so correlated full-scale material or wet effects can exceed `1.0`.
- **Current live execution**: `playback.rs` decodes on producer threads into bounded recycled PCM
  chunks; the cpal callback only consumes pre-decoded chunks. Transitions run two `rodio` players
  on the shared mixer and use a scheduler thread polling rendered position at rodio's ~5 ms control
  period to start the incoming deck, so cross-deck alignment has millisecond-scale jitter rather
  than sample accuracy. The incoming source is opened, seeked and prebuffered (~1 s) synchronously
  when the transition attaches (`start_tail_transition_with_gain`); there is no bounded next-track
  audio preload ahead of the mix window. Outgoing automation is attached through a mutex-protected
  hook polled every 8 frames on the producer thread.
- **Current planner**: `party_core::autodj::AutoDjDirector` is pure and deterministic with eight
  styles (`FadeOutIn`, `BeatAlignedFade`, `CrossfadeBarAligned`, `BassSwapCrossfade`,
  `FilterSweepCrossfade`, `DownbeatCut`, `LongBlend`, `EchoOut`) and fixed effects/constants per
  style. Smart applies cue-aware cuts and a minimum-play guard, but each style offers one recipe,
  scoring weights are mostly fixed constants with no novelty/energy-trajectory/effect-fit model, and
  there is no explicit mix-mode setting beyond Off/Smooth/Smart plus a per-handoff forced style.
- **Current caching**: the Master stores one `PlannedMix` per playback in memory and recomputes
  plans in `transition_options_for_snapshot` and on controller ticks; per-sample curves are
  evaluated live from constants/trig/`powf`; there is no pair+analysis-version plan/curve cache.
- **Current loudness handling**: the Master computes a static linear gain from `rms_dbfs` and
  `peak_dbfs` in the analysis record (`track_playback_gain`: target `-16 dBFS` RMS, ±6 dB
  correction, `-1.5 dBFS` peak headroom, clamp `0.5..=1.5`). There is no EBU R128 LUFS
  measurement, true-peak detection, loudness-algorithm version, gain cache or output limiter;
  `TrackAnalysisData` exposes only RMS/peak and the docs explicitly say no dynamic compression.
- **Dependency state**: `biquad` is exact-pinned at `0.6.0` in the workspace and documented in
  `docs/developer/versions.md`; no graph DSP library is currently adopted.
- **Roadmap boundary**: Wave 2 Auto-DJ/DSP work owns `crates/party-audio/**` and
  `crates/party-core/src/autodj.rs`; `apps/master/src-tauri/src/lib.rs`, `crates/party-analysis/**`,
  the Master frontend and the `justfile` are integrated by the lead/later waves to keep parallel
  agents on disjoint files (see plan and tasks ownership notes).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Consistent loudness without clipping (Priority: P1)

The host plays tracks from different sources and eras with very different mastering levels. Each
track and both decks of a transition are normalized to a consistent EBU R128 loudness target using
cached gains; the output mix bus has true-peak clip protection so crossfades, bass swaps, echo,
reverb, saturation and risers never clip or produce harsh overload. If loudness data is not yet
available, playback starts immediately with the legacy conservative gain and upgrades on the next
use without blocking or jumping the current track.

**Why this priority**: Level jumps and clipping are immediately audible at a party and undermine
every richer effect; safe fallback keeps playback non-blocking.

### User Story 2 - Bolder Smart mixes with explicit mix mode (Priority: P1)

With Smart Auto-DJ, the Director evaluates richer effect recipes (filter sweeps, bass swap, echo/
delay, reverb blend, saturation, riser) and scores musical fit, energy trajectory, effect
suitability, novelty/diversity and risk instead of a fixed one-recipe-per-style table. A host can
choose an explicit mix mode (Balanced by default, Bold) at party level and override the mode or
style for the next handoff; Bold produces more high-impact mixes when analysis supports them, while
all existing safety gates (minimum-play guard, Smart cut limits, confidence/vocal/key/BPM drift and
2-bar vocal overlap limits) still hold. Smooth and Off keep their current behavior. Decisions and
options explain the mode, score components, effects and why alternatives lost.

**Why this priority**: The roadmap asks for visibly bolder but explainable and controllable mixes.

### User Story 3 - Seamless live transitions and bounded preload (Priority: P1)

The next track is preloaded ahead of the mix window on a bounded background path (open, seek to
the incoming cue, decode a capped PCM window, prepare DSP state) and adopted when the transition
attaches, so the incoming deck starts sample-accurately with the outgoing deck on one shared render
clock. Preload is cancelled on queue/seek/profile/override changes, never buffers a whole track, and
degrades to the existing bounded synchronous preparation or a safe fade if it is not ready. The
real-time producer/render path allocates nothing, never blocks and never logs or performs I/O.

**Why this priority**: Richer effects and sample-accurate mixes must not add glitches, jitter,
stalls or unbounded memory.

### User Story 4 - Fast plan and curve reuse (Priority: P2)

When a pair of tracks is planned again (UI options, controller ticks, replay, re-analysis of an
unrelated track), the Master reuses a cached deterministic plan and precomputed control-rate
automation curves keyed by the pair's analysis version/fingerprint, settings, mix mode and DSP
version. Any analysis update, setting/mode/override change or algorithm version bump invalidates
the affected entries; caches are bounded and never serve stale plans after queue/seek changes.

**Why this priority**: Reduces repeated planning/curve/trig work and makes live production share
exactly the offline-tested representation.

### User Story 5 - Deterministic offline rendering and documented dependency choice (Priority: P2)

Engineers can render every style/effect/limiter offline from synthetic PCM without audio hardware
and compare against versioned golden fixtures; repeated renders are deterministic (bit-identical on
the same platform, tolerance-based across platforms) and benchmarked against real-time and CPU
budgets. A time-boxed evaluation of stable `fundsp` versus extending the custom DSP (pinned
`biquad` + preallocated primitives) is documented in `docs/developer/versions.md`; any adopted
library must be a stable release pinned in Cargo and pass the adoption gates.

**Why this priority**: Golden renders and benchmarks prevent silent regressions in richer DSP; the
stability policy requires an explicit, recorded dependency decision.

### User Story 6 - Existing profiles and safety behavior preserved (Priority: P1)

Off remains sequential fades only; Smooth remains fades and plain bar-aligned crossfades without
effects or cue-driven Smart cuts; legacy decisions/JSON/sidecars without new fields parse and
behave as before; missing/stale analysis or preload failures fall back to timed fades. Existing
seek/replan, promotion, chaining, guest isolation and Master-authority rules are unchanged.

**Why this priority**: Upgrades must not destabilize working parties or break existing contracts.

## Requirements

### DSP audit, architecture and real-time guarantees

- **FR-001 Audit baseline and budgets**: Before changing behavior, document the current custom DSP
  (fades, bass swap, low/high-pass sweeps, echo, buffer allocations, producer/callback split,
  dual-player scheduler jitter, synchronous incoming preparation, legacy static RMS/peak gain) and
  record baseline measurements for offline render throughput, live transition CPU/real-time factor,
  allocations per callback/block, preload memory and transition attach latency. Store the audit in
  the plan/implementation notes and `docs/developer/playback-and-autodj.md`.
- **FR-002 Pure deterministic DSP core with offline/live parity**: All transition DSP primitives
  (gain envelopes, biquad filters, delay, reverb, saturation, riser, limiter, loudness meter and
  automation curves) MUST live in pure, hardware-free `party-audio` modules that touch no audio
  device, thread, wall clock or filesystem. Offline rendering and live playback MUST call the same
  block/state machine for a given decision, sample rate, channel count and algorithm version, so
  an offline golden render represents what the live engine produces (aside from device/sample-rate
  adaptation and user volume).
- **FR-003 Zero-allocation, non-blocking real-time path**: Every effect, filter, delay line,
  reverb network, oversampler/limiter buffer, control-curve table and block buffer MUST be
  allocated and sized during preparation (bounded by documented maxima for channels, sample rate,
  delay/tail/reverb durations). While rendering live audio blocks on the producer/render thread and
  inside the cpal callback, the code MUST NOT allocate, free, take blocking locks, perform I/O, log
  per block or panic on valid input. Control updates (automation/volume/stop/seek cancellation) MUST
  use bounded preallocated/atomic or non-blocking message passing. A counting-allocator test and a
  benchmark MUST assert zero steady-state allocations in offline block processing and live source
  pulling.
- **FR-004 Shared transition render clock**: Live transitions MUST schedule both decks from one
  sample clock and mix them in the same deterministic renderer (including equal-power gain, effects
  and master-bus limiter) instead of starting the incoming deck from a polling scheduler thread
  with millisecond jitter. The renderer MUST preserve the existing timing semantics
  (`outgoing_start_secs`, `outgoing_end_secs`, `incoming_play_at_secs`, `incoming_start_secs`,
  overlap and effect windows), support single-track outgoing attachment at its current absolute
  position, chained promotion of the incoming deck, pause/resume, volume and cancellation/seek
  promotion, and output bounded recycled PCM blocks to the existing output backend. Unsupported
  channel counts/sample rates MUST be sanitized or rejected cleanly before real-time processing.
- **FR-005 Bounded preload of the next track**: Provide a cancellable next-track preload path that
  is triggered when a valid plan for the next cached track exists and there is time before the mix
  window. It MUST open the incoming source, apply `incoming_start_secs`, decode only a bounded PCM
  window (proposed default up to 4 s or 8 MiB per deck, whichever is smaller; at most one preload
  in flight), initialize its DSP/curves/gain, and make the prepared handle adoptable by the live
  transition without restarting decoding or resetting the cue. It MUST NOT buffer the full track,
  MUST be cancelled/replaced on queue, next-track, plan, mode/override, seek or profile changes
  (releasing its memory promptly), MUST run off the UI and audio threads with bounded priority, and
  MUST degrade to the existing bounded synchronous preparation or safe timed fade when not ready or
  when preparation fails. Preload work MUST be ignored if the track finishes/starts before use.
- **FR-006 Stable DSP dependency evaluation and versioning**: Evaluate in a time-boxed spike the
  option to adopt a stable Rust DSP graph library (candidate: current stable `fundsp`) versus
  extending the custom DSP on pinned `biquad` 0.6.0 with preallocated effect primitives. The
  evaluation MUST compare license, stable release/version, MSRV (Rust 1.101 workspace floor),
  Android aarch64/arm64 cross-compilation, zero-allocation/real-time behaviour, deterministic
  offline output, control over exact algorithms/coefficients, binary/compile footprint and
  maintainability. Proposed default decision: extend the custom DSP with preallocated primitives.
  If `fundsp` (or another DSP crate) is adopted, it MUST be a stable release pinned exactly in the
  workspace `Cargo.toml`, validated on all supported targets and documented in
  `docs/developer/versions.md`; alpha/beta/RC/nightly versions are forbidden. The evaluation date,
  exact version checked, metrics and final decision MUST be recorded in
  `docs/developer/versions.md`. Add explicit algorithm-version constants (for example
  `DSP_ALGORITHM_VERSION`, `EFFECTS_VERSION`, `LOUDNESS_ALGORITHM_VERSION`) used by caches and
  golden fixtures, and bump them when DSP/measurement behavior changes.

### Richer effects and golden renders

- **FR-007 Effect model and sanitization**: Extend the `party_core` transition effect contract
  additively and deterministically. Retain all existing `TransitionEffect` variants, JSON keys and
  field semantics (`BassSwap`, `FilterSweep`, `HighPassIn`, `EchoOut`), with optional/defaulted
  additive parameters (for example resonant Q for filter sweeps defaulting to the existing
  Butterworth response). Add sanitized effects for: general feedback delay (tempo-synced or
  explicit delay, feedback, wet mix, optional ping-pong and damping), reverb (deterministic
  comb/allpass or fixed FDN network with room size, damping, wet mix and bounded tail),
  saturation/harmonic drive (drive, dry/wet mix, optional fixed 2x oversampling) and riser
  (deterministic oscillator/noise band sweep with explicit seed, duration, start/end frequency and
  gain). All numeric parameters MUST be finite and clamped to documented safe ranges; invalid input
  MUST resolve to documented defaults without panic; every effect MUST have bounded state memory,
  CPU and tail duration, and MUST flush/zero state safely at end of window and on disabled paths.
  Legacy JSON without new fields MUST deserialize with previous behavior.
- **FR-008 Effect recipes and scheduling**: The Director MUST be able to attach validated effect
  stacks/recipes to candidates, scheduled on the correct deck and time window. Effects MUST be
  applied in a fixed documented order per deck (for example filter -> saturation -> gain -> delay/
  reverb send -> limiter) with deterministic parameter smoothing/control update rate, wet tails
  MUST decay to silence within the transition/outgoing end window, and no effect state may leak
  into the promoted incoming track unless explicitly scheduled to terminate cleanly. Wet/dry and
  output gain MUST be compensated so effects do not create unexpected level jumps before the
  limiter. Decision reasons MUST list the chosen effects and key parameters.
- **FR-009 Deterministic offline golden renders and tests**: Provide offline render APIs and
  committed compact golden fixtures covering every existing style, every new effect/recipe,
  combinations (bass swap + saturation, filter sweep + riser, echo/delay + reverb, long/reverb
  blend), stereo and mono, 44.1 kHz and 48 kHz, edge/sanitized decisions, silence, impulses, sine
  bursts, deterministic noise and correlated full-scale overlap for limiter/clip testing. Repeated
  renders MUST be deterministic; same-platform renders MUST be bit-identical and cross-platform
  acceptance MUST use documented numeric tolerance plus reference metrics/checksums (because libm
  transcendental ulps can vary). Fixtures and expected values MUST be tied to the DSP algorithm
  version; changing behavior requires an intentional version bump and fixture update. Tests MUST
  assert finite outputs, bounded peaks, bounded tails, envelope/filter/effect behavior, no
  simultaneous audio for sequential styles and legacy-effect equivalence within tolerance where
  unchanged.
- **FR-010 Performance benchmarks and budgets**: Provide a release benchmark harness (prefer a
  lightweight built-in `std::time`/`black_box` harness run through `just bench-audio`; avoid a new
  benchmark dependency unless a stable release is explicitly approved and documented) covering:
  single-deck processing, dual-deck mixed transitions, each effect primitive/recipe, limiter,
  loudness measurement, plan/curve cache hit vs miss, and preload decode/seek. Report real-time
  factor, CPU time per audio second, peak memory and allocations. Define and check regression
  budgets against the recorded baseline for supported desktop targets (and a bounded mobile budget
  where measurable); benchmarks must not require audio hardware. Do not regress real-time safety
  for Android/ARM.

### Bolder Smart transitions and explicit mix mode

- **FR-011 Explicit mix mode and overrides**: Add an explicit `AutoDjMixMode` (proposed variants:
  `Balanced` default and `Bold`; serde snake_case) to Auto-DJ settings, with additive/defaulted
  serialization. Smart honors the effective mode; Smooth and Off remain unchanged (mode ignored,
  no Smart cuts/effects). The plan/decision and Master DTOs MUST expose the effective mode and its
  source (party setting or per-handoff override); user-facing labels/messages stay externalized and
  i18n-ready. Preserve the existing per-handoff forced-style override and add explicit per-handoff
  mode override with a clear precedence (manual style override > manual mode override > party
  mode) and existing lifecycle (keyed to the next track, cleared on consumption/change/seek/stop as
  today). Invalid/unknown modes MUST fall back safely without panic. Master commands/UI wiring are
  additive; guests gain no admin controls.
- **FR-012 Bolder Smart scoring and selection**: Smart MUST generate and compare a richer
  deterministic candidate set: multiple feasible crossfade lengths/recipes enabled by analysis,
  existing styles plus new effect-bearing recipes, and effect-stack variants (for example
  saturation-lifted bass swap, resonant filter sweep with riser, echo/delay with reverb tail,
  reverb blend, saturation/riser downbeat cut). Scoring MUST be deterministic with documented
  components and explainable breakdown: BPM compatibility/drift, key/Camelot relation, grid
  confidence, cue proximity/phrase alignment, outgoing/incoming energy trajectory, bass/vocal
  suitability, effect-fit gating, impact/novelty (with a bounded recent-transition history input
  to avoid repeating the same recipe/handoff) and risk/uncertainty penalties. `Bold` increases
  weights/eligibility for high-impact recipes when gates pass; `Balanced` still improves over the
  current fixed recipe selection when a richer effect fit is clearly better but remains restrained.
  All existing Smart safety rules remain mandatory (minimum-play guard, Smart outro/intro cut
  limits, confidence thresholds, cue quantization, BPM drift, key/vocal overlap gates, 2-bar
  vocal overlap limit and long-blend vocal/key prohibitions). Selection MUST NOT use randomness or
  non-deterministic iteration order; ties break deterministically by score, priority, style order
  and recipe order. Options MUST report scores/availability/reasons for every style, and the
  selected decision MUST remain valid, future-safe after replanning and at least as explainable as
  today.
- **FR-013 Transition styles and recipe compatibility**: Append additive transition styles for
  effect-led mixes (proposed: `ReverbBlend` and `RiserBuild`, serde keys `reverb_blend` and
  `riser_build`, appended after `EchoOut` in `TransitionStyle::ALL`) while preserving all existing
  style keys, labels, ordering and semantics. Smooth and Off MUST never select or enable the new
  styles/effects; forced style overrides work for available styles and report clear unavailability
  reasons; legacy decisions lacking new styles/fields continue to work.
- **FR-014 Bounded plan and curve caching**: Add deterministic caching for transition plans and
  automation/control-rate curves keyed by the pair's track identities/content fingerprints, both
  tracks' analysis version/fingerprint (including `models_version` and relevant analysis fields),
  resolved Auto-DJ settings, profile, effective mix mode, forced style/mode override and Director/
  DSP/effects algorithm version. Curve entries additionally include sample rate and channel count.
  Caches MUST be bounded (LRU and/or byte cap with documented defaults), thread-safe, and invalidate
  entries when analysis is updated/replaced, settings/mode/override/profile change, files/content
  change, or algorithm version changes. Explicit seek/queue changes must never use a stale planned
  decision. Cache hits/misses may be exposed for diagnostics/tests. Cached curves MUST be the exact
  tables consumed by live and offline DSP (recomputed identically on cache miss), and cache keys/
  invalidation MUST be unit-tested deterministically.

### Loudness normalization and clip protection

- **FR-015 EBU R128 loudness and true-peak measurement**: Implement a pure, streaming, preallocated
  loudness meter in `party-audio` implementing ITU-R BS.1770-4 / EBU R128 integrated loudness
  (K-weighting pre-filter + RLB high-pass, 400 ms blocks with 75% overlap, absolute `-70 LUFS`
  gate and relative `-10 LU` gate) and true-peak measurement (at least 4x oversampling with a
  documented polyphase/FIR detector, plus sample-peak fallback). It MUST handle silence, short/
  truncated files, mono/stereo/multichannel downmix semantics (documented coefficient rules),
  non-finite samples and cancellation safely, and be validated with synthetic reference signals
  (for example 1 kHz `-23 LUFS` sine, gated bursts/silence, peaks near ceiling) to documented
  tolerances. Measurement runs during the existing analysis/prefetch decode pass using preallocated
  state, not a second full-file decode, and is bounded in CPU/memory.
- **FR-016 Loudness metadata, normalized gains and gain cache**: Extend analysis results
  additively with optional loudness fields (proposed: `integrated_lufs`, `true_peak_dbfs`,
  `loudness_version`; schema v2 compatible, old sidecars parse with `None`). New analyses persist
  them; legacy records without them MUST NOT force a full reanalysis or rewrite, and play
  immediately with the existing conservative RMS/peak fallback until a lazy/background measurement
  populates the gain cache (a later normal reanalysis may persist the fields). Provide a
  deterministic gain calculation and bounded cache: default target `-16 LUFS` integrated (aligned
  with the current `-16 dBFS` RMS target, configurable constant), correction clamped to `-9..+6`
  dB, capped so predicted true peak stays at or below `-1.5 dBTP` (using true peak, or sample peak
  fallback when absent), final linear gain clamped to `0.25..=2.0`; fallback to the legacy formula
  when loudness is unavailable. Cache keys include track identity/content fingerprint, file size,
  analysis/models/loudness versions and target/ceiling parameters; entries are bounded in memory
  and optionally persisted in a validated, atomically written, bounded app-data JSON cache with a
  schema version. Gains are applied per deck for transitions and single playback so both decks and
  crossfades stay level-consistent; mid-track gain changes are avoided (new gain applies on the
  next playback/transition), and cached gains are invalidated on analysis/content/version/target
  changes.
- **FR-017 Clip protection / true-peak limiter**: Add a deterministic master-bus true-peak limiter
  (fixed lookahead, attack/release smoothing and ceiling, proposed default ceiling `-1.0 dBTP`,
  lookahead ~5 ms, release ~100 ms, preallocated state and optional 4x oversampled peak detection)
  after both decks are mixed and after wet effects, plus a finite-output safety clamp so output
  samples are always finite and never exceed full scale. The limiter MUST be transparent below the
  ceiling, catch correlated overlap/full-scale test signals and wet-effect peaks without hard
  clipping, be zero-allocation in the real-time path, and apply consistently to transitions and
  single-track output (documented bypass/zero-latency behaviour if used for single playback).
  Limiter settings and engagement/status (for diagnostics) must be deterministic and cache-version
  aware; user volume is applied after the limiter as today.
- **FR-018 Master/Analysis/UI integration contract and compatibility**: Define and implement the
  additive integration contracts for Master and analysis (deferred to lead/later waves per roadmap
  file ownership): settings/DTO fields for mix mode and override, decision/options effect and score
  reasons, plan/curve/gain cache use, preload orchestration during the existing plan/attach flow,
  loudness measurement fields in analysis, and localized UI controls/labels. Preserve Master
  authority, guest isolation (no new guest/admin surface), fallback to normal fades on any
  plan/preload/cache/limiter error, and existing seek/promotion/chaining behavior. `Off` and
  `Smooth` decisions and audio behavior MUST remain unchanged (regression tests). All new
  user-facing strings are externalized with English source locale.

### Validation and documentation

- **FR-019 Tests**: Add unit/property/integration tests for effect sanitization and bounded state,
  biquad/filter/delay/reverb/saturation/riser correctness, limiter ceiling and transparency,
  EBU R128 reference vectors/true peak/silence, legacy `TransitionEffect`/`TransitionDecision`/
  sidecar JSON compatibility, mix mode/precedence/override lifecycle, richer Smart scoring and
  safety gates (Off/Smooth unchanged), every new style/recipe, plan/curve cache keys/hits/
  invalidation/bounds, preload bounds/cancellation/adoption/fallback, zero-allocation counting,
  and deterministic golden renders. Validation is run sequentially by the lead/validator with
  `just` (`just check-rust`, `just test-rust`, `just check-js`, `just test-js`, `just check-all`,
  `just test-all`, `just build-web`, `just check-docs`) after integration.
- **FR-020 Documentation and version record**: Update `docs/developer/playback-and-autodj.md`
  (DSP pipeline/effects/limits, shared renderer, preload bounds/fallback, mix modes/scoring,
  plan/curve/gain caching, EBU R128/limiter, offline golden render/bench procedure) and
  `docs/developer/versions.md` (stable `fundsp` evaluation outcome/version, pinned `biquad` 0.6.0
  status, algorithm/loudness/effects version constants, cache schema versions; any adopted crate
  exact-pinned and recorded). Update `docs/users/host-guide.md` for mix mode/override, effects and
  loudness behavior/limitations. Run `just check-docs`; no secrets or local filesystem paths.

## Decisions and Assumptions

- **Extend custom DSP; evaluate `fundsp` but do not adopt by default**: The existing pure
  `party-audio` pipeline already gives deterministic offline rendering and a clear producer/
  callback split; adding preallocated custom primitives on pinned `biquad` 0.6.0 keeps zero-allocation
  and bit-level control and avoids graph-library allocations/opaque coefficient changes, larger
  compile/binary footprint and an unvetted mobile dependency. A time-boxed spike against the latest
  stable `fundsp` release documents the comparison; adoption only if all FR-006 gates pass and the
  version is exact-pinned in `docs/developer/versions.md`. This is an assumption to confirm before
  implementation; the spec's contracts allow adopting a library behind the pure DSP API without
  changing planner/caller contracts.
- **Shared producer-side renderer, callback unchanged in role**: Mix both decks, effects and the
  limiter on one producer thread feeding bounded recycled blocks; the cpal callback only pulls
  preallocated blocks (or rodio mixes a single prepared stream). This replaces the dual-player
  scheduler jitter with sample-accurate cross-deck starts and makes master-bus limiting possible
  while preserving `AutomationDeckSource`/`DeckProcessor`-style contracts where useful.
- **Effect parameter bounds (proposed defaults)**: delay `0.05..=2.0 s` (line buffer capped at
  2.5 s as today), feedback `0..=0.9`, wet `0..=1`; reverb room/damping/wet normalized, tail capped
  at 4 s; saturation drive `0..=+18 dB`, mix `0..=1`, 2x oversampling optional; riser duration
  capped at 8 s or 4 bars and deterministic seed serialized in the decision/effect; resonant filter
  Q clamped to `0.5..=8.0` with legacy default Butterworth; all validated in `party-core`/sanitized
  again in `party-audio`. Exact constants are implementation defaults to confirm with maintainers.
- **Mix mode and new styles**: `AutoDjMixMode::{Balanced, Bold}` (default `Balanced`) and new
  trailing styles `ReverbBlend`, `RiserBuild`. Smart's Balanced mode already uses the richer recipe/
  scoring model (bolder than today's fixed table); Bold raises impact weights and enables the
  highest-impact recipes when gates pass. Smooth/Off ignore mode/effects and keep exact current
  behavior. Per-handoff style override retains precedence over mode override. Names/labels are
  additive and serialized in snake_case.
- **Cache policy**: Plan cache and control-curve cache are bounded in memory (for example 256
  plans and 16 MiB of curve tables), keyed by pair analysis fingerprint/version + settings + mode +
  overrides + algorithm version (+ sample rate/channels for curves); invalidated on analysis
  re-record, settings/override/profile change, content/file change or version bump. Disk
  persistence of cache entries is optional and, if added, must be versioned, bounded, validated and
  atomically written; correctness must not depend on it. Gains use a separate bounded LRU plus
  optional validated disk JSON cache in app data.
- **Loudness defaults**: EBU R128 integrated target `-16 LUFS` (matches current RMS target flavor),
  gain correction `-9..+6 dB`, predicted true-peak headroom `-1.5 dBTP`, linear clamp `0.25..=2.0`,
  legacy RMS/peak fallback unchanged until measured; limiter ceiling `-1.0 dBTP`, ~5 ms lookahead,
  ~100 ms release, 4x oversampled detection (true-peak tolerance documented). Exact numbers are
  constants with tests and are confirmable before implementation; no forced reanalysis of existing
  libraries.
- **Preload defaults**: At most one preload; trigger when a valid plan exists for the cached next
  track and the mix window is far enough ahead (proposed at least 20 s before attach, or as soon as
  the plan is stored); decode at most 4 s of PCM (≤8 MiB per deck) into preallocated storage;
  cancel/replace on any plan/next/seek/profile change; degrade to existing synchronous prepare or
  fallback fade if not ready. The existing `ATTACH_LEAD_SECS = 8 s` heuristic remains the latest
  attach point.
- **Golden/bench policy**: Golden fixtures are compact synthetic PCM renders (short stereo/mono
  windows) with versioned reference hashes/metrics and documented tolerance; no audio hardware or
  network is used. Performance harness uses a lightweight built-in timing harness run by
  `just bench-audio` (no new benchmark dependency by default). If a benchmark crate is proposed, it
  must be a stable release and documented in `docs/developer/versions.md`.
- **Roadmap ownership**: Wave 2 implements pure `party-core` planner and `party-audio` DSP/
  preload/cache key/core APIs. Master (`apps/master/src-tauri/src/lib.rs`), analysis
  (`crates/party-analysis/**`), Master UI and `justfile` hooks are integrated by the lead/later
  waves to avoid concurrent edits; tasks mark these separately. No behavior change to fair queue,
  voting, presence, providers or guest surfaces.

## Success Criteria

- Audit documents current allocations/timing/jitter/gain behavior and baseline performance; all
  new DSP paths pass a zero-allocation steady-state test (including live producer/callback path).
- All existing and new effects produce finite, bounded, deterministic offline golden renders for
  stereo/mono 44.1/48 kHz, including limiter ceiling and tail decay tests; live renderer uses the
  same block engine and both decks start on one sample clock (no scheduler-thread start jitter).
- EBU R128 integrated loudness and true peak pass synthetic reference tests; loudness metadata is
  backward compatible; gains are cached/invalidated deterministically; correlated full-scale
  transitions stay within the true-peak ceiling and never clip or emit NaN/Inf; legacy fallback
  remains non-blocking.
- Smart produces bolder, explainable, deterministic choices with score components/effects; Balanced
  and Bold behave distinctly; per-handoff mode/style overrides work with documented precedence and
  lifecycle; Smooth/Off decisions and behavior are unchanged; existing safety gates and future/seek
  constraints still hold.
- Plan/curve caches show measurable reuse, bounded memory and correct invalidation; bounded
  preload shows bounded memory, prompt cancellation/replacement and successful adoption without
  duplicate decode or glitches, with safe fallback when unavailable.
- Stable dependency decision for `fundsp` vs custom DSP is documented in
  `docs/developer/versions.md` with exact versions/metrics; no prerelease dependencies; all
  algorithm/cache versions documented.
- Benchmarks report real-time factor/CPU/memory/allocations on supported targets and meet agreed
  budgets; `just check-all`, `just test-all`, `just build-web`, `just check-docs` pass sequentially
  after integration; local dev verification confirms smooth loudness, effects, preload and mix
  mode/override behavior.

## Out of Scope

- Time-stretching, beatmatching, tempo/key shifting, live stem separation or key-locked mixing.
- Lossy re-encoding or rewriting track files; no change to provider downloads, fair queue, voting,
  presence, sessions or guest permissions.
- Adopting prerelease/alpha/beta/RC/nightly DSP crates, cloud DSP services or Apple builds.
- Forced reanalysis/migration of existing libraries or breaking sidecar/cache formats; legacy
  records must continue to load and fall back.
- Full dynamic compression/mastering chains beyond the documented true-peak limiter (no multiband
  compression, no loudness-range compressor); no new lyrics/waveform/UI redesign beyond additive
  mix-mode/override and diagnostics surfaces.
- Modifying `docs/website/`, committing generated artifacts/signing material or changing release
  packaging outside documented dependency/version notes.
