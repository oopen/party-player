# Feature Specification: Sliding Rounds, BPM/Style Ordering & Smart Auto-DJ

**Feature Branch**: `feature/005-sliding-rounds-autodj`

**Created**: 2026-12-26

**Status**: Implemented

## Requirements

- **FR-001 Sliding rounds**: pending proposals are grouped into monotonic rounds. Each participant
  has at most one pending/playing title per round. A new title goes to the earliest round
  `>= active_round` where the participant is absent; pending additions remain unlimited.
- **FR-002 Slot release & newcomer integration**: a newcomer enters the active round ahead of
  already queued future rounds. Host removal frees the participant's slot in that round; the next
  addition reuses the earliest free slot `>= active_round`. Skipped/failed titles consume the slot.
- **FR-003 Round ordering**: each round's pending titles are ordered by transition cost based on
  BPM, style similarity, energy and cut cost, using an anchored nearest-neighbor + 2-opt path. The
  first title of round R matches the last title of round R-1; a change of a round's last title
  cascades to following rounds. Current playback stays pinned.
- **FR-004 Up next separators**: Master Up next groups titles under visible `Round N` separators,
  highlights the current round, shows analysis badges (BPM/style) and never renders empty rounds.
- **FR-005 Local analysis**: validated `.analysis.v1` sidecars store BPM/downbeats/cues/energy/
  style. Beat This! ONNX (beats/downbeats/tempo) and PANNs MobileNetV2 AudioSet ONNX (style
  probabilities/tags) run locally through pure-Rust `rten`, with DSP fallback and checksum-verified
  model download.
- **FR-006 ReccoBeats enrichment**: keyless catalogue lookup is enabled by default in Master, cached,
  circuit-broken on failures, never overrides local downbeats/cues and is user-toggleable in
  Settings. No audio upload is performed.
- **FR-007 Smart Auto-DJ**: modes `Off`, `Smooth`, `Smart` (default `Smart`). Smart permits
  intro/outro cuts up to `min(60 s, 40% of duration)` on trusted downbeats, with fallback to plain
  fades when analysis is missing/low-confidence or the next track is not ready. Same participant may
  end a round and start the next when that preserves mix quality.
- **FR-008 UI settings**: Settings exposes Auto-DJ mode selection and ReccoBeats toggle; settings
  are persisted in the app cache.

## Verification

- `cargo test --workspace`, rodio tests, Tauri tests, clippy workspace/Tauri (`-D warnings`),
  `svelte-check`, `vite build`.
- Local ONNX probe (`cargo test -p party-analysis --test live_models -- --ignored --nocapture`)
  with Beat This! + PANNs models on a synthetic 120 BPM fixture.
- Headless Chromium check of Up next round separators and Settings controls.
