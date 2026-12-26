# party-player

A local-first, democratic party music player. A **Master** desktop app (Tauri + Svelte)
plays music through the speakers and serves a lightweight **guest web app** and a read-only
TV page over the local network and an automatic OpenTunnel route. Guests join by scanning a
QR code, search YouTube or SoundCloud, propose tracks, and vote to skip only the currently
playing track. The Master exposes Linux media controls (MPRIS2) and shares cover art, queue
and presence across desktop, kiosk, TV and guest clients.

> Status: **Linux arm64 Master app builds and runs (Tauri 2 + SvelteKit 3).**
> On launch the app starts everything automatically: embedded guest web server, QR invite,
> mDNS advertisement, OpenTunnel remote access and the playback controller. The queue drives
> itself: a guest proposal starts the first turn, track end/skip advances to the next turn or
> round, and failed tracks are skipped without blocking the party.
>
> - **YouTube:** search with thumbnails, suggestions and pagination, stream resolution and audio
>   download/playback via `innertube-rs` and its session HTTP client (no yt-dlp, no Deno, no
>   external binary). On HTTP 403 downloads refresh the URL with backoff, try the legacy
>   range-query request style, then fall back across alternate InnerTube clients (VISIONOS,
>   ANDROID_VR, iOS) and audio formats. Opus/WebM is decoded in pure Rust; AAC/M4A is the
>   fallback.
> - **SoundCloud:** default zero-auth provider backed by
>   [`rsoundcloud`](https://github.com/barthofu/rsoundcloud) (search + HLS fMP4/AAC or MP3
>   downloads with segment progress, cooperative cancellation and cleanup); the official
>   OAuth 2.1 + PKCE provider remains available for hosts with approved developer credentials.
> - **Dynamic fair queue:** guests (and the Host as a normal participant with moderation
>   powers) are ranked by completed tracks played, then least-recently played; only normal
>   track completion increments the played count (skips and failures do not). The queue
>   re-ranks on every add/remove/completion.
> - **Prefetch & progressive playback:** the next ranked track is prefetched while the current
>   one plays, and playback can start from a growing download file before the download
>   completes when the container supports streaming (Opus/WebM, fragmented MP4/AAC, MP3),
>   with automatic fallback to the complete-file path. Orphaned `.part` files are cleaned on
>   startup and the audio cache is pruned to 2 GiB.
> - **Audio reliability:** one persistent `MixerDeviceSink`, producer-thread buffered PCM
>   decoding with prebuffering, larger output buffer and XRUN diagnostics; no decode work on
>   the audio callback. 1.5 s fade-in, tail fade-out 2.0 s, pause/resume, volume, real
>   progress, seek, waveform peaks and duration reporting.
> - **Guest client:** simplified 3-tab app (**Search / Queue / Room**) with a fixed
>   now-playing + Skip bar, full-page scrollable search with sticky input, suggestions, provider
>   filters, thumbnails and infinite scroll, skip vote details, and simplified members/presence
>   with a TV link. Instant join with instant search; no manual track entry.
> - **TV/party screen:** public read-only `/screen` page with robust token/session handling
>   (`#token`, `#t=token`, reuses an existing guest session), now playing artwork, real progress,
>   join QR/URL, queue and compact presence. Accessible from the guest join first screen via
>   **Show TV screen**. No native Chromecast/DLNA (explicitly out of scope).
> - **Host console / kiosk:** theme-grouped navigation (**Play, Search, Share, Room,
>   Settings**), always-visible top search input (no hidden modal), full-height desktop Up next
>   column, persistent mini-player, large now-playing artwork everywhere, and one SoundCloud-style
>   waveform seek/progress bar (the old duplicate progress bar/slider is removed). Share exposes
>   LAN + OpenTunnel screen links with QR/copy plus the kiosk window; Room consolidates pending
>   joins, join policy and moderation; kiosk window remains available for TVs.
> - **Skip voting:** a guest Skip click is an automatic **Yes** vote (opens/joins the motion) and
>   Keep is **No**; absence counts as keep. Passing requires a strict majority of eligible voters
>   (`yes > eligible/2`). Each member gets one final vote per track and there is one motion per
>   track; the host override is retained and the host can vote Yes/Keep in Master. A passed skip
>   cancels any active download without incrementing `played_count`; the grace window is preserved.
> - **Presence & Room:** real online presence via guest HTTP/WS heartbeat, host pinned, a Ping
>   action sends a lightweight toast to the guest; pending joins, join policy and moderation are
>   consolidated in Room; TV/kiosk show compact presence.
> - **Invite UX:** the OpenTunnel public invite link/QR is shown by default when active, with
>   one click to switch to the LAN QR/link; Share also exposes LAN + OpenTunnel TV screen links
>   with QR/copy and the kiosk window.
> - **Thumbnails & search:** high-resolution thumbnails everywhere with fallback and a v2
>   on-disk cache through the validated same-origin `/api/thumbnail/{provider}/{source_id}` proxy;
>   suggestions, provider filters and infinite scroll.
> - **System integration:** Linux MPRIS2 via `souvlaki` (pure-Rust zbus, MIT): metadata/artwork,
>   playback status/position/volume, and play/pause/toggle/next/previous/seek/volume handling routed
>   through host actions; non-fatal when D-Bus is unavailable. Architecture is ready for Android
>   later.
> - **Tests:** Rust workspace tests (offline) plus ignored live probes for YouTube, SoundCloud
>   and progressive streaming; `svelte-check`; Tauri release builds.
>
> M0: W1 passed, G1/G5 partial evidence, G2–G4/G6–G7 pending. See
> [`docs/architecture.md`](docs/architecture.md),
> [`docs/build-linux-arm64.md`](docs/build-linux-arm64.md),
> [`docs/research/innertube-rs-spike.md`](docs/research/innertube-rs-spike.md) and `specs/`.

## Repository layout

```text
apps/master/          Tauri 2 + SvelteKit 3 Master app (console, kiosk, MPRIS2 media controls, guest bridge)
crates/party-core/    Pure domain: fair-turn scheduler, strict-majority skip voting, lobby, audit, Auto-DJ Director
crates/party-node/    Orchestration service: PartyService, snapshots, auto-advance, presence, moderation
crates/party-media/   Providers: innertube-rs (YouTube), rsoundcloud (SoundCloud default), optional official
                      SoundCloud OAuth, optional Invidious/yt-dlp experimental providers, bounded downloads
crates/party-audio/   Pure-Rust Opus/WebM + AAC/M4A playback, fades, Auto-DJ automation/DSP, duration probe
crates/party-server/  Embedded axum guest server: 3-tab guest app, /screen TV page, sessions, WebSocket, QR, mDNS, search API
crates/party-tunnel/  Embedded OpenTunnel 0.7.0 lifecycle manager behind a tunnel abstraction
crates/party-toolchain/ Experimental yt-dlp/Deno/FFmpeg toolchain manager (not bundled in the app)
dist/linux-arm64/     Built Linux arm64 binaries and packages (see docs/build-linux-arm64.md)
specs/                Spec Kit specifications (English)
docs/                 Architecture, ADRs, build notes, research and M0 gates
```

## Working agreements

- Default language for code, UI, docs, commits and specs: **English**.
- Spec-driven development with **Spec Kit** (`.specify/`, `.opencode/commands/`).
- Branching: **git-flow** (`main`, `develop`, `feature/*`, `release/*`, `hotfix/*`).
- Parallel work happens in git worktrees; branches and worktrees are removed after merge.

## Commands

```bash
# Rust workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Live provider probes (network required, ignored by default)
cargo test -p party-media --test innertube_live -- --ignored --nocapture
cargo test -p party-media --test soundcloud_anon_live -- --ignored --nocapture
cargo test -p party-media --test streaming_live -- --ignored --nocapture

# Frontend checks
pnpm --dir apps/master check
pnpm --dir apps/master build

# Master app (Linux arm64): fast debug binary / release bundles via rootless Podman
scripts/dev-linux-arm64.sh
scripts/build-linux-arm64.sh
```

M0 verified versions (2026-12-26): Rust 1.100+, Node 22+, pnpm 12.30.1. Provider pins:
`innertube-rs = 0.15.0`, `rsoundcloud = 0.2.6`, `opentunnel = 0.7.0`. The full stack snapshot is
recorded in [`docs/architecture.md`](docs/architecture.md).

See [`docs/architecture.md`](docs/architecture.md) for the system design.
