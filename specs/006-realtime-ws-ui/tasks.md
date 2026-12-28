# Tasks: Realtime WebSocket UI, Unified Party Screen & Analysis Reliability

- [x] T001 Fix guest/screen thumbnails (remove hidden+lazy trap, opacity fade-in over fallback, keyed DOM rows) and add browser caching for successful `/api/thumbnail/` responses while keeping CORP cross-origin.
- [x] T002 Replace default party name with `Party Player`; apply the current `Fair play. Loud.` branding in Master, guest and party screen.
- [x] T003 Extend `/ws` with `playback`, `presence` and `invite` messages plus heartbeat/presence ticks; add `/api/invite`; broadcast playback/presence/invite changes; remove Ping end-to-end.
- [x] T004 Presence grace period: disconnected guests go offline immediately, stay visible for 60 s, then disappear while keeping session/queue; Master receives live presence events.
- [x] T005 Refactor guest client to WebSocket-first (REST only bootstrap/fallback), keyed queue/member rendering with round separators and BPM/style badges, fixed player/queue/search thumbnails.
- [x] T006 Unify party screen: remove Svelte `/kiosk`, rewrite `/screen` on the kiosk presentation with WebSocket stream, large QR, LAN/Tunnel selector, Copy/Share, fullscreen and cursor auto-hide; Master opens loopback `/screen#token`.
- [x] T007 Master Room: remove Ping UI/state/API, filter presence to visible guests, host pinned without actions, update copy; InviteCard LAN/Tunnel labels.
- [x] T008 Fix local analysis Opus WebM/Ogg decoding via streaming `party-audio` decoder + resampling, decode each file once, add Opus fixture test, add analysis worker panic/poison resilience.
- [x] T009 Update tests, specs, README/architecture docs, rebuild Linux arm64 release and run smoke checks.
- [x] T010 Restructure the WebSocket protocol v2: atomic `sync`, lightweight event-driven
  `playback` anchors, separate per-playback `waveform` messages, deduplicated presence,
  pre-serialized/coalesced broadcasts, and `/api/sync` + `/api/waveform` REST fallback.
