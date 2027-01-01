# Architecture

Party Player is a local-first party music system. The Master desktop/mobile app is the
single authority for state, media resolution and playback. Guests are browsers served by
the embedded guest server; the optional OpenTunnel relay exposes the same guest surface
remotely when explicitly enabled.

## Components

### Application

- **`apps/master`** — Tauri 2 shell with a SvelteKit 3 SPA (Svelte 5, Vite, Tailwind CSS
  4) using the shared `@party-player/ui` design system and `@party-player/shared` logic.
  It contains the host console (Search, Sounds, Share, Room, Settings, Support,
  Contributors & Sponsors), mobile layouts, the party-screen window, native commands and
  the update flows. New backend modules keep `lib.rs` organized: `collection.rs` (host-only
  local index, scanning, tags and queries), `db.rs` (SQLite WAL/FTS5 storage), `power.rs`
  and `android_power.rs` (battery/power-saver policy) and `support.rs` (local funding
  reminder policy); the optional `media_controls.rs` drives MPRIS/Media3.
- **`packages/ui`** (`@party-player/ui`) — shared Svelte 5 + Tailwind v4 design tokens,
  accessible primitives (buttons, inputs, dialogs/sheets, toasts, tabs, slider, switch,
  virtual list) and media/domain components (`NowPlayingDeck`, `TrackArtwork`,
  `WaveformProgress`, queue/member/search/notification components) with no Tauri imports.
- **`packages/shared`** (`@party-player/shared`) — framework-free TypeScript for search
  normalization/merge/pagination, formatting, queue/likes/notifications helpers, i18n and
  guest protocol guards; unit-tested with Vitest.
- **`apps/guest`** (`@party-player/guest-web`) — Vite + Svelte 5 multi-page Guest/Screen
  app. `just build-web` emits deterministic hashed assets, PWA manifests, icons and a
  generated service worker to `build/guest`; `party-server` embeds that build at compile
  time (`build.rs` + `include_bytes!`) and serves `/`, `/join`, `/screen`, `/assets/*`,
  manifests, `/sw.js` and `/icons/*` under a strict CSP without inline scripts/styles.
  Guest mode is fully interactive; the TV screen is read-only with lyrics and an artist
  discovery overlay.

### Rust workspace crates

| Crate | Responsibility |
| --- | --- |
| `party-core` | Pure, I/O-free domain: participants, lobby, sliding fair rounds, skip motions and votes, audit trail, track ordering costs, Auto-DJ Director (10 styles, Balanced/Bold modes, plan/curve caches), auto-fill selector policy and notifications. No clocks, randomness or async. |
| `party-node` | Stateful orchestration on top of `party-core`: `PartyService`, snapshots, joins, moderation, playback lifecycle, proposals, votes, history and presence helpers. |
| `party-media` | Provider-agnostic discovery, metadata, thumbnails and downloads: shared pooled HTTP agents, multi-source dedupe/merge/grouping, artist/album/quality metadata, `innertube-rs` YouTube, default anonymous `rsoundcloud`, optional yt-dlp/Invidious and official SoundCloud OAuth providers, progressive downloads, LRCLIB lyrics and bounded caching. |
| `party-audio` | Decoding and playback primitives: pure fades, Opus/WebM demux/decode, extended Symphonia fallback decoder, Auto-DJ effects (delay/ping-pong, reverb, saturation, riser, resonant filters), EBU R128 loudness/true-peak limiter, bounded preload, deterministic offline renderer and sample-clocked automation; the `rodio` feature provides the cpal output backend and dual-deck engine. |
| `party-analysis` | Local analysis pipeline: shared lazy checksum-verified Beat This!/PANNs ONNX registry, fingerprint-keyed inference cache, single streaming decode producing DSP/loudness/duration/waveform/fingerprint, compact waveform BLOB codec, DSP fallback, key/Camelot detection, optional ReccoBeats enrichment and validated sidecar caches. |
| `party-server` | Embedded axum guest server: authentication/session exchange, self-only embedded Guest/TV assets with strong ETags/304, strict CSP and no-inline policy, REST bootstrap/fallback, WebSocket realtime channel, thumbnail proxy, lyrics endpoint, rate limits, mDNS and QR/invite helpers. Host/admin routes are never exposed. |
| `party-tunnel` | Opt-in remote exposure through embedded OpenTunnel 0.7.0 behind a `TunnelProvider` abstraction; leases, teardown and status. |
| `party-toolchain` | Experimental verified toolchain manager (yt-dlp, Deno, FFmpeg) with pinned hashes, smoke tests, atomic activation, rollback and update freeze; not used by the default Innertube/SoundCloud path. |

The workspace has one root `Cargo.lock` and `target/`.

## Runtime flow

```mermaid
flowchart LR
    Guest[Guest browser] -->|HTTP + WebSocket| Server[party-server]
    TV[Party screen / TV] -->|HTTP + WebSocket| Server
    Server --> Node[party-node]
    Node --> Core[party-core]
    Node --> Media[party-media]
    Node --> Audio[party-audio]
    Node --> Analysis[party-analysis]
    Master[Master Tauri UI] -->|Tauri IPC| Node
    Node --> Tunnel[party-tunnel / OpenTunnel]
    Tunnel -.-> Server
    Audio --> Speakers[Audio output]
```

### Startup and party lifecycle

On launch the Master initializes settings, history, likes, cached analysis, model warmup
and the audio engine. On Linux desktop, startup applies memory-conscious runtime defaults
before GTK/WebKit initialization when the corresponding environment variables are unset:
`WEBKIT_DISABLE_DMABUF_RENDERER=1` for the WebKitGTK shared-memory renderer path and
`MALLOC_ARENA_MAX=2` (applied via a safe early re-exec so glibc reads the allocator
limit at process start and WebKit children inherit it). Explicit non-empty environment
values always take precedence. The in-memory analyzed-track record cache is bounded to 128
entries with insertion-order eviction that protects the current playback and analysis
lookahead candidates; persisted SQLite/sidecar analyses remain the reload source.
Starting the party starts the embedded guest server preferring the
persisted TCP port `43123` (default bind `0.0.0.0`), binds an ephemeral port with a host
warning and unchanged preferred-port retry when it is unavailable, advertises mDNS
`_partyplayer._tcp.local.` when possible and creates the OpenTunnel route using the actual
bound port. Stopping the party deliberately closes guest WebSockets with `4001`
(`party-stopped`), clears/revokes sessions as configured and tears down guest access, mDNS
and the tunnel; a Master exit or crash is a transient close and keeps persisted sessions so
guests can resume after restart. Android runs a foreground media playback service with a
MediaStyle notification and audio focus.

The Master runs a typed `party-core` domain event bus shared with `PartyService` and the
guest server. Authoritative transitions publish join, presence/removal, skip-vote and like
events; a Master-only notification service applies preferences, coalescing, bounded persisted
history and unread state and emits `party://notifications`/`party://notification-toast`.
Notification data never enters guest snapshots or WebSocket payloads.

### Guest session and realtime flow

1. The QR code contains an invite token in the URL fragment (`#token` / `#t=token`), so
   the token is not sent in the HTTP request line or `Referer`.
2. `POST /api/session` validates the token and sets an `HttpOnly`, HMAC-signed revocable
   session cookie backed by `guest-server-state.json`; the token is removed from the URL.
   Rotation/revocation invalidates old signed cookies and closes affected sockets with
   `4003` (`session-revoked`/`removed`/`left`).
3. The guest opens `/ws` (and the read-only party screen opens `/ws?screen=1`, excluded from
   guest presence); protocol v2 sends one atomic `sync` (`snapshot`, lightweight `playback`
   anchor with `playback_id`, optional `waveform` peaks keyed by `playback_id`, `presence`,
   `invite`, `server_instance_id`). Subsequent broadcasts are event-driven: `snapshot` on
   party changes, `playback` on state/seek changes plus a 30 s position resync (clients
   extrapolate progress locally), `waveform` once per playback when ready, `presence` only
   on visible changes and `invite` on LAN/tunnel changes. Frames are serialized once per
   broadcast and coalesced latest-wins per slow connection. Native WebSocket Ping frames are
   sent every 15 s; only native Pong refreshes liveness, and a connection stale for 45 s is
   closed with `4004` (`stale-heartbeat`). HTTP requests and application messages never
   refresh presence. Clients reconnect with exponential backoff plus jitter, preserve their
   rendered state, show `Reconnecting…`, honor `Retry-After`, and clear sessions only on
   HTTP 401 or terminal `4001`/`4003` closes.
4. A guest without a live heartbeat-verified socket is visible offline immediately and stays
   in Room indefinitely with their session/cookie and pending Up next tracks preserved; they
   can reconnect or rejoin at any time. An explicit leave removes the guest from Room while
   keeping their queued music and session valid; host removal still clears their queue and
   revokes their session. A 30 s debounced `GuestOffline` event suppresses transient reconnect
   noise.
5. Guest actions over WebSocket (`join`, `submit_proposal`, `vote`, `request_skip`,
   `leave_party`, `refresh`) are validated against the session and party state. REST endpoints
   (`/api/sync`, `/api/state`, `/api/playback`, `/api/waveform`, `/api/search`,
   `/api/lyrics/current`, `/api/presence`, `/api/invite`, `/api/qr`,
   `/api/thumbnail/...`) provide bootstrap and disconnected fallback; the pages use the single
   `/api/sync` endpoint while `playback` stays free of waveform peaks.
6. Host/admin operations are available only through Tauri IPC.

`party-server` never trusts loopback peers, `Host` headers or forwarding headers. In
particular OpenTunnel traffic is treated as untrusted and authenticated only through
the session exchange.

### Search, media and analysis

- YouTube search and stream resolution use `innertube-rs` in-process (no yt-dlp binary
  in the default path). Optional environment credentials/PO tokens and fallback clients
  handle HTTP 403 responses; provider failures trip a circuit breaker and search falls
  back to SoundCloud.
- SoundCloud uses the anonymous `rsoundcloud` provider by default (search plus HLS fMP4
  or MP3 downloads with progress, cancellation and cleanup). Preview snippets (`snipped`
  transcodings or `preview_mp3_128_url`) are rejected with a clear preview-only error and
  stale cached previews are detected/cleaned before reuse. The official OAuth 2.1 + PKCE
  provider remains optional.
- Search duration filtering is applied by the host and returned to guests; guests have
  no filter controls.
- The Master shares one `DiscoveryService` across its search/suggestion/quality commands
  and the guest server adapter. It merges duplicate provider results (normalized
  title/artist/duration, noise/remix/accent folding), groups albums only when album
  metadata exists, resolves artist/album metadata and lazy audio quality labels, and
  pages beyond 120 results with cursor fingerprints, repeated-cursor guards, LRU/TTL
  caches and in-flight request coalescing. Guests see the same merged DTOs with
  host-verified Cached/Local badges and may queue host-verified available local tracks
  using only their opaque source ids.
- Downloads are bounded and cache-aware; progressive playback can begin from a growing
  container (Opus/WebM, fragmented MP4/AAC, MP3) with fallback to complete-file
  playback. Prefetch runs independently in queue order. Orphaned `.part` files are
  cleaned at startup and audio cache is pruned to 2 GiB.
- Analysis terminology and behavior are unified (spec 034): **File scan** enumerates
  folders without opening audio, **Tag reading** reads lightweight tags/duration
  automatically in the background, **DJ analysis** computes BPM/beatgrid/key/style/
  energy/vocal/loudness/waveform, **DJ-ready** marks completed heavy analysis, and
  **On demand** marks tracks not yet DJ-analyzed. Heavy DJ analysis is strictly
  on-demand and bounded to the current playback plus the next `ANALYSIS_LOOKAHEAD = 2`
  queued tracks; there is no full-library background analysis and no manual full-library
  reanalysis UI or public command. Tracks leaving the window are cancelled back to `On demand`;
  completed results stay cached and failed tracks retry when they re-enter the window.
  Persisted local analysis records are rehydrated into the bounded Up-next window on
  startup/entry (SQLite or app-owned sidecar) so already DJ-ready local tracks keep their
  insights and Auto-DJ features; if the collection row is done but the full record cannot
  be loaded, the track is re-analyzed instead of being skipped forever.
  Legacy manual/pending jobs are purged on startup/migration (done analyses preserved),
  and any residual background job is surfaced in the activity bar with an explicit Stop
  action that clears the queue and resets non-done tracks. Cooperative
  cancellation/requeue, retry caps and the bounded low-priority lane still apply.
  Playback activity uses `playing && !paused` (plus transient preparing/loading/seeking/
  transitioning), so paused loaded playback never blocks analysis or shows "Paused
  during playback"; stop/skip/remove clear cooldowns and wake the loop immediately.
  `pause_analysis_on_battery` applies to automatic tag reading only (battery/low power/
  power-saver via Android `PowerManager`/BatteryManager, Linux sysfs; unknown state is
  normal); playback and current/next DJ analysis are never paused by it. Models are
  loaded lazily once per directory/version and shared across lanes; ONNX inference is
  serialized on a bounded Rayon pool. One streaming decode per track produces analysis,
  loudness/DSP, duration, waveform peaks and an audio fingerprint, enabling a deterministic
  per-stage inference cache. Waveform peaks are stored as a compact versioned BLOB. Cached
  provider audio may keep sidecars next to its cache file and mirrored in app data;
  user-folder local tracks are **never** modified, and their analysis is written only to
  the app database/sidecars.
- **Sounds / collection and storage:** the host can register multiple music folders
  (native paths, plus Android SAF trees without copying), incrementally scan supported
  audio formats (MP3, M4A/M4B/MP4 AAC/ALAC, AAC, FLAC, WAV PCM/ADPCM, CAF, OGG/OGA
  Vorbis/Opus, Opus, WebM, MKV with supported codecs), read bounded `lofty` tags
  (title, artist, album, album artist, genre, year, track/disc, container format) and
  query with search/filter/sort/pagination through SQLite WAL + FTS5 (schema migrations,
  legacy JSON import, batched writes, storage stats, scoped cache clearing, validated
  merge/replace JSON export/import). Folder add/rescan commands register the folder as
  queued and return immediately; a serialized low-priority scan queue enumerates folders
  and persists tracks in batches while publishing throttled lightweight
  `party://collection-progress` summaries (folder counts/scan state, including discovered
  track count on Android SAF, without a track array), preserving checkpoints and
  cancellation on removal so users can keep adding folders. On Android, SAF tree
  enumeration streams batches without a 10 000-entry cap and does not open audio files
  during scan; a persistent pool of 4 low-priority metadata worker threads later reads
  tags/duration with `lofty` through the official `tauri-plugin-fs` Android bridge in
  batches of 16, emitting small `party://collection-metadata` track deltas and a final
  full `party://collection` snapshot. Each probe has a 9-second timeout; a stuck worker
  is abandoned/replaced and the track keeps its filename fallback so one pathological
  file cannot stall the queue. Tag reading continues while playback is playing or paused
  and can be paused/resumed/stopped from the activity bar without affecting DJ-ready
  data or playback. Full snapshots are reserved for structural changes and final
  completion; progress ticks never resend the full 12 000-track library. Heavy DJ
  analysis stays bounded to the current + next two queued tracks and uses the same
  delta/summary events for local progress. Existing pending/analyzing/failed library
  tracks migrate to `unanalyzed` without automatic jobs; done analyses are preserved and
  SAF metadata is refreshed once. The Master shows a global activity bar below the header
  for File scan -> Tag reading -> DJ analysis phases, pause/stop states and a direct
  click target that opens the Music folders dialog. Local tracks use
  `provider = "local"` with an opaque stable `source_id` and never expose paths to
  guests. The audio cache is also listed as
  cached YouTube/SoundCloud rows. Automatic queue fill never triggers on a cold start:
  it arms when the user first starts playback of a user-provided queue and then proposes
  exactly one track from the host's most-liked artists (history fallback, excluding
  recent/current/pending tracks) whenever that queue drains while enabled; the host can
  also trigger one addition explicitly (`request_auto_fill` / "Add a track
  automatically"). User submissions remove/suppress auto-fill before playback and guests
  see an `auto_filled` flag. Only the host display name is configurable; the `host_label`
  wire field is permanently `Host` and legacy custom labels normalize to it without
  trusting guest input. On Android, SAF documents are resolved to validated document
  URIs and opened through `tauri-plugin-fs`'s Android file-descriptor bridge (no
  `/proc/self/fd`, no copy into app storage); analysis/waveforms use reopenable
  reader-backed input and results stay in the app database/app data. Folder permission
  persistence uses granted result flags and authority/tree-id matching; per-file or
  per-track failures are non-fatal so unreadable files do not abort the whole folder,
  and revocation during scan/analysis marks the folder unavailable with clear
  re-authorization guidance.
- **URL support and OS sharing:** `party-media::parse_music_url` validates YouTube and
  SoundCloud track URLs strictly (no arbitrary hosts/credentials/ports). The Master
  resolves URLs via `resolve_music_url` (Innertube/SoundCloud metadata), accepts pasted
  URLs in search, Android `ACTION_SEND` text shares through `SharePlugin`/`take_shared_url`
  and desktop CLI URL arguments, and opens allowlisted provider links externally with
  `open_external_url` (xdg-open/browser or Android default app). Guest search uses the
  same allowlisted resolution endpoint.
- **Quality metadata:** search providers and local files expose codec, container, bitrate
  and (where known) sample rate, bit depth and channels. SQLite schema v2 stores local
  audio properties. Shared TypeScript helpers classify a red→orange→yellow→green quality
  level (neutral unknown) and render accessible `QualityBadge` labels across Master,
  Guest, TV and Sounds.

### Playback and Auto-DJ

See [playback-and-autodj.md](playback-and-autodj.md) for the detailed domain and audio
rules. In short: fair sliding rounds assign turns, Auto-DJ ordering uses BPM/style/
energy, skip votes target only the current track, and playback uses a dual-deck engine
with a safe timed-fade fallback. Seeking cancels/replans active transitions.

### Updates

See [updates.md](updates.md). Desktop uses the signed Tauri updater with `latest.json`
and `.sig` artifacts; Android downloads the matching ABI APK, verifies its SHA-256 and
launches the system package installer after explicit user confirmation.

## Storage and data

Party state is authoritative in the Master and synchronized to guests via WebSocket. The
durable room/queue session (lobby members and pending joins, sliding-round scheduler and
Up next order, current playback, skip/auto-fill state, host-verified track metadata and
monotonic identifiers) is versioned as JSON in the canonical SQLite `meta` table
(`party_session_v1`), restored before the guest server starts and written when the party
snapshot changes / on graceful exit. Runtime history and likes keep their dedicated SQLite
tables and are seeded after restore; live reachability is rebuilt from presence. Local
persistence uses per-user application directories:

- **Application cache directory:** `audio/`, `thumbnails/`, `models/`, lyrics cache and
  related derived files.
- **Application data directory:** `settings.json` (including followed artists, migrated
  once from the legacy cache location), `history.json`, `likes.json`, `collection.json`
  (folders, scanned tracks, persisted analysis summaries/status), `notifications.json`
  (bounded Master notification history/read state), `guest-server-state.json` (versioned,
  atomically written, HMAC-verified server instance id, preferred port, invite token,
  session signing secret and persisted sessions), and `analysis/` sidecar mirror including
  `local-<source_id>.analysis.v1` for user-folder tracks. State files use user-only
  permissions (`0600` files/`0700` directories on Unix); corrupt or tampered server state
  is quarantined/reset safely on startup.
- User music folders are read-only to Party Player: removing a folder from Sounds deletes
  only index entries and app-data analysis sidecars.
- **Audio cache** is pruned to 2 GiB; timestamps and durations accompany cached files.
- No telemetry or remote account storage exists.
- Invite and session tokens, signed cookies and signing secrets are never written to logs.

## Security boundaries

| Boundary | Exposure | Controls |
| --- | --- | --- |
| Guest listener | LAN HTTP + WebSocket | Invite exchange, HMAC-signed persisted revocable session cookie, heartbeat Ping/Pong presence, per-session rate limits, self-only CSP, no host routes, proxied thumbnails, untrusted metadata |
| OpenTunnel route | HTTPS + WSS relay | Explicit host start, same guest authentication, no trust in forwarding headers, automatic teardown |
| Host/admin plane | Tauri IPC only | Not exposed by the guest server or tunnel; host overrides recorded in history; local files use opaque IDs and guests may submit `local` provider tracks only when the host collection confirms the id is available; notification history/commands are Master-only; invite rotation and session revocation act on active sockets |
| LAN discovery | Optional mDNS | Safe TXT metadata only; no invite URL or secrets |
| Outbound media | Master only | Guests never contact providers directly and cannot submit arbitrary URLs |
| Updates | HTTPS to GitHub Releases | Signed desktop updater with signature verification; Android SHA-256 manifest check plus system installer confirmation |

## Platform scope

Releases cover Linux amd64/arm64 (binary + AppImage), Windows x64/arm64 (raw `.exe` +
NSIS installer) and four Android ABIs (`arm64-v8a`, `armeabi-v7a`, `x86_64`, `x86`).
Apple builds are not in the current release matrix.
