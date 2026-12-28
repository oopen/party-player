# Feature Specification: Smart Early Intro/Outro Cuts and Outro-Aware Transitions

**Feature Branch**: `feature/017-smart-transition-cuts`

**Created**: 2026-12-28

**Status**: Implemented

**Input**: Make Smart Auto-DJ choose early intro/outro cuts and outro-aligned handoffs from
reliable full-track analysis instead of relying on 20-second head/tail windows and late
end-of-track downbeats. In particular, an Echo out transition must start near the detected
outro cue rather than arriving at the end of the track.

## Problem Evidence

- Screenshot case: outgoing **Secrets** (3:39 / 219 s) at 2:15 (135 s), next **Insomnia**
  (3:11), with **Mix: Echo out** planned around ~2:37-2:39. The transition is roughly 25 s
  too late compared with the outro cue around 2:25-2:35 (145-155 s).
- `crates/party-core/src/autodj.rs` defaults `max_early_cut_secs = 60`, uses
  `MAX_OUTRO_CUT_FRACTION = 0.40` and `MAX_INTRO_CUT_SECS = 60`. For a 219 s track the allowed
  early cut is `min(60 s, 40% * 219 s = 87.6 s) = 60 s`, so the earliest handoff is ~159 s.
- `select_best_downbeat` awards `+12` for a 4-bar phrase boundary while the maximum early-cut
  penalty is `-10`, so a later phrase boundary near the end beats an earlier cue-aligned
  downbeat. Echo out uses the same selection.
- `TrackAnalysis` only carries `intro_cue`. `party-analysis` already computes and persists
  `outro_cue_secs` in `TrackAnalysisData`, but `analysis_record_to_track` in
  `apps/master/src-tauri/src/lib.rs` does not propagate it and Auto-DJ never uses outro cues.
- Cue heuristics examine only 20-second head/tail windows (`HEAD_TAIL_WINDOW_SECONDS = 20`
  in `crates/party-analysis/src/audio.rs`) even though cuts allow up to 60 s (and more for
  Smart). Long intros/outros (>20 s) are therefore invisible. Existing sidecars already carry
  a full-track ~2 Hz `energy_curve` that can refine cues for legacy tracks.
- `auto_dj_settings_for` enables `intro_cut_enabled` only for Smart; Smooth and Off must keep
  their current behavior.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Smart transitions land on the real outro cue (Priority: P1)

A host runs a party with Smart Auto-DJ. When the outgoing track has a long, quiet or
instrumental outro, Smart starts the selected transition (for example Echo out) on a valid
downbeat near the detected outro cue instead of near the end of the file. The incoming track
starts on time with its trusted intro cue, and the outgoing tail is cut early without
chopping the main body of the song.

**Why this priority**: Late Echo out/fades are the reported defect; the party flow feels
broken when the mix waits for the final seconds of the track.

### User Story 2 - Smart cuts are more useful but still safe (Priority: P1)

Smart can cut up to 90 s or 50% of the outgoing track and up to 60 s or 40% of the incoming
intro on trusted downbeats, but never before a minimum played duration, never on low-confidence
or missing cues, and never on a short track whose guard leaves no valid handoff. If analysis
is insufficient, Smart falls back to the existing behavior and timed fade.

**Why this priority**: Aggressive cuts must not truncate songs or destabilize transitions when
analysis is unreliable.

### User Story 3 - Existing tracks benefit without full reanalysis (Priority: P2)

When a cached track has a legacy sidecar without refined outro cues, the Master derives a
refined cue at runtime from the persisted full-track `energy_curve` (and grid when present).
Newly analyzed tracks persist the better cues; old sidecars remain readable and valid without
a forced reanalysis.

**Why priority P2**: Existing parties and cached libraries should improve immediately, while
new analysis should produce the best data going forward.

### User Story 4 - Smooth and Off keep their established behavior (Priority: P1)

Switching Auto-DJ to Smooth or Off produces the same timings, styles and effects as before this
feature. Smooth does not gain Smart's cue-driven early cuts or effects; Off remains standard
sequential fades with no cuts or overlaps.

**Why this priority**: Hosts rely on conservative profiles and upgrades must not silently
change their party behavior.

## Requirements

### Outro cue model and persistence

- **FR-001 Outro cue in the planner model**: Add `outro_cue: Option<CuePoint>` to
  `TrackAnalysis` in `crates/party-core/src/autodj.rs`, using the existing `CuePoint`
  (`time_secs`, `confidence`) semantics. The outro cue is the point on the outgoing timeline
  where the main body ends / the outro tail begins and an early handoff is musically sensible.
  The field MUST deserialize to `None` for legacy/serialized analyses that omit it.
- **FR-002 Propagate persisted outro cues**: `analysis_record_to_track` in
  `apps/master/src-tauri/src/lib.rs` MUST map a finite, valid `outro_cue_secs` from
  `TrackAnalysisData` into `TrackAnalysis.outro_cue`, with confidence derived from available
  persisted cue/grid confidence and downbeat quantization. Persisted `outro_cue_secs` remains
  the canonical stored value; no schema-breaking change is allowed.
- **FR-003 Refined intro/outro cue detection**: Analysis MUST be able to detect long
  intros/outros (beyond the current 20 s head/tail windows) using the full-track
  `energy_curve` (~2 Hz) and/or extended retained windows, for both newly analyzed tracks and
  runtime refinement of existing tracks. Cues are candidate points derived from sustained
  energy rise/fall or a clear energy drop near the relevant edge, and MUST be snapped to a
  downbeat when a beat grid exists. Cue confidence MUST reflect contrast, sustained duration
  and grid reliability; ambiguous, flat or noise-like candidates MUST NOT become trusted cues.
  Sidecar schema v2 remains backward/forward compatible (optional/defaulted fields only);
  old sidecars without refined cues/confidence still parse, and tracks with an
  `energy_curve` can be refined in memory at runtime without forced reanalysis or migration.
  Sidecars without usable cues or energy data keep `None` and use fallback behavior.
- **FR-004 Cue explainability and determinism**: Cue refinement and transition planning MUST
  remain pure and deterministic without audio hardware, network or UI. Decision reasons MUST
  explain the cue source (persisted/refined), target cue time/confidence, chosen handoff and
  early cut. Missing analysis MUST never block playback waiting for cues.

### Smart profile cuts and outro-aware handoff

- **FR-005 Smart cut limits**: For Smart only, enable early outro cuts up to
  `min(90 s, 50% of outgoing duration)` and intro cuts up to `min(60 s, 40% of incoming
  duration)`, gated by trusted, downbeat-quantized cues and grid confidence. Existing
  configurable defaults and limits used by fallback paths remain valid; invalid or
  non-finite settings resolve to documented defaults as today.
- **FR-006 Minimum played duration guard**: Smart MUST NOT place an outgoing handoff before a
  minimum played duration. Proposed default: handoff `>= min(duration, max(90 s, 55% of
  duration))`, i.e. at least 90 s and at least 55% of the track played; tracks short enough
  that the guard leaves no room for an early cut get no Smart outro cut. The exact minimum
  fraction/floor is a decision to confirm (see Decisions and Assumptions).
- **FR-007 Outro-aware downbeat selection**: In Smart, all downbeat-anchored transition
  styles (BeatAlignedFade, CrossfadeBarAligned, BassSwapCrossfade, FilterSweepCrossfade,
  DownbeatCut, EchoOut, and LongBlend when feasible) MUST, when a trusted outro cue exists,
  select the valid downbeat closest to the detected outro cue/energy drop that satisfies the
  minimum-play guard, max-cut limits, overlap/effect constraints and grid/quantization gates.
  Selection prefers a downbeat at or just before the cue within a bounded tolerance and MUST
  NOT drift to the end of the track just because a later downbeat is a 4-bar phrase boundary.
  The phrase-boundary bonus MUST NOT outweigh a significantly earlier cue-aligned handoff
  (for example it may only break ties or apply within the cue tolerance window); tests must
  cover the previous `+12` phrase vs `-10` cut-penalty inversion.
- **FR-008 Echo out at the cue**: EchoOut MUST start on the cue-aligned outgoing downbeat and
  use the existing 2-beat echo-out overlap/effect parameters, with the outgoing echo tail
  covering that overlap and the incoming playing from its intro cue. It MUST NOT depend on
  reaching the end of the track or pick a late end-of-track downbeat when a valid cue-aligned
  downbeat exists.
- **FR-009 Fallback for missing/low-confidence cues**: When the outgoing outro cue is missing,
  invalid, low confidence or not downbeat-quantized, or the outgoing grid fails confidence
  gates, Smart MUST fall back to the current behavior (existing downbeat selection within the
  existing 60 s / 40% limits or the plain timed fade) and MUST NOT invent an aggressive cut.
  When no valid downbeat satisfies the cue tolerance/limits/guard, fall back cleanly rather
  than cutting unsafely.
- **FR-010 Future handoff and seek/replan safety**: Any planned handoff MUST be in the future
  relative to current playback. A seek, queue change or profile change MUST cancel/replan the
  mix; if the cue target or handoff window has already passed, the controller MUST replan to
  the next valid future downbeat within constraints or fall back to a safe timed fade and
  MUST never attach a mid-transition or late cut. Playback remains non-blocking.
- **FR-011 Smooth and Off unchanged**: Smooth and Off MUST retain their existing defaults,
  styles, effects, limits and cue behavior. Smooth does not use Smart's cue-driven aggressive
  cuts; Off remains FadeOutIn-only. Existing Smart intro-cut behavior is preserved for trusted
  cues within `min(60 s, 40%)`, and `smart_intro_cut_secs` agrees with the Director.
- **FR-012 Legacy runtime refinement**: For legacy `TrackAnalysisData` with an existing
  `energy_curve` and/or stored `outro_cue_secs` but no refined confidence metadata, the
  Master conversion/planning path MUST derive the refined outro (and trustworthy intro) cue
  deterministically in memory using the same pure logic as new analysis, without writing new
  sidecars unless a normal analysis pass runs and without changing stored files in place.

### Validation and documentation

- **FR-013 Tests**: Add unit/property tests for: a synthetic 219 s Secrets-like track with a
  valid downbeat grid and outro cue around 145-155 s where EchoOut is available/chosen,
  asserting the handoff is cue-aligned, `<159 s`, well before the end, within the new limits
  and minimum-play guard; minimum-play guard rejection of earlier candidates; phrase-boundary
  near the end losing to an earlier cue-aligned downbeat; Smooth and Off unchanged; missing,
  low-confidence, non-quantized cue fallback; future/seek replan behavior; long-intro/outro
  refinement; legacy sidecar energy-curve refinement and no-energy fallback. Add Tauri
  integration tests covering `analysis_record_to_track` outro propagation/refinement,
  Smart-only settings, and plan generation for the Secrets→Insomnia-like pair. Validate with
  `just check-all`, `just test-all`, `just build-web` and dev verification of
  Secrets→Insomnia showing Echo out near the outro cue rather than near the end.
- **FR-014 Documentation**: During implementation update
  `docs/developer/playback-and-autodj.md` (cue refinement, Smart limits, cue-aware selection,
  fallback, legacy behavior) and `docs/users/host-guide.md` (Smart Auto-DJ behavior and
  realistic expectations). Keep user-facing strings externalized/i18n-ready if any shown text
  changes, and run `just check-docs`.

## Decisions and Assumptions

- **Minimum played duration (to confirm)**: proposed default `max(90 s, 55% of duration)`
  clamped to track duration, so the handoff never cuts the main body too early; alternative
  60% fraction is acceptable if maintainers prefer more caution. Tracks with no room under
  this guard fall back to the current/late behavior instead of cutting.
- **Smart cut limits (to confirm)**: proposed Smart outro cut `min(90 s, 50% of duration)`
  and intro cut `min(60 s, 40% of duration)`; fallback when cues are missing/low-confidence
  uses the existing 60 s / 40% limits. Exact numbers are constants/configurable defaults and
  must be confirmed before implementation.
- **Cue confidence (to confirm)**: reuse the existing intro-cue threshold (default `0.80`)
  or a dedicated outro threshold; require the existing beat-grid confidence gate (default
  `0.70`) and downbeat quantization tolerance (existing `0.05 s`) for beat-aligned handoffs.
  Confidence combines cue detection strength with grid reliability; values below threshold
  trigger fallback.
- **Cue tolerance (to confirm)**: align to the closest valid downbeat around the detected
  cue, preferring at/before the cue within roughly one bar; phrase-boundary scoring may only
  break ties or operate within this tolerance so it cannot pull the handoff toward the end.
- **Cue meaning**: outro cue marks the end of the main body / start of the outro tail (energy
  drop or sustained low-energy region), not the track's final sample.
- **Legacy compatibility**: keep sidecar schema v2-readable; optional cues/confidence fields
  use serde defaults. Runtime refinement uses the persisted `energy_curve` (present on
  existing local/DSP records) and never requires re-downloading audio or force-reanalyzing.
- **No playback engine redesign**: existing dual-deck automation executes decisions; EchoOut
  keeps its current 2-beat overlap and echo parameters unless implementation reveals an
  unavoidable timing conflict.

## Success Criteria

- In the 219 s Secrets-like fixture with a valid outro cue around 145-155 s, Smart chooses
  Echo out (and other Smart styles when applicable) with a handoff near the cue and `<159 s`,
  not around 2:37-2:39 or the end of the track.
- Smart cuts respect `min(90 s, 50%)` outro, `min(60 s, 40%)` intro and the confirmed
  minimum-play guard; no test allows a cut before the guard or on short/no-room tracks.
- Phrase-boundary scoring can no longer override a significantly earlier cue-aligned
  downbeat.
- Missing/low-confidence/non-quantized cues reliably fall back to existing behavior or plain
  fades; seeking/replanning never attaches a past handoff.
- Smooth and Off produce unchanged decisions/defaults; Smart intro cuts still work.
- Legacy sidecars with `energy_curve` refine cues at runtime without reanalysis; old sidecars
  without energy data still load and fall back cleanly.
- `just check-all`, `just test-all`, `just build-web`, `just check-docs` pass, and local dev
  verification of Secrets→Insomnia shows cue-aligned Echo out timing.
- Documentation in `docs/developer/playback-and-autodj.md` and `docs/users/host-guide.md` is
  updated with the new Smart behavior and limitations.

## Out of Scope

- Time-stretching, beatmatching, tempo/key shifting or new DSP/audio effect designs.
- Changing Smooth or Off behavior, defaults, styles, effects or cut limits.
- New analysis models/ONNX downloads or replacing Beat This!/PANNs/DSP; only cue refinement
  from existing energy/beat data.
- Major sidecar schema migration, forced reanalysis of existing libraries, or rewriting
  persisted sidecars in place during runtime refinement.
- New transition styles or changing Echo out's 2-beat overlap/feedback/wet-mix design.
- UI redesign of Auto-DJ settings/insights beyond showing updated reasons; no new guest
  controls or guest-visible admin surface.
- Changes to fair-queue ordering, voting, presence or provider download behavior.
