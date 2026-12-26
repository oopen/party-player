# party-player

A local-first, democratic party music player. A **Master** desktop app (Tauri + Svelte)
plays music through the speakers and serves a lightweight **guest web app** over the
local network and an automatic OpenTunnel route. Guests join by scanning a QR code,
search YouTube or SoundCloud, propose tracks, and vote to skip only the currently playing track.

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
> - **Guest page & TV screen:** mobile-first self-contained guest app with instant join, search
>   suggestions/infinite scroll and thumbnails, queue, skip vote and real progress; a public
>   read-only `/screen` page for TVs plus the kiosk window.
> - **Invite UX:** the OpenTunnel public invite link/QR is shown by default when active, with
>   one click to switch to the LAN QR/link (and copy the TV screen link). Host console has a
>   music search sheet with suggestions, thumbnails, infinite scroll and Add to queue.
> - **Host console / kiosk:** single-screen afterparty UI with public/LAN QR invite, now
>   playing thumbnail, waveform/progress seek, prominent Skip and Open skip vote, fair queue
>   with played counts, members/moderation, settings sheet and diagnostics.
> - **Tests:** Rust workspace tests (offline) plus ignored live probes for YouTube, SoundCloud
>   and progressive streaming; `svelte-check`; Tauri release builds.
>
> M0: W1 passed, G1/G5 partial evidence, G2–G4/G6–G7 pending. See
> [`docs/architecture.md`](docs/architecture.md),
> [`docs/build-linux-arm64.md`](docs/build-linux-arm64.md),
> [`docs/research/innertube-rs-spike.md`](docs/research/innertube-rs-spike.md) and `specs/`.

## Repository layout

```text
apps/master/          Tauri 2 + SvelteKit 3 Master app (host console, kiosk, embedded guest server UI bridge)
crates/party-core/    Pure domain: fair-turn scheduler, skip voting, lobby, audit, Auto-DJ Director
crates/party-node/    Orchestration service: PartyService, snapshots, auto-advance, moderation
crates/party-media/   Providers: innertube-rs (YouTube), rsoundcloud (SoundCloud default), optional official
                      SoundCloud OAuth, optional Invidious/yt-dlp experimental providers, bounded downloads
crates/party-audio/   Pure-Rust Opus/WebM + AAC/M4A playback, fades, Auto-DJ automation/DSP, duration probe
crates/party-server/  Embedded axum guest server: mobile guest page, sessions, WebSocket, QR, mDNS, search API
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
