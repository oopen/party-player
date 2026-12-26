# party-player Architecture

**Status**: MVP target architecture (M0 baseline) · **Date**: 2026-12-25 · **Branch**: `feature/000-foundation`

References: [Constitution](../.specify/memory/constitution.md) · [ADR 0001](adr/0001-foundation-decisions.md) · [M0 gates](m0-gates.md) · [M0 plan](../specs/000-foundation/plan.md)

M0 establishes the engineering foundation: constitution, Spec Kit workflow, git-flow, workspace
plumbing, the pure `party-core` walking skeleton and tracked go/no-go gates. The components and
flows below describe the full MVP; each is delivered by its own spec (see [Spec map](#9-spec-map)).
The MVP is released as one block; internal vertical slices exist only for integration.

## 1. Goals and non-goals

**Goals**

- **Zero-install, English-first guest experience**: guests scan a QR code, open the embedded web
  app, search and propose tracks without installing anything or creating an account. User-facing
  strings are externalized (i18n-ready, `en` as source locale).
- **Local-first, single authority**: the Master desktop app is the only source of truth and the
  only component that plays audio, resolves media or mutates party state. The party works on the
  LAN without any cloud service; remote access is opt-in.
- **Fairness by construction**: deterministic fair-turn queue, current-track-only skip votes with
  strict-majority-of-active threshold, and an audit trail for outcomes and host overrides.
- **Audio integrity**: best available quality (no lossy re-encoding), always-faded start/stop,
  static loudness gain only, deterministic and explainable Auto-DJ, timed-fade fallback whenever
  analysis is missing or not ready.
- **Verified, self-managed toolchain**: per-user managed yt-dlp, Deno, FFmpeg and rhythm models
  with app-signed manifest, pinned hashes, smoke tests, atomic activation and rollback.
- **Privacy and security by default**: no telemetry, redacted logs, self-only CSP, no guest-supplied
  URLs, explicit Host consent for remote exposure.

**Non-goals (MVP)**

- No libp2p or any P2P/DHT transport; no guest-to-guest networking.
- No native guest app and no PWA/service worker (web-first guests only).
- No time-stretch/beatmatching, no dynamic range compression, no lossy re-encoding.
- No guest accounts or arbitrary guest-submitted URLs; no public Invidious instance rotation.
- No cloud backend, telemetry, multi-Master clustering or distributed state.
- No beat-aligned transitions when `BeatGrid` analysis is missing or fails confidence gates.

## 2. System context

party-player is a monorepo: a Master desktop app (Tauri shell, Svelte/SvelteKit UI, embedded Rust
backend) and a Rust workspace providing domain, media, audio, toolchain, server, protocol and
simulation crates. Guests use mobile browsers. The Master drives the speakers directly.

```mermaid
flowchart LR
    subgraph GUESTS["Guest devices - zero install"]
        GSPA["Guest SPA<br/>SvelteKit 3 static build<br/>iOS Safari / Android Chrome"]
    end

    subgraph MASTER["Master desktop app - Tauri 2.13.1"]
        HOSTUI["Host UI<br/>Svelte 5 + SvelteKit 3 SPA"]
        KIOSK["Kiosk display<br/>spec 007"]
        IPC{{"Tauri IPC<br/>host/admin only"}}
        NODE["party-node<br/>composition root, recovery, preflight, keep-awake, standby"]
        CORE["party-core<br/>fair-turn scheduler, skip votes, lobby, Auto-DJ Director"]
        MEDIA["party-media<br/>providers, cache, loudness, BeatGrid"]
        AUDIO["party-audio<br/>dual-deck, fades, DSP, output devices"]
        TC["party-toolchain<br/>verified installs, smoke tests, rollback"]
        SERVER["party-server<br/>axum guest listener, sessions, CSP, rate limits, artwork proxy, mDNS"]
        DB[("SQLite WAL")]
        CACHE[("Bounded cache<br/>audio, artwork, analysis")]
        HOSTUI --> IPC
        KIOSK --> IPC
        IPC --> NODE
        NODE --> CORE
        NODE --> MEDIA
        NODE --> AUDIO
        NODE --> TC
        NODE --> SERVER
        NODE --> DB
        MEDIA --> CACHE
        AUDIO --> CACHE
        SERVER --> CACHE
    end

    SPEAKERS["Speakers / audio output"]
    SOURCES(("Media sources<br/>YouTube, SoundCloud, optional Invidious, local files"))
    ARTIFACTS(("Toolchain artifact hosts<br/>yt-dlp, Deno, FFmpeg, models"))
    TUNNEL["OpenTunnel relay<br/>HTTPS + WSS, opt-in"]
    LAN["LAN discovery<br/>_partyplayer._tcp.local. optional"]

    GSPA -->|"LAN: HTTP + WebSocket"| SERVER
    GSPA -.->|"Remote: HTTPS + WSS"| TUNNEL
    TUNNEL -.-> SERVER
    HOSTUI -.->|"QR: tunnel URL if active, else LAN IP"| GSPA
    SERVER -.-> LAN
    MEDIA -->|"yt-dlp, optional Invidious, local files"| SOURCES
    TC -->|"verified downloads"| ARTIFACTS
    AUDIO -->|"audio out"| SPEAKERS
```

Context elements:

- **Master**: Tauri 2.13.1 desktop app for Linux, Windows and macOS. Host UI and kiosk display
  talk to the backend only through Tauri IPC. The Master owns party state, resolves media, plays
  audio and serves the guest web app.
- **Guests**: mobile browsers (iOS Safari and Android Chrome are the target clients) loading the
  embedded static SPA from `party-server`; no install, no native app, no PWA.
- **LAN**: plain HTTP + WebSocket to the Master's LAN address. Optional mDNS advertisement
  `_partyplayer._tcp.local.` (host `party-<id>.local.`). Plain HTTP/WS is acceptable on a trusted
  LAN; the Host UI recommends remote tunnel access on untrusted Wi-Fi.
- **Remote**: opt-in OpenTunnel relay (`anomalyco/opentunnel` 0.7.0) providing HTTPS + WSS,
  enabled only with explicit Host consent, shown by a visible indicator and torn down
  automatically at party end.
- **External services**: media sources reached only by the Master through `yt-dlp` (or a
  host-configured optional Invidious instance) and toolchain artifact hosts. There is no
  party-player cloud backend.

## 3. Component responsibilities

### Applications and shared packages

| Component | Responsibility |
|---|---|
| `apps/master` | Tauri 2.13.1 desktop shell. Host UI (Svelte 5 + SvelteKit 3 static SPA, Vite 8.4.6, Tailwind CSS 4.3.5, shadcn-svelte 1.8.2, Bits UI 2.24.3); the party-screen window opens the embedded server's unified `/screen` page. All host/admin actions are sent over Tauri IPC. |
| `packages/ui` | Shared Svelte components (shadcn-svelte / Bits UI / Tailwind v4), mobile-first and accessible; English default with externalized, i18n-ready strings. |
| `packages/protocol` | Generated TypeScript contracts and guest client derived from the `party-protocol` JSON schema; covered by contract tests. |

### Rust workspace crates

| Crate | Responsibility |
|---|---|
| `party-core` | Pure, I/O-free domain types and rules: ids, participants, proposals, `FairTurnScheduler`, `SkipMotion`/`SkipVote`, lobby/moderation rules, Auto-DJ Director (deterministic transition scoring), audit entries, and SQLite WAL persistence models. |
| `party-node` | Composition root: wires all crates, owns party lifecycle, persists every state transition, performs crash recovery to a paused consistent state, preflight checks, keep-awake during parties, orderly standby, and handles host commands from Tauri IPC. |
| `party-toolchain` | Managed toolchain in a per-user directory: yt-dlp (nightly default, stable selectable), Deno 2.9.10, FFmpeg 9.1 (via yt-dlp builds / FFmpeg-Builds), beat-this models. Verified downloads against an app-signed manifest with pinned hashes, isolated versioned directories, smoke tests, atomic switch, rollback, updates frozen during a party, third-party licence notices. |
| `party-media` | Media providers: **innertube-rs 0.15.0 (pinned)** as shared in-process YouTube provider (search + audio stream resolution, desktop + Android); desktop managed yt-dlp optional fallback; SoundCloud via official API (target) or desktop yt-dlp; optional Invidious off by default (host-configured instance URL, health check, fallback, no public instance rotation); local files. Bounded LRU cache, prefetch of the next 2 tracks, cache-only mode. Loudness via FFmpeg `ebur128` (desktop) / shared Rust path on Android to a static gain. Rhythm analysis via beat-this 1.1.0: `BeatGrid` (beats, downbeats, BPM, intro/outro cues, low-band energy) cached by audio hash. See `docs/research/innertube-rs-spike.md`. |
| `party-audio` | Dual-deck playback on rodio 0.23.0, cpal 0.18.2, symphonia 0.6.1 and biquad 0.6.0 DSP. Always-faded starts/stops, static loudness gain, bar-aligned transitions, Auto-DJ execution, output hot-plug. No time-stretch in the MVP. libmpv2 7.0.1 is the fallback candidate if the Opus spike (G2) fails. |
| `party-protocol` | Versioned JSON wire schema and generated TypeScript bindings. |
| `party-server` | Embedded axum 0.8.9 guest server: serves the embedded guest SPA, session handling, self-only CSP, rate limits, artwork proxy/cache, WebSocket events, optional mDNS advertisement via mdns-sd 0.23.1. Exposes no host/admin operations. |
| `party-sim` | Deterministic party simulator and synthetic audio tests (golden-render audio/DSP checks, scenario runs) usable without audio hardware, network or UI. |

## 4. Data flows

### 4.1 Guest join

1. The Host starts a party from the Host UI (Tauri IPC → `party-node`). Party state is persisted
   in SQLite. `party-server` starts the guest listener on the LAN and, if enabled, advertises
   `_partyplayer._tcp.local.` via mDNS.
2. If remote access is chosen, the Host explicitly consents and `party-node` starts OpenTunnel
   (HTTPS + WSS); the Host UI shows a visible indicator while remote access is active.
3. The Master renders a QR code whose primary URL is the tunnel URL when remote access is
   active, otherwise the LAN IP URL. A `.local` link (`party-<id>.local.`) is optional.
4. The invite token travels in the URL fragment (`#…`), so it is not sent in the HTTP request
   line or `Referer` and is never logged. The guest SPA reads the fragment and exchanges the
   token at the Master's session endpoint (rate limited). The server validates the invite and
   sets an `HttpOnly`, revocable session cookie; the token is removed from the URL.
5. The guest opens a WebSocket with that session. `party-server` authenticates the session and
   `party-node` sends a versioned state snapshot (`party-protocol`) followed by events. Presence
   is tracked by the Master; the resulting active-participant set feeds skip-vote thresholds.

### 4.2 Search and propose

1. A guest sends a search command over WebSocket. `party-server` validates session, schema and
   rate limits; `party-node` forwards the query to `party-media`.
2. `party-media` searches through the managed `yt-dlp` provider (YouTube, SoundCloud). The
   optional Invidious provider is used only when the Host configured an instance and its health
   check passes; otherwise (or on failure) it falls back to yt-dlp. Guests never contact media
   sources directly and cannot submit arbitrary URLs.
3. Results return to the guest as metadata plus artwork URLs served by the Master's artwork
   proxy/cache (so the guest CSP stays self-only). Metadata is treated as untrusted input.
4. A guest proposes a candidate track. `party-core` validates lobby rules (bounded pending
   proposals per participant, party state), records the proposal and audit entry, and assigns it
   to the participant's next fair turn. Host moderation (approve, reject, remove, kick) happens
   only via Tauri IPC and is audited.
5. `party-core`'s `FairTurnScheduler` derives the queue: at most one turn per participant per
   round, rotating start position each round, participants without pending proposals skipped
   without blocking, submission order preserved per participant, no starvation.

### 4.3 Playback and Auto-DJ

1. When a turn reaches the top of the queue, `party-media` resolves it: check cache, resolve
   via provider or local file, fetch audio into the cache if needed, and prefetch the next 2
   candidates. In cache-only mode only cached audio is played.
2. Loudness is measured with FFmpeg `ebur128` and stored as a static gain (true-peak guarded).
   `beat-this` 1.1.0 computes the `BeatGrid` (beats, downbeats, BPM, intro/outro cues, low-band
   energy), cached by audio hash. Analysis never blocks playback.
3. `party-audio` plays through two decks (rodio/cpal/symphonia, biquad DSP). Every start fades
   in (default 1.5 s) and every end or stop fades out (default 2 s, minimum 150 ms safety fade).
   Loudness is applied as static gain only; there is no dynamic compression and no lossy
   re-encoding.
4. The Auto-DJ Director (`party-core`) uses the Smart profile by default. Intro cut is off by
   default and optional. Candidate transitions:
   - `FadeOutIn`: timed fade-out then fade-in; always available, used as fallback.
   - `BeatAlignedFade`: fade started on a beat.
   - `CrossfadeBarAligned`: 1-bar crossfade lasting 2–6 s, requires BPM tolerance ±4%.
   - `BassSwapCrossfade`: low-shelf (~200 Hz, −12 dB) bass swap at the median downbeat.
   - `FilterSweepCrossfade`: low-pass sweep 20 kHz → ~1 kHz on the outgoing track.
   - `DownbeatCut`: 300–800 ms fade ending on a downbeat.
5. Scoring is deterministic and explainable (each decision lists the chosen candidate and the
   reasons). Crossfade, bass swap and filter sweep require BPM compatibility (±4%). If analysis
   is missing, stale or low-confidence, or not ready in time, the Director falls back to
   `FadeOutIn` timed fades. Time-stretch is not used.
6. Skip votes apply only to the currently playing track instance. A motion opens only after the
   grace window (30 s or 20% of the track), is limited to one motion per track, and passes on a
   strict majority of active participants (`yes > active / 2`). A rejected motion enters a
   cooldown before any new skip motion can be opened. A motion expires when the track ends or a
   transition starts. A passed motion fades out the track and advances the queue. Vote outcomes
   and host overrides (skip, pause, kick) are recorded in the immutable audit log; host
   overrides are visibly attributed.
7. `party-audio` handles output device hot-plug. `party-node` keeps the machine awake during a
   party (preflight + keep-awake). After a crash, recovery restores persisted state in a paused,
   consistent state.

### 4.4 Remote tunnel

1. Remote access is off by default. The Host enables it from the Host UI (Tauri IPC) and gives
   explicit consent. `party-node` asks the OpenTunnel provider (`anomalyco/opentunnel` 0.7.0)
   for an HTTPS + WSS endpoint and shows a visible indicator in the Host UI.
2. The QR code switches to the tunnel URL while remote access is active. Remote guests receive
   the same guest SPA and session flow as LAN guests; the guest listener exposes no admin
   operations on either path.
3. Tunnel traffic is treated as untrusted: the server never trusts loopback peers, `Host`, or
   forwarding headers (`Forwarded`, `X-Forwarded-*`). Authentication relies solely on the invite
   exchange and session. The tunnel URL carries no secrets in mDNS TXT records.
4. At party end or on Host revocation, the tunnel is torn down automatically and the public
   endpoint stops serving. If the tunnel fails (G4), remote guests lose access while the LAN
   party continues; the documented fallback is an alternative `TunnelProvider` or LAN-only mode.

### 4.5 Toolchain update

1. `party-node` triggers toolchain checks outside active parties only; updates are frozen for
   the duration of a party and never interrupt playback.
2. `party-toolchain` downloads each component (yt-dlp nightly default or stable, Deno 2.9.10,
   FFmpeg 9.1 from yt-dlp builds / FFmpeg-Builds, beat-this 1.1.0 models) without admin rights
   into an isolated versioned directory.
3. Every download is verified against the app-signed manifest with pinned hashes; mismatches
   are rejected. The new version must pass its smoke test before activation.
4. Activation is an atomic switch of the active version pointer. The last-known-good version is
   retained for rollback (automatic if smoke test or startup validation fails, manual from the
   Host UI). Third-party licences and notices are tracked and surfaced in the app.

## 5. Data storage

### SQLite (WAL mode)

`party-node` persists every state transition in SQLite with write-ahead logging so a crash can
be recovered in a paused, consistent state. Models live in `party-core`. Persisted data:

- Party configuration and lifecycle state, settings, toolchain active/last-known-good state.
- Participants (party-scoped) and revocable sessions; presence/active status.
- Proposals, rounds, turns and the derived queue; current playback and track instances.
- Skip motions and votes with lifecycle timestamps, cooldown state.
- Immutable audit log: host overrides, vote outcomes, motion lifecycle, moderation actions.
- Cache index (audio, artwork, analysis keyed by audio hash) for LRU eviction.

Invite tokens and session tokens are never written to logs; sessions are revocable per
participant/session.

### Local cache

A bounded local cache holds audio, proxied artwork and analysis results. Audio and artwork
eviction is LRU within a configured size budget; `BeatGrid` and loudness results are keyed by
audio hash. The next 2 tracks are prefetched. Cache-only mode restricts playback to cached audio.

### Runtime data layout

Per-user application data directory resolved through OS/Tauri conventions (illustrative Linux
path `~/.local/share/party-player/`; exact names finalized by 002-toolchain-manager and
008-diagnostics-simulator):

```text
<app-data-dir>/
├── db/party.sqlite3                  # SQLite WAL: party state, audit, settings
├── cache/
│   ├── audio/                        # LRU-bounded audio cache
│   ├── artwork/                      # proxied/cached artwork
│   └── analysis/                     # loudness + BeatGrid keyed by audio hash
├── toolchain/
│   ├── manifest.json                 # app-signed manifest, pinned hashes
│   ├── current -> versions/<component>/<version>   # atomic active pointer
│   └── versions/<component>/<version>/             # isolated, smoke-tested installs
├── logs/                             # structured local logs, redacted, rotated
└── diagnostics/                      # Party Doctor exports (redacted, on demand)
```

## 6. Network and security boundaries

| Boundary | Exposure | Controls |
|---|---|---|
| Guest listener (LAN) | HTTP + WS on the LAN address | Invite token in URL fragment exchanged for `HttpOnly`, revocable session; rate limits per participant/session; self-only CSP; external artwork proxied/cached; metadata untrusted; no arbitrary guest URLs; no host/admin routes. LAN is plain HTTP/WS — tunnel recommended on untrusted Wi-Fi. |
| Remote listener (OpenTunnel) | HTTPS + WSS through an opt-in relay | Explicit Host consent, visible indicator, automatic teardown at party end/revocation; same guest authentication; never trusts loopback, `Host` or forwarding headers; no host/admin routes. |
| Host/admin plane | Tauri IPC only (Host UI, kiosk) | Never exposed on the guest listener or tunnel. Host overrides are audited and attributed. |
| LAN discovery (mDNS) | Optional `_partyplayer._tcp.local.`, host `party-<id>.local.` | TXT records contain only `v=1`, `id`, `name`; no secrets, no tunnel URL. QR primary URL is the tunnel URL when active, otherwise the LAN IP; `.local` link is optional. |
| Outbound media/toolchain | Master-initiated only | yt-dlp primary; optional Invidious only for a host-configured instance (off by default, health checked, fallback to yt-dlp, no public rotation); guests never reach media sources or toolchain hosts. |
| Data and privacy | Local only | No telemetry; structured logs redact invite tokens, session tokens, signed media URLs and personal data; redacted diagnostics export. |

Security invariants:

- Guests send validated commands and receive snapshots/events; they never resolve media,
  download audio or mutate state directly.
- The Master never derives identity or privilege from network origin, loopback, `Host` header or
  forwarding headers, including for tunnel traffic.
- Every start and stop is faded (minimum 150 ms safety fade on errors and stops).

## 7. Failure and fallback modes

| Failure | Runtime behaviour | Documented fallback |
|---|---|---|
| Media extraction fails (yt-dlp) | Track cannot be resolved; error surfaced to proposer/Host, audited; party continues with the next candidate. | Provider fallback strategy from G1 (e.g. yt-dlp stable channel/retry, optional Invidious if configured); never blocks the queue. |
| Optional Invidious unhealthy | Health check fails; provider is skipped. | Use yt-dlp; no public instance rotation. |
| Audio decoding fails or CPU budget exceeded (incl. Opus) | Playback engine fault; safety fade (min 150 ms). | libmpv2 7.0.1 backend if Opus spike (G2) fails. |
| Analysis missing, low-confidence, failed or slow | Auto-DJ ignores beat-dependent candidates; playback is never blocked. | `FadeOutIn` timed fades; if G3 fails, beat-only candidates or no beat-aligned features. |
| BPM incompatible (> ±4%) | BPM-dependent candidates are not eligible; no time-stretch. | Remaining beat-aligned or `FadeOutIn` candidates. |
| OpenTunnel outage or teardown | Remote guests disconnect/reconnect; LAN guests unaffected; Host UI shows status. | Alternative `TunnelProvider` or LAN-only mode (G4); QR reverts to LAN IP. |
| mDNS conflict, IP change or `.local` not resolvable | Advertisement re-registers with a fresh id or is hidden; party unaffected. | QR LAN IP (or tunnel URL) only; `.local` link optional (G6). |
| Toolchain download/verification/smoke test fails | Artifact rejected; active version untouched; update frozen during parties. | Atomic rollback to last-known-good; app-owned pinned hash manifest / bundled artifacts for FFmpeg checksum gaps (G5). |
| Crash or power loss | No auto-blast on restart. | SQLite WAL recovery to paused, consistent state; Host explicitly resumes. |
| Output device lost / hot-plug | `party-audio` handles device change without hard cuts. | Safety fade (min 150 ms); keep party state, retry output. |
| Cache full or offline | LRU eviction; cache-only mode plays cached audio only. | Uncached tracks fail with a clear notice; queue/Auto-DJ continues. |
| Guest abuse or rate limit hit | Command rejected / session rate limited or revoked. | Host can kick via Tauri IPC (audited). |

## 8. Tech stack (snapshot)

Verified versions as of **2026-12-25**. Re-verify against official sources and pin (lockfiles,
`rust-toolchain.toml`, toolchain manifest) at the start of each implementation spec, per
Constitution Principle VIII.

| Area | Component | Version | Notes |
|---|---|---|---|
| Tooling | Rust / Cargo workspace | 1.100.1 | Edition 2024 where supported by the pinned toolchain |
| Tooling | Tokio | 1.55.0 | Async runtime |
| Tooling | Node / pnpm | 26.15.1 / 12.30.1 | JavaScript workspace |
| Tooling | Spec Kit | 1.5.1 | `opencode` integration |
| Master shell | Tauri | 2.13.1 | Desktop shell (Linux, Windows, macOS); thin shell, host commands over IPC |
| Master UI | Svelte / SvelteKit | 5.63.0 / 3.7.0 | Static SPA via `adapter-static` |
| Master UI | Vite | 8.4.6 | Build tool |
| Master UI | Tailwind CSS | 4.3.5 | Styling |
| Master UI | shadcn-svelte / Bits UI | 1.8.2 / 2.24.3 | Accessible components and primitives |
| Guest transport | axum | 0.8.9 | Embedded guest server (HTTP + WebSocket) |
| Remote transport | anomalyco/opentunnel | 0.7.0 | Opt-in HTTPS + WSS relay |
| LAN discovery | mdns-sd | 0.23.1 | Optional `_partyplayer._tcp.local.` advertisement |
| Audio | rodio / cpal | 0.23.0 / 0.18.2 | Dual-deck playback and output devices |
| Audio | symphonia | 0.6.1 | Decoding (Opus, AAC, FLAC, …) |
| Audio | biquad | 0.6.0 | DSP filters (low-shelf, low-pass) |
| Audio fallback | libmpv2 | 7.0.1 | Fallback candidate if the Opus spike (G2) fails |
| Analysis | beat-this | 1.1.0 | BeatGrid: beats, downbeats, BPM, intro/outro cues, low-band energy; models managed by toolchain |
| Media toolchain | yt-dlp | nightly (default), stable (selectable) | Primary provider for YouTube and SoundCloud |
| Media toolchain | Deno | 2.9.10 | Managed component of the toolchain |
| Media toolchain | FFmpeg | 9.1 | Via yt-dlp builds / FFmpeg-Builds; `ebur128` loudness |
| Storage | SQLite (WAL mode) | pinned with persistence work | Crate/version pinned when persistence lands in 001-core-fair-queue |
| Wire contract | party-protocol | schema v1 (versioned JSON) | JSON schema + generated TypeScript; contract tests |

## 9. Spec map

| Spec | Scope |
|---|---|
| `000-foundation` (M0) | Governance, workspace, `party-core` walking skeleton, architecture/ADR/M0 gates |
| `001-core-fair-queue` | Fair-turn scheduler, skip motions/votes, lobby/moderation, audit, SQLite WAL persistence models |
| `002-toolchain-manager` | Managed toolchain: manifest, verification, versioned installs, smoke tests, atomic switch, rollback, update freeze, licences |
| `003-media-resolver` | Search/resolve providers (yt-dlp, optional Invidious, local files), cache, prefetch, cache-only mode, loudness, BeatGrid analysis |
| `004-playback-engine` | Dual-deck audio engine, fades, loudness gain, DSP effects, bar-aligned cuts, Auto-DJ execution, hot-plug |
| `005-guest-web` | Embedded guest SPA, QR join, session exchange, search/propose/vote UI, accessibility, i18n-ready strings |
| `lan-discovery` | Optional mDNS advertisement, host naming, TXT rules, conflict handling, `.local` optional link |
| `006-opentunnel` | Opt-in OpenTunnel provider, Host consent, visible indicator, reconnect, automatic teardown |
| `007-kiosk-display` | Kiosk display for party state, QR and now-playing on a second screen |
| `008-diagnostics-simulator` | Party Doctor diagnostics, redacted export, deterministic `party-sim` scenarios, synthetic audio tests |
| `release-hardening` | Security review, packaging, real-device soak test, release checklist |

M0 go/no-go gates and their fallbacks are tracked in [docs/m0-gates.md](m0-gates.md). A failed gate
activates its documented fallback before dependent work proceeds. Architectural decisions are
recorded in [ADR 0001](adr/0001-foundation-decisions.md).

## 10. Current implementation notes (`003-ux-stability`)

- **Master layout**: four workspaces (Search, Share, Room, Settings); Search is home. Search
  results occupy the center column while a sticky-bottom Now Playing dock stays pinned at the
  bottom: it uses the track thumbnail as a dark-overlaid CSS background (no blur), a full-height
  ~112 px artwork thumbnail, the same large waveform as the expanded view, times, transport,
  **Skip** only (Master vote buttons removed), volume popover and expand button. Expand opens an
  accessible modal with large artwork, large waveform, transport, Skip and volume. The right
  column has full-height **Up next / History** tabs, both scroll independently: Up next includes
  queue duration/fairness and a host moderation remove button per queued track; History records
  every started playback in memory newest-first (capped at 50) with a Replay button that
  re-submits the title (truncated to 120 chars) and reuses cached audio when available. The left
  sidebar holds navigation plus a sticky-bottom Invite card with a large borderless QR code (no
  displayed URL), Share/Copy link and LAN/Tunnel toggle. The default fair queue has no pending
  cap per participant; every addition is accepted and immediately re-ranks pending proposals.
  Below `1024px` the console switches to a phone-first single-column layout: the top bar wraps
  the search input onto its own full-width row, a bottom workspace bar replaces the desktop
  sidebar, Up next / History become a slide-over triggered by the header queue badge (with
  backdrop, Escape and inert background), the Invite card is embedded in Share, and Now Playing
  keeps its full-height artwork with responsive spacing. The Tauri window minimum is 360×480;
  safe-area insets and `viewport-fit=cover` are applied for mobile shells, and the layout has no
  horizontal overflow at 320px.
- **Sliding rounds, ordering & history**: `FairTurnScheduler` assigns each proposal to the
  earliest round `>= active_round` where the participant is absent (one title per participant per
  round, unlimited pending). Newcomers enter the active round before future rounds; host removal
  frees the round slot. `party-core::ordering` computes transition costs from BPM/style/energy/cut
  features and orders each round with an anchored nearest-neighbor + 2-opt path, chaining the first
  title of a round to the last title of the previous round and cascading when that last title
  changes. `PendingProposalView` exposes `round`, BPM, style tags and confidence. `PartyService`
  keeps lifetime `played_count` as statistics only (no ranking influence), and
  `remove_pending_proposal` audits `ProposalRemoved`. `PartySnapshot.history`
  (`PlaybackHistoryEntry`) records started tracks newest-first; replay re-adds through
  `host_add_track` and reuses cached audio/analysis.
- **Local analysis & Auto-DJ**: `crates/party-analysis` integrates Beat This! ONNX (small model via
  pure-Rust `rten`) for beats/downbeats/tempo/confidence and PANNs MobileNetV2 AudioSet ONNX for
  style probabilities/tags, with pure-Rust DSP fallback (energy/brightness/bass/onset BPM),
  SHA-256-verified model downloads and `.analysis.v1` JSON sidecars validated by file size and
  version. A keyless ReccoBeats client (enabled by default, cached, circuit-broken, no audio upload)
  enriches missing metadata. The Tauri analysis worker prioritizes current playback then pending
  rounds, publishes feature updates through `PartyService::set_track_features` (triggering
  anchored re-sorts), and feeds `AutoDjDirector`. Settings persist `Auto-DJ` mode
  (`Off`/`Smooth`/`Smart`, Smart default) and ReccoBeats toggle. Smart mode plans intro/outro cuts
  up to `min(60 s, 40 % duration)` on trusted downbeats, applies intro cut on complete files and
  early outro completion with fade fallback when analysis or the next file is not ready.
- **Seek concurrency**: `AudioPlayer` keeps a monotonic generation token. `seek` snapshots the
  active single-track metadata under a short lock, opens/seeks/prebuffers outside the lock, then
  commits only if the token and active generation still match. Streaming sources are non-seekable
  (`PlaybackStatus.seekable = false`) until `relink_stream_path` swaps in the completed cache
  file; transitions are non-seekable. `status()`, pause, stop and volume stay responsive while a
  slow seek is preparing, and stale seeks cannot revive stopped playback.
- **Waveform pipeline**: `party_audio::analyze_waveform_with_duration` returns normalized peaks
  plus a duration measured from decoded frames. The vendored `opus-decoder` 0.1.1 copy in
  `vendor/opus-decoder` patches an upstream debug-build shift overflow (`mask |= 1 << i` on a
  `u8`) that panicked on long live Opus sessions (including the No Logo Live Session). The
  Master stores waveform state
  (`loading`/`ready`/`unavailable`, duration, error) and caches `.waveform.v3` JSON sidecars
  containing `{version, file_size, duration_secs, peaks}`, rejecting invalid/empty/mismatched
  entries before recomputing. Completion updates the audio duration fallback, emits
  `party://waveform` (and a refreshed `party://playback`) and publishes peaks + duration to the
  guest/TV playback view. UI components show a discrete placeholder while loading, never a fake
  single bar, and a single seekable linear fallback when peaks are unavailable.
- **Guest join identity**: the server sends a direct `joined` acknowledgement
  (`participant`, `display_name`, `pending`, `role`) before broadcasting the snapshot and handles
  duplicate joins idempotently. The client queues outgoing messages until the WebSocket is OPEN,
  replays them on open, recovers identity through `/api/me` on timeout/reconnect, and never
  matches display names in snapshots. Both embedded scripts are validated by `node --check` in the
  server integration tests to prevent unescaped-string regressions from breaking the pages.
- **Proposal titles**: search results can exceed the 120-character server limit (long
  SoundCloud/YouTube titles). Both the Master and guest clients strip control characters and
  truncate to 119 Unicode scalar values plus an ellipsis before submitting; the server keeps
  its strict `1..=120` validation.
- **Thumbnail embedding & cache**: global responses keep
  `Cross-Origin-Resource-Policy: same-origin` except `/api/thumbnail/{provider}/{source_id}` which
  returns `cross-origin`, allowing the Tauri WebView (`tauri://localhost`) to display loopback
  thumbnails; successful thumbnails also return `Cache-Control: public, max-age=86400`.
  `TrackThumb` and `NowPlayingBackdrop` key load state by `src` without effect-reset races;
  guest/screen images stay in layout (opacity transition) so lazy loading actually fetches them.
- **Unified WebSocket-first party UI**: the authenticated `/ws` channel is the primary realtime
  transport for guests and the party screen. The server sends initial `snapshot`, `playback`,
  `presence` and `invite` messages, then broadcasts snapshots on party mutations, playback
  updates from the Master, presence changes (with a 60-second disconnected grace period before
  stale guests disappear) and invite updates (LAN + optional OpenTunnel QR). Clients only use
  REST for session bootstrap, search/suggest and a fallback poll while the WebSocket is closed.
  The Master's party-screen window opens the embedded server's loopback `/screen#token` URL; the
  duplicate Svelte `/kiosk` route was removed. `/screen` mirrors the Master kiosk presentation
  with a large QR, LAN/Tunnel selector, Copy/Share without displaying the URL, round separators,
  BPM/style badges and fixed thumbnails. Thumbnail responses carry
  `Cross-Origin-Resource-Policy: cross-origin` plus immutable browser caching; guest/screen
  images fade in over fallbacks instead of starting `hidden` while lazy-loading. Ping was
  removed entirely (UI, command and WebSocket message).
- **Local analysis decoding & resilience**: `party-analysis` decodes each audio file once,
  using `party-audio`'s pure-Rust streaming Opus decoder for WebM/Ogg (YouTube) and Symphonia
  for MP3/AAC/M4A (SoundCloud), resampling to 32 kHz/22.05 kHz with bounded buffers before DSP,
  PANNs and Beat This! ONNX. The analysis worker recovers poisoned mutexes and converts panics
  into per-track errors so a malformed track cannot freeze the app or block playback. Models are
  warmed at startup in the background; cached audio is analyzed locally as soon as it lands,
  ahead of ReccoBeats metadata lookups.
- **Anticipatory preparation & real Auto-DJ**: the prefetch loop no longer depends on playback
  playing/paused; it prioritizes current startup, then downloads pending tracks in queue order
  (moving to the next uncached pending track once one completes). Smart/Smooth Auto-DJ plans are
  computed as soon as the current and next tracks are cached and analyzed, then attached to the
  playing single track via `AudioPlayer::start_tail_transition` (dynamic automation hook on the
  live outgoing source + paused incoming deck). Tracker-based scheduling starts the incoming track
  at `incoming_play_at_secs`, applies intro cues/fades/effects, stops outgoing at
  `outgoing_end_secs`, and promotes the incoming deck to normal single playback so every following
  transition chains without restarting audio. Queue changes cancel unstarted transitions; missing
  readiness falls back to plain fades; `TrackInsightDto` over `party://insights` exposes cache,
  analysis, BPM/style and transition plan details to Master badges.
- **Guest/screen polish**: reconnect/offline banner, safe-area padding, remembered nickname,
  swipe-down/tap sheet dismissal and optional haptics; party-screen fullscreen controls with
  auto-hidden cursor. The TV page remains read-only public-style access via invite session.
  Chromecast/DLNA/native casting stay out of scope; Android SDK/NDK build remains blocked by the
  host environment.
