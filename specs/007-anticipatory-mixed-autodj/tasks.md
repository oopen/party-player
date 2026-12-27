# Tasks: Anticipatory Preparation & Real Auto-DJ Transitions

- [x] T001 Decouple prefetch loop from playback state; prefetch pending queue round-by-round (first uncached not failed, then following tracks) while prioritizing current startup.
- [x] T002 Warm Beat This!/PANNs models at startup in the background; prioritize cached local analysis before ReccoBeats metadata; keep metadata fallback for cached local failures.
- [x] T003 Add dynamic automation source hook and tail-transition attach/promote/cancel methods to `AudioPlayer` using tracker-based scheduling and exact decision timings.
- [x] T004 Wire Auto-DJ controller: compute plans for Smart/Smooth once cached+analyzed, attach tail transition early, handle OutgoingOnly/Overlapping/IncomingOnly/Finished phases, promote incoming and advance party seamlessly, clear/cancel on queue/profile/skip/stop changes.
- [x] T005 Implement Smart standalone intro cuts, Smooth crossfade-only profile (no cuts/effects), Off fallback, and keep 60 s/40 % limits.
- [x] T006 Expose TrackInsightDto + `party://insights` and display cache/analysis/BPM/style/transition badges in Master Up next, Now Playing dock and expanded modal.
- [x] T007 Add audio + Tauri tests, update docs/specs, rebuild Linux arm64 release and run smoke checks.

## Verification

- `cargo test --workspace` **328 passed / 8 ignored**; `party-audio --features rodio --lib`
  **53 passed / 2 ignored**; Tauri `--lib` **4 passed**; clippy workspace + Tauri clean;
  `svelte-check` 0/0; Vite build OK; release Linux arm64 rebuilt and smoke-tested.
