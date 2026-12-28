# Feature Specification: Realtime WebSocket UI, Unified Party Screen & Analysis Reliability

**Feature Branch**: `feature/006-realtime-ws-ui`

**Created**: 2026-12-26

**Status**: Implemented

## Requirements

- **FR-001 Thumbnail delivery**: guest Search, Queue, Room/player art and the party screen always
  display provider artwork when available. Images must not start `hidden` while `loading="lazy"`
  (which prevented browsers from fetching them); they fade in over an initials/number fallback.
  `/api/thumbnail/{provider}/{source_id}` keeps `Cross-Origin-Resource-Policy: cross-origin` and
  adds `Cache-Control: public, max-age=86400` for successful images so realtime DOM updates reuse
  cached artwork.
- **FR-002 Branding**: the product is **Party Player** with tagline **Fair play. Loud.**;
  the default party name is `Party Player` (no hardcoded `Friday Night Party`).
- **FR-003 Unified party screen**: `/screen` served by `party-server` is the single read-only
  party screen. It mirrors the Master kiosk presentation (backdrop/artwork hero, waveform,
  round-grouped Up next with BPM/style badges, compact presence, clock, fullscreen, auto-hidden
  cursor). The duplicate Svelte `/kiosk` route is removed; the Master opens the loopback
  `/screen#token` URL. The invite panel shows a large borderless QR with a LAN/Tunnel selector
  and Copy/Share buttons without displaying the raw URL.
- **FR-004 Presence & Ping removal**: the host Ping action, Tauri command, server channel and
  WebSocket `ping` message are removed. The host is pinned in Room without Ping. Guests become
  offline immediately when their last WebSocket closes, remain visible for a 60-second grace
  period, then disappear from Room/presence until they reconnect; sessions and queued titles are
  preserved.
- **FR-005 WebSocket-first realtime**: `/ws` is the primary realtime channel for guests and the
  party screen. Protocol v2 bootstraps with one atomic `sync` (`snapshot`, `playback`,
  `waveform`, `presence`, `invite`); `playback` is a lightweight state/position anchor without
  waveform peaks and broadcasts on state changes plus a low-frequency resync, `waveform` is sent
  once per `playback_id`, `presence` broadcasts only on visible changes, and broadcast frames
  are pre-serialized and coalesced latest-wins per connection. Clients extrapolate progress
  locally and poll REST only during disconnected fallback; guest/screen DOM updates are keyed
  (queue rows, round separators, member rows) to avoid flicker and focus loss.
- **FR-006 Guest UI**: keep the validated 3-tab structure (Search / Queue / Room) with the fixed
  Now Playing + Skip dock and player sheet. Queue groups titles under `Round N · current`
  separators with BPM/style badges, player art and queue/search thumbnails are fixed, and
  presence/round data updates live over WebSocket.
- **FR-007 Analysis decoding reliability**: local analysis decodes WebM/Ogg Opus through
  `party-audio`'s pure-Rust streaming decoder (Symphonia has no Opus codec), resampling to
  32 kHz / 22.05 kHz with bounded buffers and falling back to Symphonia for MP3/AAC/M4A. Each
  file is decoded once per analysis; the analysis worker recovers poisoned state and turns
  panics/errors into per-track results so a bad track never freezes the UI or blocks playback.

## Verification

- Workspace tests (`party-core`, `party-node`, `party-analysis` including an Opus WebM fixture,
  `party-server` realtime integration tests), rodio tests, Tauri tests, clippy (`-D warnings`),
  `svelte-check`, Vite build.
- Local ONNX probe with Opus WebM fixture (BPM, beats/downbeats, PANNs probabilities).
- Release Linux arm64 rebuild and smoke tests (pages, WS, thumbnail CORP/cache).
