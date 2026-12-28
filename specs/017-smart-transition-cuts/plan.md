# Implementation Plan: Smart Early Intro/Outro Cuts and Outro-Aware Transitions

**Branch**: `feature/017-smart-transition-cuts` | **Date**: 2026-12-28 |
**Spec**: [spec.md](spec.md)

## Technical Context

- **Core planner**: `crates/party-core/src/autodj.rs` — extend `TrackAnalysis` with
  `outro_cue: Option<CuePoint>` (serde default for compatibility), add Smart-specific cut and
  minimum-play constants/resolution, and make downbeat selection cue-aware. Keep the Director
  pure, deterministic and hardware-free. Current constants to revisit:
  `DEFAULT_MAX_EARLY_CUT_SECS = 60`, `MAX_OUTRO_CUT_FRACTION = 0.40`, `MAX_INTRO_CUT_SECS = 60`,
  `MAX_INTRO_CUT_FRACTION = 0.40`, `DEFAULT_MIN_INTRO_CUE_CONFIDENCE = 0.80`,
  `DEFAULT_MIN_GRID_CONFIDENCE = 0.70`.
- **Downbeat selection call sites**: `select_best_downbeat` is used by `beat_aligned_fade`,
  `CrossfadeContext::evaluate` (plain/bass-swap/filter-sweep crossfades), `downbeat_cut`,
  `echo_out` and `long_blend`. A cue-aware selection helper must cover Smart downbeat-anchored
  styles while preserving existing Smooth behavior.
- **Analysis pipeline**: `crates/party-analysis/src/audio.rs` computes bounded windows
  (`HEAD_TAIL_WINDOW_SECONDS = 20`) and `DspStreamSummary.energy_curve`; `dsp.rs` has
  `heuristic_cues_from_windows`, `reference_energy` and `snap_to_grid`;
  `lib.rs::TrackAnalysisData` already persists `intro_cue_secs`, `outro_cue_secs` and
  `energy_curve` at ~2 Hz (capped at 4096 points). Add pure cue-refinement helpers and use
  them for new analyses and legacy runtime refinement.
- **Master backend**: `apps/master/src-tauri/src/lib.rs` — `analysis_record_to_track` must map
  `outro_cue_secs` and legacy energy-curve refinement into `TrackAnalysis`; `auto_dj_settings_for`
  must apply Smart-only aggressive limits/cue behavior without changing Smooth/Off;
  `compute_auto_dj_plan`/`transition_options_for_snapshot` and `smart_intro_cut_secs` consume the
  updated planner/settings. Existing seek handling (`clear_auto_dj_plans_for_seek`) and mix
  attach decisions must enforce future/no-late-cut behavior.
- **Audio execution**: `crates/party-audio` already executes decision timings and automations;
  no new DSP effect or overlap length is planned. EchoOut keeps the existing 2-beat overlap and
  echo parameters.
- **Dependencies/persistence**: no new crates or model downloads; sidecar schema v2 remains
  compatible using optional serde defaults. No forced reanalysis/migration.
- **Docs**: `docs/developer/playback-and-autodj.md`, `docs/users/host-guide.md`.

## Design

1. **Outro cue model and Smart limits (`party-core`)**
   - Add `outro_cue: Option<CuePoint>` to `TrackAnalysis` with `#[serde(default)]` so existing
     serialized analyses/tests without the field deserialize to `None`.
   - Define profile-aware resolved limits: Smart uses `max_outro_cut = min(90 s, 50% duration)`
     and `max_intro_cut = min(60 s, 40% duration)`. Smooth/Off keep the current resolved limits
     and style/effect behavior (Smooth 60 s / 40%, no Smart cue-driven aggressive cuts).
   - Add the proposed minimum-play guard `min(duration, max(90 s, 55% duration))` as a named
     constant/decision point so it is easy to confirm/adjust before implementation; use it for
     Smart cue-driven outro handoffs. Ensure short tracks with no room fall back rather than
     cutting before the guard.
   - Keep existing numeric settings validation/defaults and explainability reasons; include
     cue source, target time/confidence, chosen handoff and early cut.

2. **Cue-aware downbeat selection and safeguards (`party-core`)**
   - Represent a target handoff when Smart has a trusted, finite, valid, downbeat-quantized
     `outro_cue` (and grid passes confidence): target time = cue time; choose the valid
     downbeat closest to the target that satisfies minimum-play, max-cut, overlap/effect and
     future constraints. Prefer at/before the cue within a bounded tolerance (for example one
     bar), tie-breaking deterministically.
   - Change scoring so phrase-boundary preference cannot defeat cue alignment: apply the
     phrase-boundary bonus only within the cue tolerance/tie-break context, or make cue
     distance dominate the phrase bonus (`+12`) so a significantly earlier cue-aligned
     downbeat always wins. Keep existing selection unchanged when no trusted cue exists.
   - Update `beat_aligned_fade`, `CrossfadeContext` (plain, bass-swap, filter-sweep),
     `downbeat_cut`, `echo_out` and `long_blend` to use cue-aware selection for Smart while
     preserving their existing gates/scoring.
   - EchoOut: handoff at the cue-aligned downbeat, existing `ECHO_OVERLAP_BEATS = 2.0`
     clamped overlap, `outgoing_end_secs = handoff + overlap`, `incoming_play_at_secs = handoff`;
     never rely on the track end when a cue-aligned candidate exists.
   - Fallback: if the cue is missing/invalid/low-confidence/not quantized or grid confidence
     fails, use the current behavior/limits (existing downbeat selection within 60 s / 40% or
     plain timed fade). If no downbeat satisfies the new constraints, fall back safely.
   - Future safety: pass/handle the current playback position in planning/attach checks so a
     handoff is only scheduled in the future; on seek/queue/profile changes clear/replan plans
     (existing hooks) and fall back to timed fade rather than attaching a past/mid-transition
     cut.

3. **Analysis cue refinement and legacy runtime derivation (`party-analysis`)**
   - Add pure functions in `crates/party-analysis/src/dsp.rs` (or a small cue module) to derive
     refined intro/outro cues from the full-track `energy_curve` (~2 Hz) plus existing 20 s
     head/tail window heuristics. Long-intro detection scans the first up to 60 s / 40% of the
     track for a sustained energy rise; long-outro detection scans the tail up to 90 s / 50%
     for a sustained energy drop/quiet region marking the end of the main body. Avoid false
     cues from breakdowns/mid-song dips by requiring sustained level/contrast and an appropriate
     edge region.
   - Produce a cue confidence from contrast, sustain duration and grid reliability; snap
     candidates to downbeats with `snap_to_grid` when a grid exists. Only persist/use values
     that are finite and within duration; leave `None` when ambiguous or when no grid exists
     (preserving the current downbeat-quantized requirement).
   - Wire refinement into `AnalysisEngine::analyze_file_with_options` for new analyses,
     including combined window + curve results, and keep `TrackAnalysisData` schema v2
     compatible with optional defaulted confidence/cue metadata if added. Add no forced
     reanalysis. Provide the same pure refinement helper for Master runtime use on legacy
     records that already have an `energy_curve` and/or stored `outro_cue_secs`; records lacking
     curves/cues remain fallback.
   - Add focused tests with synthetic energy curves/windows for long intros/outros, flat/noisy
     tracks, short tracks, grid snapping/quantization, cancellation and legacy compatibility.

4. **Master propagation and planning integration (`apps/master/src-tauri/src/lib.rs`)**
   - Extend `analysis_record_to_track` to propagate `record.outro_cue_secs` (finite, > 0,
     within duration) into `TrackAnalysis.outro_cue` with confidence derived from grid/
     quantization and available cue confidence. For legacy records, run the shared deterministic
     refinement helper from `energy_curve`/grid in memory before conversion; do not rewrite
     sidecars.
   - Update `auto_dj_settings_for`: Smart enables trusted cuts and receives Smart cue-driven
     limits; Smooth/Off leave `intro_cut_enabled` false and preserve existing behavior. Keep
     Smart intro-cut handling consistent with `smart_intro_cut_secs` (`min(60 s, 40%)`).
   - Verify `compute_auto_dj_plan` and `transition_options_for_snapshot` use the new cues and
     limits, expose updated reasons/plan timings through existing DTO/insights, and that seek
     replanning uses future validity checks. Add integration tests for a 219 s Secrets-like
     outgoing record + Insomnia-like incoming record (EchoOut selected/planned near the
     145-155 s cue, handoff `<159 s`), legacy energy-curve refinement, Smart-only limits and
     Smooth/Off unchanged.

5. **Documentation and validation**
   - Update `docs/developer/playback-and-autodj.md` with cue refinement (energy curve/windows,
     legacy runtime refinement, confidence/quantization), Smart cut limits/min-play guard,
     cue-aware selection/phrase-boundary rule, EchoOut-at-cue, fallback and seek behavior.
   - Update `docs/users/host-guide.md` for Smart Auto-DJ's improved early cuts/outro-aware
     transitions and fallback caveats.
   - Add/update tests and run the full validation matrix below.

## Validation

- `just check-rust`, `just test-rust`, `just check-js`, `just test-js`, `just check-all`,
  `just test-all`, `just build-web`, `just check-docs` (run sequentially; checks and tests must
  pass before completion).
- New `party-core` unit/property tests: 219 s synthetic Secrets-like track with outro cue
  ~145-155 s and EchoOut chosen → handoff near cue `<159 s` and not at end; max `min(90 s, 50%)`
  and min-play guard; intro cut unchanged within `min(60 s, 40%)`; phrase-boundary near end
  losing to cue-aligned earlier downbeat; missing/low-confidence/non-quantized cue fallback;
  future/seek replan; Smooth/Off unchanged decisions/defaults; cue explainability.
- New `party-analysis` tests: long intro/outro refinement from energy curve/windows, downbeat
  snapping, flat/noisy/ambiguous fallback, legacy sidecar parse/refinement, cancellation.
- New Master/Tauri tests: `analysis_record_to_track` propagates persisted `outro_cue_secs` and
  refines legacy records from `energy_curve`; `compute_auto_dj_plan` / transition options for
  Secrets-like → Insomnia-like pair; Smart-only settings and Smooth/Off unchanged.
- Local dev verification (`just dev-native` and real playback): queue Secrets → Insomnia with
  Smart/Echo out, confirm the mix triggers near the outro cue (~2:25-2:35 / well before 2:37)
  instead of near the end, verify Smooth stays unchanged, and check seek/replan behavior.

## Risks and Mitigations

- **Energy-curve cue false positives/negatives**: breakdowns, quiet intros/outros and noisy
  curves can misplace cues. Mitigate with sustained-contrast thresholds, bounded edge regions
  (intro up to 60 s / 40%, outro up to 90 s / 50%), grid/downbeat snapping, confidence gating
  and fallback to existing behavior on ambiguity.
- **Legacy sidecars vary**: older records may lack `energy_curve` or refined confidence.
  Keep optional/deserializable fields, derive at runtime only when data is usable, and leave
  missing cases on the safe fallback path.
- **Threshold decisions**: minimum-play fraction/floor, Smart max cuts and cue confidence/
  tolerance affect party feel; capture them as constants with tests and confirm defaults before
  implementation. Ensure tests cover both 55% and 60% bounds without hard-coding the wrong one.
- **Phrase-boundary/scoring regressions**: changing `select_best_downbeat` affects all
  downbeat styles including Smooth. Isolate Smart cue-aware logic and add Smooth/Off regression
  tests.
- **Seek/late-attach races**: a cue may be in the past after a seek or slow attach; enforce
  future checks and replan/fallback paths in Master planning/attach logic and test them.
- **EchoOut timing**: retain the existing 2-beat overlap/echo parameters; verify the outgoing
  tail and incoming start align at the cue downbeat through audio/controller integration and
  local playback verification.
