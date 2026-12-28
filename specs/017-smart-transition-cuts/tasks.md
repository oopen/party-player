# Tasks: Smart Early Intro/Outro Cuts and Outro-Aware Transitions

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented

## Phase 1 - Cue model and Smart planner rules

- [x] T001 Add `outro_cue: Option<CuePoint>` to `TrackAnalysis` with serde-default
  compatibility; add Smart-specific outro/intro cut constants and minimum-play guard
  (`max(90 s, 55% duration)` proposed, clamped) with unit tests for limit/guard resolution
  (FR-001, FR-005, FR-006).
- [x] T002 Implement cue-aware downbeat selection for Smart downbeat-anchored styles
  (BeatAlignedFade, CrossfadeBarAligned, BassSwapCrossfade, FilterSweepCrossfade,
  DownbeatCut, EchoOut, LongBlend when feasible): target trusted outro cue, bounded
  at/before-cue tolerance, phrase-boundary bonus constrained so it cannot override a
  significantly earlier cue-aligned handoff; retain explainable reasons (FR-004, FR-007).
- [x] T003 Update EchoOut to handoff at the cue-aligned downbeat using existing 2-beat
  overlap/echo parameters and not end-of-track fallback when a valid cue candidate exists
  (FR-008).
- [x] T004 Implement fallback behavior for missing/invalid/low-confidence/non-quantized cues
  or failed grid confidence: existing downbeat selection/limits (60 s / 40%) or plain timed
  fade; preserve Smooth and Off decisions/defaults and Smart intro cut (`min(60 s, 40%)`);
  add regression tests (FR-009, FR-011).
- [x] T005 Enforce future-only handoffs and seek/replan safety in planning/attach logic;
  test past cue/window fallback and no mid-transition late cut (FR-010).

## Phase 2 - Analysis cue refinement and legacy compatibility

- [x] T006 Add pure full-track energy-curve/window cue refinement in `party-analysis` for long
  intros/outros (beyond 20 s head/tail windows), with sustained-contrast detection, downbeat
  snapping, confidence computation and edge-region bounds; keep schema v2 sidecar compatibility
  and avoid false cues on flat/noisy/ambiguous tracks (FR-003).
- [x] T007 Wire refined cues into `AnalysisEngine::analyze_file_with_options` and expose a
  shared deterministic runtime-refinement helper for legacy records with `energy_curve`/grid;
  add tests for long intro/outro, legacy parse/refinement, missing-energy fallback and
  cancellation (FR-003, FR-012).

## Phase 3 - Master propagation and integration

- [x] T008 Propagate persisted `outro_cue_secs` in `analysis_record_to_track`, derive
  confidence from grid/quantization and apply legacy runtime refinement; update
  `auto_dj_settings_for` so only Smart uses the new aggressive cue-driven rules while Smooth/Off
  stay unchanged (FR-002, FR-011, FR-012).
- [x] T009 Add Tauri integration tests for a synthetic 219 s Secrets-like → Insomnia-like pair:
  EchoOut selected/planned with handoff near 145-155 s cue and `<159 s` (not near end),
  legacy energy-curve refinement, min-play guard, fallback when cue missing/low confidence,
  and Smooth/Off unchanged (FR-013).
- [x] T010 Verify `compute_auto_dj_plan`, transition options/insights reasons, plan cancellation
  on seek/queue/profile changes and `smart_intro_cut_secs` consistency with the updated
  Director; add/adjust integration tests (FR-004, FR-010, FR-011, FR-013).

## Phase 4 - Documentation, validation and decisions

- [x] T011 Update `docs/developer/playback-and-autodj.md` and `docs/users/host-guide.md` for
  cue refinement, Smart limits/min-play guard, outro-aware selection/phrase-boundary rule,
  EchoOut at cue, fallback and legacy/seek behavior (FR-014).
- [x] T012 Run `just check-all`, `just test-all`, `just build-web` and `just check-docs`;
  fix any failures sequentially (FR-013).
- [x] T013 Perform local dev verification with Smart Auto-DJ on Secrets→Insomnia: confirm
  Echo out starts near the outro cue rather than near the track end, verify Smooth/Off remain
  unchanged and check seek/replan behavior (FR-013).
- [x] T014 Confirm implementation decisions with maintainers: minimum-play fraction/floor
  (55% + 90 s proposed vs 60%), Smart max cut limits (90 s/50% outro, 60 s/40% intro),
  cue confidence threshold and cue tolerance semantics before finalizing constants (FR-005,
  FR-006, FR-007).
