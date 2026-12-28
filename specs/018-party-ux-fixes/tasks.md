# Tasks: Party UX Fixes and Search Reliability

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: Implemented locally (CI and release matrix pending)

## Master and build fixes

- [x] T001 Fix Master search infinite scroll auto-load with deduplication/retry and keep manual fallback.
- [x] T002 Add cached/local metadata and Cached/Local badges to Master search results and suggestions.
- [x] T003 Gate `pick_collection_folders` for desktop/mobile so Android release builds compile; keep rquickjs 0.14 bindgen lock intact.

## Guest, TV, party-node and skip fixes

- [x] T004 Fix guest search infinite scroll auto-load and Enter/search concurrency so "a search is already in progress" is not shown.
- [x] T005 Add cached/local badges and `cached` metadata to guest search results/suggestions.
- [x] T006 Keep current playback running on explicit guest leave and offline-grace removal; update tests.
- [x] T007 Broadcast skip-vote opened with requester name to all guests with one-shot notification and Skip/Keep actions; update Master notification wording as needed.
- [x] T008 Clarify party-screen network/clock HUD labels and update tests/docs.

## Convergence

- [x] T009 Update docs/spec-kit index and run full checks (`just check-all`, `just test-all`, `just build-web`, `just check-docs`).
- [ ] T010 Verify CI and Android/desktop release matrix green before next tag.
