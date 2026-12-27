# Tasks: UX Stability, Master Player Layout & Guest Fixes

**Input**: `specs/003-ux-stability/`

## Phase 0 — Setup & documentation

- [x] T001 Create `feature/003-ux-stability` branch, Spec Kit files (`spec.md`, `plan.md`, `tasks.md`), update `.specify/feature.json`, write `docs/handoff-2026-12-26.md` [FR-010].
- [x] T002 Reproduce/establish tests for join, thumbnail CORP, waveform duration, seek responsiveness and autocomplete non-regression [FR-001–FR-004, FR-010].

## Phase 1 — Backend fixes (P1)

- [x] T003 Thumbnail CORP override on `/api/thumbnail/...` + header test; audit guest/TV image load/hidden handling [FR-002, US2].
- [x] T004 `AudioPlayer::seek` lock-free prepare + generation token + `PlaybackStatus.seekable`; streaming incomplete non-seekable until relink; concurrency tests [FR-004, US4].
- [x] T005 Waveform analysis returns decoded duration + peaks (vendored `opus-decoder` shift-overflow fix for long live Opus/WebM); Tauri waveform sidecar v3 validation/regeneration, status/error/duration, `party://waveform` event, guest playback duration fallback [FR-003, US3].
- [x] T006 Guest join robustness: server direct `joined` ack; client queue-until-WS-open, remove display-name matching, `/api/me` recovery/timeout retry; tests open/approval/rejected/rejoin/early-submit [FR-001, US1].
- [x] T007 Server/guest/TV waveform duration + fallback and thumbnail rendering fixes; keep skip semantics untouched [FR-002, FR-003, FR-008].

## Phase 2 — Master UI (P1/P2)

- [x] T008 Shared components/blocks: reliable `TrackThumb`, enhanced `Waveform` states/contrast/linear fallback, `NowPlayingBackdrop`, compact sticky Now Playing + expanded modal (in-page snippets sharing controls), `InviteCard` [FR-002, FR-003, FR-005, FR-006].
- [x] T009 Rewrite Master IA: 4 themes (Search default, Share, Room, Settings), remove Play workspace and mini-player; compact sticky Now Playing atop scrollable center; full-height Up next right column; compact Invite card in left sidebar [FR-005, FR-007].
- [x] T010 Expanded Now Playing modal (large artwork/waveform/transport/Skip/volume, Esc/backdrop/close, focus) and keyboard shortcuts + aria-live [FR-006, FR-009].
- [x] T011 Share workspace remove duplicate invite QR, keep TV links/QR/runtime/kiosk; Room/Settings cleanup; queue total duration/fairness tooltip; add feedback/dedupe; Stop/Restart confirmations; local search history + autocomplete retained; long provider titles sanitized/truncated to 120 chars before queueing (Master + guest) [FR-007, FR-009, FR-011].
- [x] T012 Kiosk: waveform states/fallback/duration, artwork backdrop, fullscreen + auto-hide cursor [FR-008].

## Phase 3 — Guest/TV polish

- [x] T013 Guest mobile: reconnect/offline banner, safe-area insets, remembered nickname, sheet swipe/tap close, optional haptics; waveform fallback/duration + thumbnail/backdrop; verify 3 tabs/skip semantics/presence [FR-008, FR-009].
- [x] T014 TV screen: fullscreen control, auto-hide cursor, artwork backdrop, waveform fallback/duration, compact status; stay read-only and public [FR-008].
- [x] T014b Owner refinements: Now Playing dock sticky at bottom with full-height larger artwork and expanded-size waveform; remove Master Vote controls (Skip only); in-memory playback history with cached-audio replay; right-column Up next/History tabs with host remove moderation; unlimited queue additions re-ranked on every add; sticky-bottom Invite with borderless large QR and no displayed URL [FR-005, FR-006, FR-012].

## Phase 4 — Verification & delivery

- [x] T015 Update README, `docs/build-linux-arm64.md`, `docs/architecture.md`, handoff, tasks checklist [FR-010].
- [x] T016 Run `cargo fmt`, clippy workspace + Tauri, `cargo test --workspace`, rodio tests, `pnpm check/build`, live waveform probe (No Logo Live Session + long WebM), autocomplete regression [SC-006, SC-007].
- [x] T017 Build Linux arm64 release via Podman (`scripts/dev-linux-arm64.sh`/`scripts/build-linux-arm64.sh`); smoke `/`, `/screen`, thumbnail CORP, join WS, waveform, seek responsiveness, QR, MPRIS; update hashes/test counts [SC-002, SC-006].
- [x] T018 Commit on `feature/003-ux-stability`, merge `--no-ff` into `develop`, remove branch/worktree/container [FR-010].

## Dependencies

T003–T006 independent after T002; T007–T008 depend on T003–T005; T009–T012 depend on T008;
T013–T014 parallel with T010–T012; T015–T018 final.
