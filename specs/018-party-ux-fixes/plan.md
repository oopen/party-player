# Implementation Plan: Party UX Fixes and Search Reliability

**Branch**: `feature/018-party-ux-fixes` | **Date**: 2026-12-28 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Master frontend/backend: `apps/master/src/routes/+page.svelte`,
  `apps/master/src/lib/api.ts`, `apps/master/src-tauri/src/lib.rs`.
- Guest/TV server and clients: `crates/party-server/src/{http.rs,search.rs,lib.rs,actions.rs,guest/index.html,guest/screen.html}`
  and tests; `crates/party-node/src/service.rs`; optional `crates/party-core/src/{events.rs,notifications.rs}`.
- Android build: `apps/master/src-tauri/Cargo.toml` retains rquickjs 0.14 bindgen;
  desktop folder picker in `apps/master/src-tauri/src/lib.rs` gated with `#[cfg(desktop)]`.

## Design

1. **Search pagination**: keep cursor APIs; add intersection sentinel/scroll trigger on
   Master and guest; guard concurrent page/search requests; queue latest query; retry
   cleanly on 429/timeout/network.
2. **Search metadata/badges**: extend Master `MusicSearchItemDto`/`MusicSearchResult` and
   `GuestSearchItem` with optional/serde-default `cached`; mark local provider rows as
   Local; add reusable badge markup/styles in Master and guest search rows/suggestions.
3. **Leave/offline removal**: remove current-playback clearing from explicit leave and
   offline grace removal in `party-node`, update unit/integration expectations; keep host
   kick behavior unchanged unless tests require shared semantics.
4. **Skip notification**: store requester on skip motion/view; publish actor on skip-open
   event; guest client detects newly opened motion by playback id and shows one non-blocking
   toast/banner with Skip/Keep actions; avoid showing duplicate on reconnect; update Master
   notification detail/actor wording if applicable.
5. **Party screen HUD**: rename network pill (e.g. Remote ready / LAN only) with explanatory
   title/aria; keep/verify clock and date labels and mobile visibility.
6. **Android compile**: add `#[cfg(desktop)]`/`#[cfg(mobile)]` branches to
   `pick_collection_folders`; ensure no desktop-only dialog APIs leak into Android builds;
   retain rquickjs 0.14 bindgen pin and lockfile.
7. **Validation**: subagent tests, then full workspace `just check-all`, `just test-all`,
   `just build-web`, `just check-docs`; release matrix Android verification before tag.
