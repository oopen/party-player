# Implementation Plan: Smart Auto-DJ DSP, Bolder Transitions and Loudness Normalization

**Branch**: `feature/023-autodj-dsp` | **Date**: 2026-12-29 |
**Spec**: [spec.md](spec.md)

## Technical Context

- **Current audio primitives (`crates/party-audio`)**:
  - `fade.rs`: pure `FadeCurve::{Linear, RaisedCosine, EqualPower}` and `FadeEnvelope`.
  - `automation.rs`: `TransitionAutomation::new` sanitizes a `TransitionDecision` into per-deck
    schedules (gain envelopes, `BassSwapSchedule`, `FilterSweepSchedule`, `HighPassInSchedule`,
    `EchoOutSchedule`). `DeckProcessor` allocates `Vec<DirectForm1<f32>>` filters and an
    `EchoOutDelay` with `Vec<Vec<f32>>` delay lines at construction; per-frame processing evaluates
    gains every frame, updates biquad coefficients every `FILTER_UPDATE_INTERVAL_FRAMES = 64`
    frames for sweeps and on bass-swap steps, and has no heap growth per frame. `render_transition_pcm`
    allocates the output and frame scratch buffers and sums decks without a limiter.
  - `playback.rs` (feature `rodio`): `BufferedSource` + `run_decode_producer` decode chunks of
    `DECODE_CHUNK_FRAMES = 4096` frames on a producer thread through a bounded recycle channel
    (`DECODE_BUFFER_CHUNKS = 36`, ~3 s), so the cpal callback only consumes decoded chunks.
    `TailFadeSource` applies linear track fades; `AutomationDeckSource` applies incoming then
    outgoing `DeckProcessor` automation on the producer, with the outgoing hook checked every 8
    frames through a `Mutex` cloning `TransitionAutomation`. `play_transition` uses two rodio
    `Player`s plus a scheduler thread polling `PlaybackTracker` at ~5 ms control cadence;
    `start_tail_transition_with_gain` opens/seek/prebuffers the incoming source synchronously at
    attach time. Gains are static linear values sanitized to `0.1..=4.0`.
  - `biquad` is exact-pinned at `0.6.0` in the workspace and
    `docs/developer/versions.md`; Cargo dev profiles optimize `party-audio`, `biquad`, `rodio`,
    `cpal` and decoders.
- **Planner (`crates/party-core/src/autodj.rs`)**: pure deterministic `AutoDjDirector` with
  `AutoDjProfile::{Off, Smooth, Smart}`, eight `TransitionStyle`s, one fixed constant/effect recipe
  per style, existing Smart cue-aware downbeat/min-play/cut limits, forced-style handling in
  `plan_with_options_at_position`, `TransitionPlan`/`TransitionOption`, and explainable reasons.
  `TrackAnalysis` already carries energy, bass, vocal, Camelot key/confidence and beat grid/cues.
- **Analysis (`crates/party-analysis`)**: `TrackAnalysisData` schema v2 with
  `ANALYSIS_VERSION = 2` and `models_version`; DSP pass already computes `rms_dbfs`/`peak_dbfs`
  and energy curve from one decode. Sidecar validation accepts missing optional fields with serde
  defaults; existing scope owner is Wave 3.
- **Master (`apps/master/src-tauri/src/lib.rs`)**: `track_playback_gain` computes legacy static
  gain (`-16 dBFS` RMS, ±6 dB, `-1.5 dBFS` peak headroom, clamp `0.5..=1.5`); `PlannedMix` is stored
  per playback and recomputed on `transition_options_for_snapshot`/controller ticks;
  `transition_override` forces a `TransitionStyle` for the next track key;
  `ATTACH_LEAD_SECS = 8.0`; `start_tail_transition_with_gain` attaches at the mix window;
  `TransitionPlan`/options feed `party://insights` and the Tauri transition options commands.
- **Roadmap ownership**: Wave 2 parallel agent writes `crates/party-audio/**` and
  `crates/party-core/src/autodj.rs` only. Master/analysis/UI/`justfile` changes are staged as
  integration tasks for the lead/later waves to avoid colliding with 020–022/024 agents.
- **Proposed new pure modules in `party-audio`**:
  - `loudness.rs`: streaming EBU R128 integrated loudness + true peak meter and gain calculator.
  - `effects.rs`: preallocated delay/ping-pong, reverb, saturation, riser, resonant filter
    primitives and sanitized effect schedules.
  - `limiter.rs`: preallocated deterministic lookahead true-peak limiter.
  - `render.rs` (or block API in `automation.rs`): `TransitionMixRenderer` shared by offline and
    live rendering, control-rate curve tables and bounded block buffers.
  - `preload.rs`: bounded next-track preload handle/cancellation/adoption types (decoder-dependent
    part behind the `rodio` feature; pure state/limits always testable).
- **Dependencies**: extend custom DSP on pinned `biquad = 0.6.0`; no new runtime crate by default.
  Optional `fundsp` evaluation is a time-boxed spike and only adopted if all FR-006 gates pass and
  a stable version is exact-pinned and documented. Benchmark harness uses `std::time::Instant` +
  `std::hint::black_box`; no new benchmark dependency by default.

## Audit Baseline (FR-001)

Before implementation, record in the implementation PR/notes:

1. **Offline DSP**: real-time factor and allocations for `render_transition_pcm` on representative
   decisions (all eight styles, 48 kHz stereo, 30 s window) in the optimized audio dev profile and
   release.
2. **Live path**: cpal callback cost, producer CPU per audio second, `starved_frame_count` and
   `xrun_count` during a long track + transition; cross-deck start offset between outgoing
   `incoming_play_at_secs` and incoming first sample (expected millisecond-scale with the current
   scheduler).
3. **Preparation**: attach latency and peak memory of `start_tail_transition_with_gain` on a local
   file and a streaming/cached provider file; peak memory of the existing bounded 3 s decode
   cushion.
4. **Gain/level**: measured LUFS/peak spread of several test tracks with the current
   `track_playback_gain`; clipping cases from `render_transition_pcm` on correlated full-scale
   sine/noise.
5. **Planner/cache**: time per `plan_with_options_at_position` and number of calls per controller
   tick/options call for a typical queue; confirm plan cache hit potential.

Record the numbers in `docs/developer/playback-and-autodj.md` (or a short engineering table in the
same doc) and use them as the benchmark baselines in FR-010.

## Design

### 1. Pure DSP core, effects and shared render engine (`crates/party-audio`)

- **Effect contracts** in `party-core` (`TransitionEffect`, additively):
  - Keep `BassSwap`, `FilterSweep`, `HighPassIn`, `EchoOut` field names/JSON keys; add optional
    serde-defaulted fields where needed (for example `resonance_q` on filter sweeps with Butterworth
    default).
  - Add `Delay { delay_secs, feedback, wet_mix, ping_pong, damping_hz }`,
    `Reverb { room_size, damping, wet_mix, tail_secs }`,
    `Saturation { drive_db, mix, oversample }` and
    `Riser { duration_secs, start_hz, end_hz, gain_db, seed }` (exact field names finalized in
    T003/T004; every numeric field sanitized again in `party-audio`).
  - `party-audio::effects` owns sanitized schedules mirroring existing schedule structs and
    preallocated state:
    - Delay/echo: circular per-channel buffers allocated once at actual sample rate with max line
      2.5 s; deterministic feedback/damping one-pole; optional ping-pong cross-feed; wet fade-out
      before outgoing end.
    - Reverb: fixed network (for example 8 parallel damped combs + 4 series allpasses per channel,
      Freeverb-style with fixed prime-ish delays scaled by sample rate; fixed stereo decorrelation),
      preallocated at construction, wet/dry mix, bounded tail ≤ 4 s, deterministic regardless of
      thread history.
    - Saturation: memoryless `tanh`/soft-clip waveshaper with drive/mix; optional 2x oversampling
      using fixed tiny FIR/IIR state, all preallocated; no dynamic allocation.
    - Riser: deterministic phase accumulator/noise generator seeded from the serialized effect seed
      (derived deterministically by the Director from plan/pair inputs), band-pass/state-variable
      filter with logarithmic frequency sweep, envelope bounded by duration (≤ 8 s/4 bars), gain in
      dB.
    - Filters: keep `biquad 0.6.0` `DirectForm1` (or equivalent pinned API) with preallocated
      per-channel state; support resonance Q while preserving current Butterworth defaults; update
      coefficients from control-rate curves at fixed intervals.
    - State flushing: zero/flush tiny recursive state deterministically at window end; sanitize
      non-finite outputs to zero.
  - Fixed documented per-deck processing order: input static gain -> high-pass/low-pass/low-shelf
    filters -> saturation -> gain envelope -> delay/reverb sends -> summation -> master limiter.
    Document in `docs/developer/playback-and-autodj.md`.
- **Control-rate curves**: precompute gain, filter cutoff/Q, bass-swap shelf dB, effect wet/fade
  envelopes at a fixed control interval (proposed 64 frames, matching
  `FILTER_UPDATE_INTERVAL_FRAMES`) into `ControlCurve` tables (bounded vectors allocated before
  playback; no per-frame `sin`/`powf`/`cos`). Offline and live processors read the same tables and
  linearly interpolate; legacy `TransitionAutomation` accessor methods remain for tests/API
  compatibility and derive from the same model. Version with `DSP_ALGORITHM_VERSION` /
  `EFFECTS_VERSION`.
- **Shared renderer**: introduce `TransitionMixRenderer` (pure, block-based, no I/O/hardware)
  holding two `DeckRenderer`s, the limiter and bounded scratch buffers:
  - Input: interleaved planar/interleaved f32 block slices per deck (or a `DeckSource` trait
    pulling frames), sample rate, channels, `TransitionAutomation`.
  - Output: mixed interleaved block into a caller-provided `&mut [f32]` slice, with total frames
    bounded by `outgoing_end_secs`/incoming end semantics identical to `render_transition_pcm`.
  - `render_transition_pcm` becomes a thin wrapper allocating output once and feeding fixed
    preallocated scratch blocks (tests/golden path); live producer uses exactly the same renderer
    in fixed blocks (proposed 512/1024 frames) and recycles preallocated block buffers through a
    bounded channel to a single output `Source`/player.
  - This replaces the two-player + scheduler-thread execution in `playback.rs` for transitions.
    Keep `AudioPlayer` public API (`play_transition*`, `start_tail_transition*`,
    `promote_incoming_to_single`, `cancel_pending_transition`, `transition_status`, seek handling)
    behavior-compatible; the live renderer must drive both decks on one sample clock, stop outgoing
    at `outgoing_end_secs`, continue/promote incoming, and handle pause/volume/stop. `DeckProcessor`
    and `TransitionDeckSource` can remain as compatibility/test helpers or delegate to the new
    renderer.
- **Zero-allocation discipline**: add a test-only counting global allocator module in
  `party-audio` tests (or a dedicated integration test binary) that snapshots alloc/dealloc counts
  around steady-state `TransitionMixRenderer::render_block` and live source pulls, asserting zero
  net allocations after setup. Use pre-sized `Vec`s (no `resize`/`push` in the warm path), fixed
  scratch frames, no locks on render; replace hook mutex polling with a bounded non-blocking
  command/trigger channel or atomic snapshot prepared before attach. No `eprintln!`/I/O in render.
  Bound memory by documented maxima: channels `1..=8` (reject/sanitize above with clear preflight
  error), delay 2.5 s, reverb tail 4 s, riser ≤ 8 s, limiter lookahead ~5 ms, block size fixed.
  Document per-deck state memory at 48 kHz stereo and add a sanity bound test.

### 2. Bounded next-track preload (`crates/party-audio`, live integration later)

- Define `PreloadLimits` (proposed `PRELOAD_MAX_SECS = 4.0`, `PRELOAD_MAX_BYTES = 8 * 1024 * 1024`,
  max 1 active) and `PreloadHandle` with a cancellation token and state
  (`Pending/Ready/Failed/Cancelled`). A background worker (low/nice priority, off UI and audio
  threads) opens the incoming source, seeks to `incoming_start_secs`, decodes up to the bounded
  frame count into preallocated recycled chunks, prepares the incoming `DeckRenderer`/filters/curves
  and stores a read cursor + remainder decoder handle.
- `prepare_transition_preload(path, decision, gain, limits)` and
  `start_tail_transition_preloaded(preload, ...)` (or an internal prepared-source variant) adopt the
  ready handle without reopening/restarting the cue; the live renderer starts at the first incoming
  frame on `incoming_play_at_secs` sample-accurately. If the preload is still `Pending`/failed,
  fall back to the existing bounded synchronous preparation (with a documented short wait/timeout)
  or normal completion/fade; never block the audio callback or UI.
- Cancellation: dropping/replacing the handle sets an atomic cancel flag checked during decode
  (every N frames, similar to analysis cancellation) and closes the decoder; cancellation must
  bound latency and memory release. Master orchestrates preload from the cached plan (task marked
  integration) and cancels on `remove_auto_dj_plan`/seek/queue/override/profile changes.
- Tests: bounded frame/memory caps, cancellation mid-decode, replace/cancel races, adoption
  produces identical PCM to non-preloaded path within documented tolerance, failure fallback, no
  full-track read.

### 3. Loudness normalization, clip protection and caches

- **`party-audio::loudness`**:
  - Implement BS.1770-4 K-weighting (high-shelf pre-filter + RLB high-pass) at the stream sample
    rate (recompute/derive coefficients for 44.1/48 kHz and supported rates; handle invalid rates
    with legacy/no-op safely), 400 ms blocks with 75% overlap, absolute `-70 LUFS`, relative
    `-10 LU` gating, integrated loudness; streaming state preallocated per channel; handle short
    clips (<400 ms) as insufficient/None and silence as `-inf`/None with documented behavior.
  - True peak via 4x oversampling polyphase/FIR detector with fixed preallocated history and
    bounded coefficients; also compute sample peak. Validate with synthetic reference vectors
    (e.g. 1 kHz `-23 LUFS` stereo sine, gated loud/silent sections, near-0 dBFS inter-sample peaks)
    within documented tolerance (`±0.1 LU` / `±0.1 dB` proposed).
  - `LoudnessMeasurement { integrated_lufs: Option<f32>, true_peak_dbfs: Option<f32>,
    algorithm_version: u32 }` and pure `GainPlan` calculation:
    `target = -16.0 LUFS`, `gain_db = (target - integrated_lufs).clamp(-9.0, 6.0)`, cap by true peak
    headroom `(-1.5 - true_peak_dbfs)` (fallback `peak_dbfs`), linear clamp `[0.25, 2.0]`;
    legacy fallback function mirrors `track_playback_gain` until loudness is measured. Include
    `source`/version in result for cache keys and diagnostics.
- **Analysis integration (Wave 3 / lead, FR-016)**: call the streaming meter in the existing DSP
  decode pass (no second decode), add optional/additive fields to `TrackAnalysisData`
  (`integrated_lufs`, `true_peak_dbfs`, `loudness_version`, serde defaults; sidecar schema stays
  v2-compatible; existing validation accepts old records; new analyses persist fields). Legacy
  records keep `None` and use legacy gain; lazy/background measurement may populate the gain cache
  without rewriting sidecars in place (normal reanalysis can persist fields). No forced reanalysis.
- **Gain cache (Master integration + pure key/value types)**: define deterministic
  `GainCacheKey { track_key, file_size/content_digest, analysis_version, models_version,
  loudness_version, target_lufs, true_peak_ceiling, gain_algorithm_version }` and
  `CachedGain { integrated_lufs, true_peak_dbfs, gain_db, gain_linear, source, version }`.
  Bounded LRU in Master state (e.g. 1024 entries) + optional validated app-data JSON cache
  (`loudness-gains.v1.json`, atomic temp+rename, size cap, version check). Invalidate on
  content/analysis/version/target changes. Apply per deck for transitions and single playback; no
  mid-track gain jumps; cache hit/miss diagnostics for tests.
- **`party-audio::limiter`**:
  - Preallocated stereo/multichannel lookahead true-peak limiter: 4x oversampled peak detector,
    lookahead ~5 ms (~240 frames at 48 kHz), release ~100 ms, ceiling default `-1.0 dBTP`
    (`10^(-1/20)` linear), smooth gain envelope (attack over lookahead, exponential release),
    deterministic; bypass/unity when signal stays below ceiling; final finite clamp to `[-1, 1]`
    (and ceiling-limited samples) guarantees no NaN/Inf/overflow. Optional diagnostics counters
    (max gain reduction/engaged flag) updated deterministically.
  - Integrated at end of `TransitionMixRenderer` after summing decks/effects; also usable on
    single-track output path when the shared renderer/player is used, with documented latency
    (reported/compensated if it affects status position; prefer keeping status based on produced
    frames). Ensure limiter memory and CPU fit budget (benchmark).

### 4. Planner: mix mode, bolder scoring, new styles, plan cache (`crates/party-core/src/autodj.rs`)

- **Mix mode model**:
  - Add `pub enum AutoDjMixMode { #[default] Balanced, Bold }` (serde snake_case) and
    `mix_mode: AutoDjMixMode` to `AutoDjSettings` with `#[serde(default)]`; resolve strategy:
    `Off`/`Smooth` ignore mode (force Balanced behavior, no effects/new styles). Add
    `effective_mix_mode` / `mode_source` in `TransitionPlan`/`TransitionDecision` additively with
    serde defaults so old JSON still parses. Plan deterministic and pure.
  - Per-handoff override: keep `forced_style: Option<TransitionStyle>`; add an additive
    `forced_mode: Option<AutoDjMixMode>` parameter/field (new `plan_with_options_at_position_mode`
    or extend options struct while preserving existing function signatures for callers/tests).
    Precedence: forced style > forced mode > party mode. Explain manual selection/mode in reasons.
    Existing `plan_with_options`/`plan`/`plan_with_options_at_position` remain backward-compatible
    wrappers using default mode/no forced mode.
- **Scoring model**:
  - Generate candidates with recipes per style:
    - Existing styles keep their gates/names/timing semantics; add optional effect recipes keyed by
      mode (e.g. BassSwapCrossfade + `Saturation` in Bold; FilterSweepCrossfade + resonant Q and
      `Riser`/`Saturation`; EchoOut + `Reverb`/damped/ping-pong `Delay`; BeatAlignedFade/
      DownbeatCut + short saturation/riser; LongBlend + reverb only when gates allow). Preserve
      existing default effects for Balanced on legacy cases where tests expect exact current
      decisions (`smart_selects_bass_swap_with_one_bar_handoff`, filter/downbeat/echo tests) or
      update tests with documented behavior changes; Smooth/Off exact regression.
    - Add `TransitionStyle::{ReverbBlend, RiserBuild}` appended to `ALL`; keys `reverb_blend`,
      `riser_build`, labels (`Reverb blend`, `Riser build`), priority values after existing
      styles, availability gated by grid/cue/energy/BPM/key/vocal and overlap rules.
  - Deterministic score breakdown (`ScoreComponent { name, delta }` or structured fields in
    decision) combining: base style priority/feasibility, BPM bonus, key adjustment, grid/cue
    confidence, energy trajectory fit (e.g. high-energy outro -> high-energy intro prefers cut/
    saturation/echo; low-to-high prefers riser/reverb/build), bass/vocal fit, effect-fit score,
    novelty/diversity penalty from bounded recent history (`TransitionHistory` optional input:
    last N styles/effect families; empty by default keeps pure deterministic output), and risk/
    uncertainty penalty. `Bold` scales impact/novelty weights and enables high-impact recipes; all
    existing gates/limits remain hard filters, not score penalties. Keep integer or fixed-point
    arithmetic/documented rounding for deterministic cross-platform scores; tie-break by
    score > priority > style order > recipe order.
  - Decision reasons include mode, selected recipe/effects/parameters, score components and why
    forced selection failed/unavailable.
- **Caching**:
  - Define `PlanCacheKey` (pair track keys/content fingerprints, both analysis fingerprints
    including version/models version and fields affecting planning, resolved settings/profile/mode,
    forced style/mode, director algorithm version). Pure `AutoDjDirector::plan_cached` or a
    `PlanCache` wrapper in `party-core`/Master state with bounded LRU (proposed 256 entries),
    deterministic hit/miss counters; invalidation via key mismatch (analysis update changes
    fingerprint) plus explicit clear on settings/profile/mode/override/queue/seek lifecycle.
  - Curve cache in `party-audio`: `AutomationCacheKey` (decision/plan digest or full decision
    equality, sample rate, channels, `DSP_ALGORITHM_VERSION`, `EFFECTS_VERSION`) → shared
    precomputed control curves/automation. Bounded byte-capped LRU (proposed 16 MiB) with Arc
    sharing to live/preload/offline callers; cache-miss path recomputes identically. Master
    integration replaces per-tick recomputation with cache lookup; old plans cleared on seek/queue
    changes as today. Unit tests for key stability, invalidation, bounds, determinism.

### 5. Master/Analysis/UI integration contract (lead/later waves, additive)

- **Settings/DTO** (`apps/master/src-tauri/src/lib.rs`): add `mix_mode` (default Balanced) to
  Auto-DJ settings DTO and persisted settings; add forced mode override beside
  `transition_override` with the same next-track-key lifecycle; expose effective mode/mode source,
  score components/effects in `TransitionInsightDto`/`TransitionOptionsDto`; add Tauri command(s)
  for mode/override (guest routes unchanged/not exposed). Keep existing `set_transition_override`
  API working; validate/sanitize values and localize UI labels in `apps/master/src/**` with English
  source strings.
- **Controller**: use cached `TransitionPlan`/curves instead of recomputing on every options/tick
  where inputs unchanged; keep `ATTACH_LEAD_SECS`/future-safety logic; trigger bounded preload when
  a plan exists (store `PreloadHandle` beside `PlannedMix`, cancel on plan/next/seek/queue/profile/
  override changes, pass ready handle to `start_tail_transition*`); use cached gains via
  `track_playback_gain_for` replacement (fallback to legacy formula); keep fallback to normal fade
  on any failure. `Off`/`Smooth` skip effects/new styles.
- **Analysis**: wire loudness meter into `party-analysis` decode pass and add optional sidecar
  fields (coordinate with Wave 3); lazy measurement/gain cache for legacy records without
  rewriting sidecars.
- **justfile**: add `just bench-audio` (release-ish audio benchmark harness) and ensure `just
  check-rust`/`test-rust` include new crates tests; lead owns `justfile` edits.

### 6. Golden renders, tests and benchmarks

- **Golden fixtures**: generate compact reference PCM/metrics fixtures under
  `crates/party-audio/tests/fixtures/golden/` for:
  - legacy styles (fade, beat-aligned, crossfade, bass swap, filter sweep, high-pass in, downbeat
    cut, long blend, echo out) at 48 kHz stereo;
  - each new effect alone and paired recipes (delay ping-pong/damped, reverb tail, saturation,
    riser, resonant sweeps, bass swap + saturation, filter + riser, echo + reverb, reverb blend,
    riser build);
  - limiter/clip protection: correlated full-scale sine/noise overlap, impulse, wet-effect peaks;
  - mono and stereo, 44.1 and 48 kHz, short/silent/edge-sanitized decisions, legacy JSON fixture.
  Store expected hashes (same-platform bit-identical) and numeric metrics/envelopes with tolerance
  (cross-platform), plus the algorithm version constants; provide a small generator tool/test-
  fixture build script documented in `docs/developer/testing.md` or playback doc (do not regenerate
  automatically in normal tests). Keep fixtures small (a few seconds each or metrics-only where
  appropriate) and tests hardware-free.
- **Loudness tests**: synthetic K-weighting/EBU R128 reference vectors (stereo/mono, gated
  silence, `-23 LUFS` sine at 1 kHz, loud bursts, clipped/inter-sample peaks, short clips,
  non-finite input) and gain/cache key tests.
- **Allocation tests**: counting allocator test around steady-state block render/live pull; no
  allocations/liberations during processing; allocation only in construction/offline output setup.
- **Benchmarks**: `crates/party-audio` benchmark binary/example (run via `just bench-audio`, custom
  `Instant` harness) measuring real-time factor/CPU per audio second for: single deck, dual-deck
  all styles, each effect, limiter, loudness meter, plan cache hit/miss (party-core benchmark or
  shared binary), preload decode/seek, memory/allocation counts. Output human-readable table and
  check coarse budgets (for example offline render faster than real time by a documented factor on
  reference hardware, live CPU below documented fraction of one core, zero allocations). Record
  results in docs/CI logs; do not make wall-clock assertions flaky in normal CI unless tolerance
  and environment are documented (prefer benchmark job/optional budget check).

## Ownership and Sequencing (Wave 2 vs integration)

1. **Wave 2 (`crates/party-core/src/autodj.rs`, `crates/party-audio/**`)**: planner mode/scoring/
   styles/effects contracts/cache types; pure DSP effects, loudness, limiter, shared renderer,
   preload core, golden tests, benchmarks. No edits to `apps/master/**`, `crates/party-analysis/**`,
   UI or `justfile`.
2. **Later waves / lead**: `apps/master/src-tauri/src/lib.rs` integration (settings/DTO/commands/
   cache/preload orchestration/gain cache/limiter), `crates/party-analysis/**` loudness sidecar
   fields, `apps/master/src/**` mix-mode UI/i18n, `justfile` bench recipe, docs updates. Merge order
   should land the pure APIs first; integration compiles against them.
3. **Validation**: lead/validator runs `just` commands sequentially with resource limits per
   roadmap; Wave 2 subagent does not run builds/tests.

## Validation

- `just check-rust`, `just test-rust`, `just check-js`, `just test-js`, `just check-all`,
  `just test-all`, `just build-web`, `just check-docs` (sequential by validator after integration).
- `just bench-audio` and baseline comparison recorded for FR-001/FR-010.
- Unit/property/integration tests as listed in FR-019; allocation counting test; golden fixtures;
  EBU R128 synthetic vectors; limiter ceiling/transparency; legacy JSON/sidecar compatibility;
  Off/Smooth regression; planner scoring/mode/override/preload/cache tests.
- Local dev verification (Master build with audio device): tracks with different loudness play at
  consistent level without clipping; Smart Balanced/Bold and forced overrides produce expected
  effects; transitions are sample-aligned without glitches; preload cancels/replaces on next-track
  and seek changes; fallback to timed fade when preload/prepare fails; no XRUN/starved frames
  regression; Android/ARM no real-time regression (bench/manual check).

## Risks and Mitigations

- **Real-time regressions from richer effects/limiter**: reverb/oversampling/true-peak detection
  can be CPU-heavy on Android/ARM. Mitigate with fixed small networks, control-rate curves,
  per-effect budgets, zero-allocation tests, benchmarks, and documented limits; degrade optional
  high-cost effects (for example oversampling off on mobile/profile) only through explicit
  deterministic settings, never runtime adaptivity.
- **DSP library adoption risk**: `fundsp` graph allocations/opaque algorithms could break
  determinism/zero-allocation or increase mobile build size. Mitigate by defaulting to custom
  preallocated primitives, time-boxed spike with explicit gates and documented stable-version
  decision; interfaces stay pure so adoption behind the API remains possible later.
- **Loudness/limiter correctness and transparency**: gating/true-peak/limiter math errors could
  change dynamics or fail EBU tests. Mitigate with synthetic reference vectors, true-peak tests,
  transparent-below-ceiling tests, ceiling/NaN fuzz/proptests, conservative caps and legacy
  fallback, plus docs on limiter latency/limits.
- **Shared renderer rewrite and seek/promote races**: replacing dual players + scheduler could
  disturb pending attach, promotion, chaining, pause/volume/stop or seek behavior. Mitigate by
  keeping `AudioPlayer` public contracts, reusing existing transition tests plus new state-machine
  tests (attach at position, cancel pending, promote incoming, chained transitions, seek during
  overlap/incoming-only), and staged integration.
- **Preload stale data/memory/races**: next track/override/seek changes during preload could play
  the wrong cue or leak memory. Mitigate with cancellation tokens, generation/plan fingerprint
  checks, bounded buffers, drop-on-replace and tests for cancellation/race fallback; never block
  audio/UI.
- **Cache staleness**: wrong fingerprints/keys could reuse a plan or gain after analysis/settings/
  file changes. Mitigate with explicit version/fingerprint fields, invalidation tests, bounded
  entries and always revalidating queue/seek/plan identity at attach; cache miss computes
  identically.
- **Scoring changes causing unexpected Smart choices/regressions**: richer weights can pick
  surprising styles or break legacy tests/safety expectations. Mitigate with hard gates unchanged,
  score breakdown/reasons, deterministic fixed-point/rounding, golden planner decision tests,
  Balanced/Bold fixtures, Smooth/Off regressions, and maintainer confirmation of defaults.
- **Scope/ownership conflicts with parallel roadmap agents**: touching Master/analysis/UI files
  early conflicts with 020–022/024. Mitigate by limiting Wave 2 edits to the allowed files and
  exposing additive pure APIs/contracts for lead/later integration; mark cross-wave tasks clearly.
