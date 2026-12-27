# Implementation Plan: UX Stability, Master Player Layout & Guest Fixes

**Branch**: `feature/003-ux-stability` | **Date**: 2026-12-26 | **Spec**: [spec.md](./spec.md)

## Summary

Fix the post-`feature/ux-refactor` regressions (guest join, missing thumbnails, missing
waveforms, seek freeze) and implement the validated Master layout: a single Search home
with a compact sticky Now Playing block (artwork backdrop + expanded modal), a full-height
Up next column, and an Invite QR/copy card in the left sidebar. Add targeted guest/TV/kiosk
polish and Master UX quick wins, then rebuild and document the Linux arm64 release.

## Technical Context

**Language/Version**: Rust 1.100.1 (edition 2024), Svelte 5 / SvelteKit 3 / TypeScript 6,
Tauri 2.13.1. Embedded guest/TV pages are dependency-free HTML/CSS/JS.

**Dependencies**: unchanged (no new crates; existing `souvlaki 0.9.3` MPRIS stays).

**Audio**: `party-audio::playback` gains lock-free seek preparation, `seekable`,
generation token and `WaveformAnalysis` with decoded duration.

**Server**: `party-server` CORP override on thumbnails, join acknowledgement, guest/TV
page fixes and JS queue-until-open behavior.

**Master**: Tauri DTOs for `seekable` + waveform state/status/error/duration; Svelte
components (`Waveform`, `TrackThumb`, new `NowPlayingBackdrop`, `NowPlayingCard`,
`NowPlayingExpanded`, `InviteCard`, modal helpers); `+page.svelte` layout rewrite;
kiosk adjustments.

**Testing**: offline Rust unit/integration tests (audio concurrency, waveform duration and
sidecar, server headers/join, search suggestion regression), `svelte-check`, live probes
for waveform/long video, Podman Linux arm64 Tauri build, release smoke and MPRIS smoke.

## Constitution Check

- Local-first: all fixes operate on local caches/server; no cloud dependency added.
- Master authority: only host controls stop/start/skip override; TV stays read-only.
- Secrets: no tokens/secrets added to logs; invite tokens stay session/fragment scoped.
- Test-first / evidence: failing tests added for seek responsiveness, join ack, CORP,
  waveform duration/cache; live No Logo probe recorded.
- English artifacts: code, docs, specs, UI default English.
- Explicitly out of scope: Chromecast, DLNA/native cast, Android SDK build, manual proposals.

## Design

### 1. Seek (`crates/party-audio/src/playback.rs`)

- Add `generation: Arc<AtomicU64>` to `AudioPlayer`; increment on `play_spec_*`,
  `play_transition`, `stop_with_fade`, `stop_immediate`; each `seek` also uses its own
  incremented token (shared counter) so newer seeks/play/stop invalidate older ones.
- `SingleActive` stores `generation: u64`; `seek` snapshots `(mixer, spec, fades,
  duration_hint, generation)` under a short lock, rejects transitions, rejects
  `spec.stream.is_some()` with `SeekFailed("...downloading...")`.
- Outside the lock: open source, determine duration, `try_seek`, spawn buffered faded
  source (waits prebuffer on its own thread/channel). Then briefly lock: if token/
  generation changed or active no longer matches, drop prepared player and return a
  cancelled/clean result (leave current playback alone); otherwise take old active, stop it
  and install new player preserving current paused/volume state.
- `PlaybackStatus` adds `seekable: bool`: single active `spec.stream.is_none() && !finished`
  (false before relink, true for complete file), false for transition/none.
- `relink_stream_path` preserves generation and exposes seekable once file is complete.
- Tests: slow/blocking reader seek does not block `status()`/`stop_immediate()`; stream is
  non-seekable until relink; stale seek cannot overwrite stop/new play.

### 2. Waveform (`party-audio` + Tauri + UI)

- Add `WaveformAnalysis { peaks: Vec<f32>, duration_secs: f64 }` and
  `analyze_waveform_with_duration(path, bins, hint)`; existing `compute_waveform*` wrap it.
  Decode counts channel-aligned frames and sample rate to compute actual duration fallback
  (`duration_secs` from decoded stream; or hint if no samples). Works for SoundCloud fMP4
  and long WebM (live).
- Tauri: `WaveformState { playback_id, peaks, ready, duration_secs, status, error, path }`;
  DTO mirrors fields; sidecar `.waveform.v3` with metadata `{version:3, file_size,
  duration_secs, peaks}`; reject wrong version/length/non-finite/all-zero/size mismatch;
  regenerate. On completion emit `party://waveform` (and keep polling endpoint), publish
  guest playback with duration fallback (`PlaybackStatusDto.duration_secs` uses waveform
  duration when audio status has none), error state set and emitted.
- UI: `Waveform.svelte` accepts state/loading/interactive/disabled and renders placeholder
  or linear fallback; no fake `[0.1]` bars; higher unplayed-bar contrast; Master/kiosk/
  guest/TV show peaks and duration fallback; `getCurrentWaveform` types updated.
- Tests: duration-less source analysis returns duration > 0; sidecar validation/regeneration;
  live ignored probe for No Logo Live Session + generic long WebM.

### 3. Thumbnails (`party-server` + TS components + pages)

- `security_headers`: keep `same-origin` globally except `/api/thumbnail/...` responses get
  `Cross-Origin-Resource-Policy: cross-origin`; add server test.
- `TrackThumb.svelte`: track `loadedSrc`/`failedSrc` keyed by `src`; no `$effect` resetting
  load state; use `$derived` for visibility; fallback initials/gradient.
- Guest/TV CSS: `[hidden] { display: none !important; }` already present on guest/screen;
  audit inline image styles/onload ordering so load event isn't lost (set handlers before
  `src`, show only once loaded); add regression checks in server tests. Use thumbnails as
  Now Playing backgrounds in Master/kiosk/guest sheet/TV.
- Verify actual Tauri release WebView via smoke.

### 4. Guest join (`party-server`)

- Server: `ServerMessage::Joined { participant, pending }` sent directly to the joining
  socket on successful `join`; `ActionOutcome::Broadcast` still broadcasts snapshot.
  Keep session mapping authoritative. Tests for open/approval/rejected/rejoin and ack.
- Client (`index.html`): maintain pending outbound action queue (`state.outbound`); when WS
  not OPEN, queue actions (join first) and show "Connecting…" without resetting
  `pendingJoinName`; on `onopen` flush queue. Remove display-name snapshot matching from
  `applySnapshot`; call refresh + `/api/me` on join ack and snapshots. Join timeout retries
  via `/api/me` + `refresh`; ignore `already joined` by resolving identity via `/api/me`.
  Ensure `request_skip`/queue/vote queue safely too or prompt when offline. On reconnect
  flush `refresh`.
- Tests/scripts: server WS integration tests parse `joined`; page JS regression assertions
  (queue-until-open, no display-name matching, /api/me recovery); LAN + OpenTunnel manual
  smoke via release binary.

### 5. Master layout (`apps/master/src/...`)

- Shared helpers/components:
  - `NowPlayingBackdrop.svelte`: thumbnail background URL + overlay (no blur), fallback
    gradient.
  - `NowPlayingCard` (inline in `+page.svelte`) sticky-bottom dock: backdrop, full-height
    ~112 px `TrackThumb`, title/proposer, expanded-size `Waveform` (`lg`) with states, times,
    Play/Pause, **Skip** only (no Master vote controls), volume icon/popover, expand button.
  - Expanded modal: same backdrop, large artwork (280–320 px), title, proposer, large
    waveform, Play/Pause, Skip and volume; Escape, backdrop click, close button; focus handling.
  - `InviteCard.svelte` sticky-bottom in sidebar: large borderless QR (no padding frame, no
    displayed URL), Share/Copy link button, Public/LAN toggle if tunnel active; hidden/minimal
    state when runtime inactive.
  - Right column: full-height `Up next` / `History` tabs; Up next host remove button per
    proposal; History entries with Replay button (re-add via `host_add_track`). Pending queue
    unbounded by default (`FairTurnScheduler` default = `usize::MAX`).
- `+page.svelte`: `Workspace = 'search' | 'share' | 'salon' | 'settings'` default `search`;
  remove Play markup; center column scroll container with sticky Now Playing header and
  body content (Search default) followed by sticky-bottom Now Playing; right column
  Up next/History full height; left sidebar nav + sticky-bottom Invite card, no mini-player;
  Share workspace removes invite QR (keeps TV
  screen links/QR, runtime, kiosk); add keyboard shortcuts, aria-live, local history,
  add/dedupe feedback, confirmations for Stop/Restart, queue total duration/fairness
  tooltip, search autocomplete retained.
- Responsive narrow: right Up next becomes a drawer/toggle; sticky Now Playing remains.
- Kiosk: `Waveform` states/fallback + duration fallback from waveform, thumbnail backdrop,
  fullscreen button and auto-hide cursor.
- Guest/TV: reconnect/offline banner, safe-area, remembered nickname, sheet swipe/tap
  close + haptics, waveform fallback/duration, TV/kiosk fullscreen/cursor hide; keep
  skip-vote semantics unchanged.

### 6. Non-regression, docs, release

- Autocomplete regression: keep Master debounce suggestions and guest `/api/suggest`;
  add tests/smoke checks (server HTML JS assertion + `svelte-check`/manual release smoke).
- Run fmt/clippy, workspace tests, rodio tests, Tauri clippy, svelte-check/build, live
  probe (No Logo + generic), release build Linux arm64 in Podman, smoke release pages,
  thumbnail headers, join WS, waveform, seek, QR, MPRIS via dbus-run-session.
- Update README, docs/build-linux-arm64.md (hashes, test counts, known-issues resolved),
  docs/architecture.md, handoff, Spec Kit (feature.json/tasks).
- Commit on feature branch, merge --no-ff to develop, clean branch/worktree/container.

## Files

- `crates/party-audio/src/playback.rs` (+ tests)
- `apps/master/src-tauri/src/lib.rs` (DTO/state/waveform/seek/guest playback/events)
- `crates/party-server/src/{http.rs,actions.rs,guest/index.html,guest/screen.html}` (+ tests)
- `apps/master/src/lib/{api.ts,components/*,routes/+page.svelte,routes/kiosk/+page.svelte}`
- `specs/003-ux-stability/*`, `docs/handoff-2026-12-26.md`, `README.md`,
  `docs/build-linux-arm64.md`, `docs/architecture.md`

## Risks

- Tauri WebView image loading (CORP/CSP/mixed content): verify real binary; fallback Tauri
  thumbnail data-url command only if needed.
- Long live waveform decode cost: background task + duration fallback + cache; cap bins at
  128 and allow UI fallback if slow/unavailable.
- Seek race with stop/play: generation token check under final lock; tests cover.
- OpenTunnel WebSocket through tunnel: queue/reconnect and `/api/me`+poll fallback ensure
  join still completes even if WS is delayed.
