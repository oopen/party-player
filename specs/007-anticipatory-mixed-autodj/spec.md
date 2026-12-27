# Feature Specification: Anticipatory Preparation & Real Auto-DJ Transitions

**Feature Branch**: `feature/007-anticipatory-mixed-autodj`

**Created**: 2026-12-26

**Status**: Implemented

## Requirements

- **FR-001 Anticipatory audio prefetch**: pending tracks are downloaded ahead of playback in queue
  order, independent of the audio playing/paused state. While the current track plays, the first
  uncached pending track is prefetched; once complete, the next uncached pending track is picked
  up, and so on across rounds. Current startup preparation keeps priority.
- **FR-002 Anticipatory analysis**: local ONNX/DSP analysis runs as soon as a track is complete in
  cache (before playback), prioritized ahead of catalogue metadata lookups; cached analysis
  sidecars are reused. ReccoBeats metadata still runs for uncached tracks. Beat This!/PANNs models
  are warmed in the background at app start.
- **FR-003 Real Auto-DJ execution**: Smart and Smooth profiles attach a tail transition to the
  playing single track using the audio engine's dual-deck automation. The outgoing track follows
  the planned fade/cut/outro timing and effects (crossfade, bass swap, filter sweep, downbeat cut
  when Smart), the incoming track starts at `incoming_play_at_secs` with its intro cue
  (`incoming_start_secs`), and the incoming deck is promoted to normal single playback when the
  outgoing deck ends so further transitions can be chained without restarting audio.
- **FR-004 Profiles**: `Off` keeps plain single-track playback with standard fades and no cuts or
  overlap. `Smooth` uses scheduled fades/crossfades without intro/outro cuts or EQ effects.
  `Smart` enables trusted intro/outro cuts and Smart effects within the 60 s / 40 % limits.
- **FR-005 Clean fallback**: if the next track is not cached/analyzed or the transition cannot be
  attached/started, playback falls back to normal fades and advances cleanly; queue changes cancel
  a not-yet-started transition; plans are cleared on skip/stop/profile change.
- **FR-006 Track insights UI**: Tauri exposes `TrackInsightDto` (`get_track_insights` +
  `party://insights`) with cache state/progress, analysis state/source/confidence, BPM/style and
  the current transition plan/style/reasons. Master Up next, Now Playing dock and expanded modal
  show compact status/cache/BPM/style badges and transition information.

## Verification

- Party-audio unit tests: dynamic automation source, attach-to-single transition with overlap,
  promotion to single, chained tail transition, existing transition/automation tests.
- Tauri test: Smart/Smooth/Off plan generation and Smart intro cut.
- Full workspace/rodio/Tauri/clippy, `svelte-check`, Vite build; Opus WebM ONNX probe; release
  Linux arm64 rebuild and smoke checks.
