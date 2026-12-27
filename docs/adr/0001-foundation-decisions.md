# ADR 0001: Foundation Architecture Decisions

- **Status**: Accepted
- **Date**: 2026-12-25
- **Scope**: MVP architecture baseline (M0 foundation)
- **Related**: [Constitution](../../.specify/memory/constitution.md) · [Architecture](../architecture.md) · [M0 gates](../m0-gates.md)

## Context

party-player is a local-first, democratic party music player. A desktop **Master** app plays
music through the speakers and serves a **guest web app** that guests reach by scanning a QR
code. Guests search, propose tracks and vote to skip only the currently playing track. The
project starts from a validated discovery phase; the decisions below are authoritative for the
MVP and are constrained by the constitution (single authority, zero-install guests, fairness,
verified media/toolchain, audio integrity, test-first, security/privacy by default).

High-risk external assumptions (media extraction, Opus decoding, downbeat analysis, tunnel
longevity, toolchain verification, mDNS behaviour, QR join usability) are tracked as M0 go/no-go
gates with documented fallbacks in [docs/m0-gates.md](../m0-gates.md).

## Decisions

### D1 — Web-first guests; no native guest app, no PWA in the MVP

**Decision**: Guests use an embedded SvelteKit static SPA served by the Master over the LAN
(HTTP + WebSocket) or remote (OpenTunnel HTTPS + WSS). Join is QR → browser → session. No
native guest application and no PWA/service worker are built in the MVP.

**Why**: Zero-install is a core product requirement; a single web codebase covers iOS Safari and
Android Chrome; no app-store distribution or native client releases.

**Consequences and trade-offs**

- Guest UX is bounded by mobile browser behaviour (background throttling, no service worker
  offline mode, limited background notifications).
- A PWA would require a secure context; plain LAN HTTP cannot provide one, so shipping a PWA
  now would be misleading. Revisit only with an HTTPS-first LAN story.
- Security work concentrates on the server: sessions, CSP, rate limits, untrusted metadata.
- QR join usability is a gated assumption (G7: 5 testers, ≥ 4 join in under 30 s; fallback: UX
  rework).

### D2 — No libp2p; embedded axum server + opt-in OpenTunnel; optional LAN mDNS

**Decision**: The Master embeds an axum 0.8.9 guest server. LAN guests use plain HTTP + WS.
Remote access uses OpenTunnel (`anomalyco/opentunnel` 0.7.0) over HTTPS + WSS, off by default,
requiring explicit Host consent, a visible indicator and automatic teardown at party end.
Optional LAN advertisement uses `_partyplayer._tcp.local.` via mdns-sd 0.23.1 with host
`party-<id>.local.`; TXT records carry only `v=1`, `id`, `name` (never secrets or tunnel URLs).
The QR code encodes the tunnel URL when remote access is active, otherwise the LAN IP; the
`.local` link is optional. No libp2p.

**Why**: Browsers speak HTTP/WebSocket natively; libp2p would add a large, unnecessary stack and
browser bridging for no MVP benefit. A single embedded server keeps the trust boundary and
deployment simple.

**Consequences and trade-offs**

- LAN traffic is plain HTTP/WS; the Host UI recommends tunnel access on untrusted Wi-Fi.
- Remote access depends on the tunnel provider; a failed tunnel (G4) falls back to an
  alternative `TunnelProvider` or LAN-only mode.
- mDNS is best-effort: conflicts, IP changes and `.local` resolution on iOS/Android (G6) may
  fail without harming the party; fallback is QR with LAN IP (or tunnel URL) only.
- Single server process; no peer discovery outside the LAN.

### D3 — Single Master authority; host controls only via Tauri IPC

**Decision**: The Master is the single source of truth for party state, fair scheduling, votes,
media resolution and playback. Guests send validated commands over the guest session and receive
state snapshots/events; they never mutate state directly. Invite tokens live in the URL fragment
and are exchanged for an `HttpOnly`, revocable session. Host/admin operations exist only behind
Tauri IPC and are never exposed on the guest listener or tunnel. The server never trusts
loopback peers, `Host` or forwarding headers. Every state transition is persisted.

**Why**: Fairness, auditability and security require one authority. Guests are untrusted
browsers on shared networks.

**Consequences and trade-offs**

- Consistency and audit are simple: one writer, one SQLite database, one audit log.
- The Master is a single point of failure; a crash recovers to a paused, consistent state from
  SQLite WAL instead of continuing blindly.
- Host UI/kiosk must run inside the Tauri shell; no remote administration in the MVP.
- Guests cannot act directly; all actions incur a Master round trip (acceptable on LAN).

### D4 — Managed, verified per-user toolchain

**Decision**: The app manages its own toolchain in a per-user directory: yt-dlp (nightly default,
stable selectable), Deno 2.9.10, FFmpeg 9.1 (via yt-dlp builds / FFmpeg-Builds) and beat-this
models. Downloads are verified against an app-signed manifest with pinned hashes, installed into
isolated versioned directories, smoke-tested, and atomically switched; the last-known-good
version is kept for rollback. Updates require no admin rights, never interrupt playback, are
frozen for the duration of a party, and carry tracked licences/notices.

**Why**: Party hosts cannot be expected to install or maintain FFmpeg, yt-dlp and models by hand;
system installs vary across Linux, Windows and macOS; upstream updates break media extraction
frequently, so controlled rollback is required.

**Consequences and trade-offs**

- Larger download size and disk footprint; update/verification/rollback logic must be built and
  tested (G5).
- Supply-chain integrity is anchored in the app-signed manifest; FFmpeg provenance gaps (macOS
  source builds, FFmpeg-Builds checksums) require the fallback of an app-owned pinned hash
  manifest or bundled artifacts.
- yt-dlp's nightly channel can break; the stable channel is selectable and provider fallbacks
  exist (D5, G1).
- Third-party licences must be surfaced in the app.

### D5 — yt-dlp primary media provider; optional Invidious off by default

**Decision**: `yt-dlp` (from the managed toolchain) is the primary provider for YouTube and
SoundCloud; local files are supported. An optional Invidious provider is off by default, works
only with a host-configured instance URL, is health-checked, falls back to yt-dlp on failure,
and never rotates over public instances. Guests cannot submit arbitrary URLs; they propose from
Master-resolved candidates.

**Why**: yt-dlp covers the required sources without accounts or cookies. Public Invidious
instances are unreliable and a privacy/abuse risk; a host-configured instance is an explicit
opt-in.

**Consequences and trade-offs**

- Media availability depends on yt-dlp and upstream site changes; no cookies/accounts means
  some tracks fail (measured by G1).
- A provider abstraction and fallback strategy are required from the start.
- Latency is hidden by caching, prefetch of the next 2 tracks and optional cache-only mode.
- Guests never talk to media sources, so egress is controlled and the CSP can stay self-only.

### D6 — Native dual-deck Rust audio and beat-this Auto-DJ without time-stretch

**Decision**: `party-audio` implements a native dual-deck engine on rodio 0.23.0, cpal 0.18.2,
symphonia 0.6.1 and biquad 0.6.0 DSP. Every start fades in (default 1.5 s) and every end/stop
fades out (2 s, minimum 150 ms safety). Loudness is a static gain from FFmpeg `ebur128`
(true-peak guarded); dynamic compression and lossy re-encoding are forbidden. `beat-this` 1.1.0
produces a `BeatGrid` (beats, downbeats, BPM, intro/outro cues, low-band energy) cached by audio
hash. Auto-DJ's Smart profile is the default, with intro cut off by default and optional.
Candidates are `FadeOutIn`, `BeatAlignedFade`, `CrossfadeBarAligned` (1 bar, 2–6 s, BPM tolerance
±4%), `BassSwapCrossfade` (low-shelf ~200 Hz −12 dB, swap at median downbeat),
`FilterSweepCrossfade` (low-pass 20 kHz → ~1 kHz on the outgoing track) and `DownbeatCut`
(300–800 ms fade ending on a downbeat). Scoring is deterministic and explainable; `FadeOutIn` is
the fallback when analysis is missing or not ready. Crossfade, bass swap and filter sweep
require BPM compatibility. No time-stretch in the MVP; no beatmatching. libmpv2 7.0.1 is the
fallback candidate if the Opus spike (G2) fails.

**Why**: A native engine gives full control over fades, DSP, loudness and transitions, is
testable offline with synthetic audio (`party-sim`), and avoids a system media dependency.
Beat-aligned transitions improve the party feel without pitch/tempo changes.

**Consequences and trade-offs**

- Opus decoding and CPU headroom are key risks (G2); a fallback backend is pre-identified.
- Downbeat accuracy and analysis CPU on target hardware are key risks (G3); fallback is
  beat-only features or no beat-aligned features.
- Without time-stretch, transitions are limited to compatible BPMs; incompatible pairs simply
  get timed or beat-aligned fades. This keeps audio quality intact and scope bounded.
- Analysis must never block playback; the Director plans with what is cached, and prefetches
  the next 2 tracks.

### D7 — SQLite WAL for party state with a bounded local cache

**Decision**: Party state, sessions, proposals, queue, votes, audit log, settings and cache
index live in SQLite in WAL mode. Audio, artwork and analysis use a bounded local cache with LRU
eviction; analysis is keyed by audio hash; cache-only mode is supported.

**Why**: Durable, crash-safe local state with one writer and easy inspection; no database server.
WAL allows readers without blocking writes and supports recovery to a consistent state.

**Consequences and trade-offs**

- Every transition is a write; schema migrations must be managed from the first persistence
  spec.
- Cache size must be bounded to protect host disks; eviction can force re-download.
- Crash recovery yields a paused state that the Host resumes explicitly.

### D8 — English default with i18n-ready strings

**Decision**: English is the default and source locale for code, UI, docs, specs, logs and
commits. All user-facing strings are externalized so additional locales can be added without
refactoring.

**Why**: Matches the constitution and keeps one source of truth for UX copy and documentation.

**Consequences and trade-offs**

- Slight overhead of message keys and locale files from day one; no runtime language switcher is
  required for the MVP beyond English.

### D9 — Full MVP scope in one release, guarded by M0 gates

**Decision**: The MVP ships as one release once every validated spec (`001-core-fair-queue`,
`002-toolchain-manager`, `003-media-resolver`, `004-playback-engine`, `005-guest-web`,
`lan-discovery`, `006-opentunnel`, `007-kiosk-display`, `008-diagnostics-simulator`,
`release-hardening`) is delivered and the real-device soak test passes. Internal vertical slices
are for integration only. Each M0 gate has a threshold and a fallback that activates before
dependent work proceeds; new MVP features require removing or deferring another.

**Why**: The product's value is the complete party loop (toolchain → media → playback/Auto-DJ →
guest web → optional remote/discovery). A partial release would not deliver a usable party.

**Consequences and trade-offs**

- Integration risk concentrates late; mitigated by the walking skeleton, generated
  protocol bindings with contract tests, `party-sim` scenarios, golden-render audio tests and
  gate-driven fallbacks.
- No public partial release until the soak test passes.
- Gate failures reduce scope (e.g. beat-only Auto-DJ, LAN-only remote) rather than block the
  release, once the fallback is recorded and accepted.

## Overall consequences

- **Positive**: zero-install guests; one authority with auditable fairness; predictable
  transitions with graceful degradation; controlled supply chain; full local operation with no
  telemetry; browser and Rust crates testable without hardware.
- **Negative / accepted costs**: single point of failure on the Master; plain HTTP on LAN;
  dependence on yt-dlp and tunnel provider reliability; added toolchain footprint; no
  time-stretch limits mixing; all-or-nothing MVP release increases integration effort.
- **Review triggers**: failed M0 gate activating a fallback, any change to transport/trust
  boundaries, adding a native/PWA guest client, changing the audio backend, or relaxing
  fairness/security invariants requires a new or superseding ADR.

## References

- [Constitution v1.0.0](../../.specify/memory/constitution.md)
- [Architecture](../architecture.md)
- [M0 gates](../m0-gates.md)
- [M0 spec](../../specs/000-foundation/spec.md) and [plan](../../specs/000-foundation/plan.md)
