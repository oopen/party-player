# Tasks: Sounds / Collection Library

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

- [x] T001 Audit cache, analysis, playback and Master UI architecture; define local
  provider/opaque-id design.
- [x] T002 Create `specs/012-sounds-collection/{spec.md,plan.md,tasks.md}`.
- [x] T003 Add stable `lofty` 0.26.0 and `tauri-plugin-dialog` 2.9.0 dependencies and
  document them in `docs/developer/versions.md`.
- [x] T004 Implement collection manager: folder scan, metadata, opaque IDs, persisted index,
  analysis summaries/state, job queue, reanalysis, remove/rescan.
- [x] T005 Add analysis sidecar policy options (`force`, `write_primary_sidecar`) with tests.
- [x] T006 Integrate collection with app state/setup, cached music listing, snapshot
  builder and `party://collection` event.
- [x] T007 Add Tauri collection commands and native multi-folder picker.
- [x] T008 Wire local provider playback, Auto-DJ path resolution, host add validation,
  history/cache states and local analysis lane policy.
- [x] T009 Schedule collection analysis jobs through analysis lanes with progress, timeout,
  persistence and feature application.
- [x] T010 Add `api.ts` collection DTOs/commands/event and bootstrap load.
- [x] T011 Build Master Sounds workspace UI (folders, stats, progress, search, origin/style/
  artist filters, sort, rows, reanalyze, queue, empty states, mobile/a11y).
- [x] T012 Update provider labels/thumbnails in Master and guest UI; add guest local-
  provider rejection test.
- [x] T013 Update host guide, architecture/versions docs and feature artifacts.
- [x] T014 Run checks/tests/builds and keep dev-native running for visual validation.
- [x] T016 Optimize dev ONNX analysis crates, cap local inference threads, use a single
  low-priority background lane, lower only background thread OS priority, and prevent
  cancelled/DSP-only fallbacks from persisting as completed analysis cache.
- [x] T017 Move music-folder management into a **Music folders** dialog, compact the
  Sounds header, and add collection titles to Master search suggestions with direct queue.
- [x] T015 Maintainer visual approval before commit/push/PR handling.
