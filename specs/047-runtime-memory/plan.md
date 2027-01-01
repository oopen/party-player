# Implementation Plan: Reduce Linux Desktop Runtime Memory

**Branch**: `feature/047-runtime-memory` | **Spec**: `specs/047-runtime-memory/spec.md`

## Technical Context

- **Language/Stack**: Rust 2024 Tauri 2.13.1 / wry 0.58.2 / WebKitGTK 4.1 / GTK 3 /
  glibc on Linux; SvelteKit frontend; existing SQLite analysis persistence.
- **Primary files**:
  - `apps/master/src-tauri/src/lib.rs` — startup runtime defaults, `AppState`,
    analysis record storage/preload, unit tests.
  - `docs/developer/architecture.md` (or current Linux runtime documentation section)
    and `docs/developer/spec-kit.md`.
  - `specs/047-runtime-memory/` artifacts.
- **No new dependencies**; no changes to guest protocol, playback, release signing,
  Android/Windows behaviour or `docs/website/`.
- **Measurement**: isolated temporary profile, idle PSS sum via `/proc/*/smaps_rollup`,
  CPU ticks and `/proc/*/io`; compare built-in defaults against explicit overrides on
  the same locally built binary and against the published v0.2.6 AppImage experiments.

## Constitution Check

- Master remains the single authority; no guest/admin surface changes.
- Guest listener untouched; default-off relay (spec 016) remains unchanged.
- English-only code/docs; no secrets/local paths; user overrides preserved.
- Spec-driven traceability under `specs/047-runtime-memory/`.

## Phase 0: Research

Completed in `research.md`: selected `WEBKIT_DISABLE_DMABUF_RENDERER=1` and
`MALLOC_ARENA_MAX=2` from measured variants; documented early re-exec timing for
glibc and analysis cache bounds.

## Phase 1: Design

- Add a pure runtime-default decision helper plus Linux startup installer in
  `apps/master/src-tauri/src/lib.rs`:
  - Resolve defaults only when env vars are absent.
  - Re-exec the current executable with the defaults via safe `CommandExt::exec` so
    glibc reads `MALLOC_ARENA_MAX` at process start and WebKit children inherit it;
    keep the crate free of `unsafe` code and keep non-Linux startup unchanged.
- Replace the `analysis_records` map handling with a bounded cache wrapper preserving
  existing map-style reads (`get`, `iter`, `contains_key`, `len`, `clear`) while
  tracking insertion/refresh order. Production inserts protect keys from
  `analysis_candidate_order` (current track + lookahead). Cap `128`.
- Add unit tests:
  - Runtime default resolution respects explicit overrides and invalid values.
  - Cache caps size, refreshes existing keys, preserves protected keys, clears order.
- Update developer docs and Spec Kit index; record final measurements and validation.

## Phase 2: Tasks

See `tasks.md`. Implementation order: runtime defaults -> analysis cache -> docs ->
full validation -> local build measurement.

## Post-Design Constitution Check

- No new protocol or authority changes; no guest listener changes; no new deps; tests
  and docs included. Ready to implement.
