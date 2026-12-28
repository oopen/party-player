# Architecture

Party Player is a local-first party music system. The Master desktop/mobile app is the
single authority for state, media resolution and playback. Guests are browsers served by
the embedded guest server; the optional OpenTunnel relay exposes the same guest surface
remotely when explicitly enabled.

## Components

### Application

- **`apps/master`** — Tauri 2 shell with a SvelteKit 3 SPA (Svelte 5, Vite, Tailwind CSS
  4). It contains the host console (Search, Share, Room, Settings), mobile layouts, the
  party-screen window, native commands and the update flows.
- **Embedded guest pages** — self-contained HTML/CSS/JS served by `party-server`:
  `index.html` is the WebSocket-first guest app (`/` and `/join`); `screen.html` is the
  read-only party/TV screen (`/screen`).

### Rust workspace crates

| Crate | Responsibility |
| --- | --- |
| `party-core` | Pure, I/O-free domain: participants, lobby, sliding fair rounds, skip motions and votes, audit trail, track ordering costs, Auto-DJ Director and transition plans. No clocks, randomness or async. |
| `party-node` | Stateful orchestration on top of `party-core`: `PartyService`, snapshots, joins, moderation, playback lifecycle, proposals, votes, history and presence helpers. |
| `party-media` | Provider-agnostic search, metadata, thumbnails and downloads: `innertube-rs` YouTube, default anonymous `rsoundcloud`, optional yt-dlp/Invidious and official SoundCloud OAuth providers, progressive downloads, LRCLIB lyrics and bounded caching. |
| `party-audio` | Decoding and playback primitives: pure fades, Opus/WebM demux/decode, Auto-DJ automation and biquad DSP; the `rodio` feature provides the cpal output backend and dual-deck engine. |
| `party-analysis` | Local analysis pipeline: Beat This! ONNX rhythm model, PANNs MobileNetV2 style model, DSP fallback, key/Camelot detection, waveform/energy data, optional ReccoBeats enrichment and validated sidecar caches. |
| `party-server` | Embedded axum guest server: authentication/session exchange, self-only static pages, REST bootstrap/fallback, WebSocket realtime channel, thumbnail proxy, lyrics endpoint, rate limits, mDNS and QR/invite helpers. Host/admin routes are never exposed. |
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
and the audio engine. Starting the party starts the embedded guest server on an
ephemeral TCP port (default bind `0.0.0.0`), advertises mDNS `_partyplayer._tcp.local.`
when possible and creates the OpenTunnel route. Stopping the party tears down guest
access, mDNS and the tunnel. Android runs a foreground media playback service with a
MediaStyle notification and audio focus.

### Guest session and realtime flow

1. The QR code contains an invite token in the URL fragment (`#token` / `#t=token`), so
   the token is not sent in the HTTP request line or `Referer`.
2. `POST /api/session` validates the token and sets an `HttpOnly`, revocable session
   cookie. The token is removed from the URL.
3. The guest opens `/ws`; the server authenticates the session and pushes snapshots and
   events (`snapshot`, `playback`, `presence`, `invite`, history/waveform updates).
4. Guest actions over WebSocket (`join`, `submit_proposal`, `vote`, `request_skip`,
   `refresh`) are validated against the session and party state. REST endpoints
   (`/api/state`, `/api/playback`, `/api/search`, `/api/lyrics/current`, `/api/presence`,
   `/api/invite`, `/api/qr`, `/api/thumbnail/...`) provide bootstrap and fallback.
5. Host/admin operations are available only through Tauri IPC.

`party-server` never trusts loopback peers, `Host` headers or forwarding headers. In
particular OpenTunnel traffic is treated as untrusted and authenticated only through
the session exchange.

### Search, media and analysis

- YouTube search and stream resolution use `innertube-rs` in-process (no yt-dlp binary
  in the default path). Optional environment credentials/PO tokens and fallback clients
  handle HTTP 403 responses; provider failures trip a circuit breaker and search falls
  back to SoundCloud.
- SoundCloud uses the anonymous `rsoundcloud` provider by default (search plus HLS fMP4
  or MP3 downloads with progress, cancellation and cleanup). The official OAuth 2.1 +
  PKCE provider remains optional.
- Search duration filtering is applied by the host and returned to guests; guests have
  no filter controls.
- Downloads are bounded and cache-aware; progressive playback can begin from a growing
  container (Opus/WebM, fragmented MP4/AAC, MP3) with fallback to complete-file
  playback. Prefetch runs independently in queue order. Orphaned `.part` files are
  cleaned at startup and audio cache is pruned to 2 GiB.
- Analysis runs off the UI thread in bounded lanes (2 on desktop, 1 on Android),
  prioritized to the current track, active round and new additions. A fast DSP partial
  is published first, then rhythm/style enrichment. Sidecars are cached next to audio
  and mirrored in app data.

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

Party state is held in memory by the Master and synchronized to guests via WebSocket.
Local persistence uses per-user application directories:

- **Application cache directory:** `audio/`, `thumbnails/`, `models/`,
  `settings.json`, lyrics cache and related derived files.
- **Application data directory:** `history.json`, `likes.json`, `analysis/` sidecar
  mirror.
- **Audio cache** is pruned to 2 GiB; timestamps and durations accompany cached files.
- No telemetry or remote account storage exists.
- Invite and session tokens are never written to logs.

## Security boundaries

| Boundary | Exposure | Controls |
| --- | --- | --- |
| Guest listener | LAN HTTP + WebSocket | Invite exchange, revocable session cookie, per-session rate limits, self-only CSP, no host routes, proxied thumbnails, untrusted metadata |
| OpenTunnel route | HTTPS + WSS relay | Explicit host start, same guest authentication, no trust in forwarding headers, automatic teardown |
| Host/admin plane | Tauri IPC only | Not exposed by the guest server or tunnel; host overrides recorded in history |
| LAN discovery | Optional mDNS | Safe TXT metadata only; no invite URL or secrets |
| Outbound media | Master only | Guests never contact providers directly and cannot submit arbitrary URLs |
| Updates | HTTPS to GitHub Releases | Signed desktop updater with signature verification; Android SHA-256 manifest check plus system installer confirmation |

## Platform scope

Releases cover Linux amd64/arm64 (binary + AppImage), Windows x64/arm64 (raw `.exe` +
NSIS installer) and four Android ABIs (`arm64-v8a`, `armeabi-v7a`, `x86_64`, `x86`).
Apple builds are not in the current release matrix.
