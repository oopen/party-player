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
> - **Sliding fair rounds & Auto-DJ ordering:** pending titles are grouped into sliding rounds
>   with **one title per participant per round** (unlimited pending additions across rounds). A
>   late newcomer joins the active round before already queued future rounds; host moderation frees
>   the removed slot. Titles inside each round are ordered by BPM/style/energy compatibility with an
>   anchored chain from the previous round's last title, cascading re-sorts when a round's last
>   title changes. Up next renders `Round N` separators and BPM/style analysis badges plus live
>   cache/analysis status badges; Now Playing and its expanded modal show BPM/style/confidence,
>   cache state and the active transition plan/style/reasons (via `party://insights`).
> - **Local analysis + ReccoBeats:** the `party-analysis` crate runs **Beat This! ONNX** (beats,
>   downbeats, tempo, confidence) and **PANNs MobileNetV2 AudioSet ONNX** (style probabilities/tags)
>   locally through pure-Rust `rten`, with a DSP fallback and validated `.analysis.v1` sidecars
>   cached next to audio files. Audio is decoded once and streamed in bounded chunks: WebM/Ogg
>   Opus goes through `party-audio`'s pure-Rust Opus decoder and is resampled to the model rates,
>   while MP3/AAC/M4A uses Symphonia. Models are warmed in the background at startup; prefetched
>   files are analyzed locally as soon as they land in cache (before playback and ahead of
>   ReccoBeats metadata). **ReccoBeats** keyless catalogue enrichment is enabled by default,
>   cached and failure-tolerant, and can be disabled in Settings. Model downloads are
>   SHA-256-verified; no audio is uploaded. Analysis runs off the UI thread with poison/panic
>   recovery per track so a bad file never freezes the app or blocks playback.
> - **Auto-DJ real transitions:** `Off / Smooth / Smart` (Smart by default). Smart cuts long
>   intros/outros up to `min(60 s, 40 % of track duration)` on trusted downbeats and applies
>   bass-swap/filter-sweep/downbeat-cut or bar-aligned crossfades on a dual-deck audio engine;
>   Smooth allows fades/crossfades only; Off keeps plain single-track fades. When both tracks are
>   analyzed and cached, the transition attaches to the playing track early, honors the planned
>   timings/cues, promotes the incoming deck to normal playback at the handoff and can chain every
>   following track without restarting audio. Missing analysis/next track falls back cleanly to
>   plain fades; cuts count as normal playback completion; no time-stretch.
> - **Anticipatory prefetch & progressive playback:** the prefetch worker runs independently from
>   playback state, prioritizing current startup then downloading pending tracks round by round in
>   queue order while the current track plays. Playback can start from a growing download file
>   before the download completes when the container supports streaming (Opus/WebM, fragmented
>   MP4/AAC, MP3), with automatic fallback to the complete-file path. Orphaned `.part` files are
>   cleaned on startup and the audio cache is pruned to 2 GiB.
> - **Audio reliability:** one persistent `MixerDeviceSink`, producer-thread buffered PCM
>   decoding with prebuffering, larger output buffer and XRUN diagnostics; no decode work on
>   the audio callback. 1.5 s fade-in, tail fade-out 2.0 s, pause/resume, volume, real
>   progress, duration reporting, and non-blocking waveform seek: preparation happens outside
>   the active mutex with a generation token, incomplete streaming tracks report
>   `seekable=false` until the complete file is relinked, and the UI disables seek with a
>   tooltip during download.
> - **Waveform:** SoundCloud-style mirrored bars with higher-contrast unplayed bars, explicit
>   loading/ready/unavailable states, linear seek fallback, and v3 metadata sidecars
>   (`version`, `file_size`, `duration_secs`, `peaks`) validated and regenerated when stale.
>   Waveform analysis returns the decoded duration and feeds it back as a fallback when the
>   container has no duration (long live WebM sessions, fragmented MP4/AAC), pushing
>   `party://waveform` updates to Master/kiosk and duration/peaks to guest/TV playback.
>   `vendor/opus-decoder` carries a one-line local patch for an upstream 0.1.1 debug-build shift
>   overflow in the CELT collapse mask that broke waveform analysis on long live Opus streams.
> - **Guest client (WebSocket-first):** simplified 3-tab app (**Search / Queue / Room**) with a
>   fixed now-playing + Skip bar (thumbnail artwork in the dock and player sheet), full-page
>   scrollable search with sticky input, suggestions, provider filters, thumbnails and infinite
>   scroll, skip vote details, live presence with TV link, reconnect/offline banner, safe-area
>   insets, remembered nickname, swipe-down sheet dismissal and optional haptics. The WebSocket
>   is the primary realtime channel (`snapshot`, `playback`, `presence`, `invite`); REST is only a
>   bootstrap/session and disconnected fallback. Queue rows are keyed and grouped under `Round N`
>   separators with BPM/style badges, and thumbnail images fade in over their fallback. Join
>   actions are queued until the WebSocket opens; the server returns a direct `joined`
>   acknowledgement with the authoritative participant id and role, and `/api/me` recovery
>   removes any display-name matching. Instant join with instant search; no manual track entry.
> - **Unified TV/party screen:** the read-only `/screen` page is the single party screen used
>   both by TVs/browsers and by the Master's party-screen window (no separate `/kiosk` route).
>   It mirrors the Master kiosk presentation — live hero with backdrop/artwork/waveform, Up next
>   with round separators and BPM/style badges, compact presence and clock — and is powered by
>   the WebSocket (`snapshot`, `playback`, `presence`, `invite`). The invite panel shows a large
>   borderless QR, LAN/Tunnel selector, Copy and Share buttons without printing the raw URL.
>   Robust token/session handling (`#token`, `#t=token`, reuses an existing session), fullscreen
>   toggle and auto-hidden cursor. No native Chromecast/DLNA (explicitly out of scope).
> - **Branding:** product name **Party Player** with tagline **Good music, fair turns**; the
>   default party name is `Party Player` (no hardcoded fictional party name).
> - **Host console / kiosk:** four theme-grouped workspaces (**Search, Share, Room,
>   Settings**) with Search as home, responsive from desktop (3-column layout) down to phones
>   (**320 px+**, no horizontal overflow). Search results are visible at the top while a
>   sticky-bottom **Now Playing** dock stays pinned at the bottom of the center column: current
>   artwork as dark-overlaid background (no blur), full-height artwork, expanded-size waveform,
>   times, Play/Pause, **Skip** (the Master voting buttons were removed), volume and expand.
>   Expanding opens a full Now Playing modal (large artwork, large waveform, transport, Skip and
>   volume). On desktop the right column has full-height **Up next / History** tabs: Up next shows
>   queue duration/fairness and a host-only remove button per track; History keeps the current
>   session playback log newest-first with a Replay button that re-adds a track to the queue using
>   the cached audio when available. On mobile (<1024 px) the layout becomes single-column: the
>   header wraps the search full-width, a bottom workspace navigation bar replaces the sidebar,
>   Up next / History open as a keyboard/Escape-dismissible slide-over from the header badge,
>   and the Invite card appears embedded in **Share** (the desktop sidebar version remains
>   sticky-bottom with a large borderless QR, no displayed URL, Share/Copy link and LAN/Tunnel
>   toggle). Tauri's minimum window is 360×480 with safe-area padding and `viewport-fit=cover`.
>   Share keeps runtime Start/Restart/Stop (with confirmations), network status, LAN +
>   OpenTunnel TV screen links with QR/copy and opens the unified `/screen` party-screen window;
>   Room consolidates pending joins, join policy and moderation. UX quick wins: keyboard
>   shortcuts (`Space`, `S`, `Ctrl/Cmd+K`, `/`, `Esc`, `M`), aria-live announcements, local search
>   history, add/dedupe feedback, queue duration/fairness tooltip and unified
>   loading/empty/error states. The party screen has fullscreen and auto-hidden cursor.
> - **Skip voting:** a guest Skip click is an automatic **Yes** vote (opens/joins the motion) and
>   Keep is **No**; absence counts as keep. Passing requires a strict majority of eligible voters
>   (`yes > eligible/2`). Each member gets one final vote per track and there is one motion per
>   track; the host override (Skip) is retained in Master, which no longer shows a separate Vote
>   button. A passed skip cancels any active download without incrementing `played_count`; the
>   grace window is preserved.
> - **Presence & Room:** real online presence via guest WebSocket connections and HTTP activity,
>   pushed over both `party://presence` (Master) and the guest/screen WebSocket. The host is
>   pinned and has no Ping action (Ping was removed); disconnected guests become offline
>   immediately and disappear from Room/presence after a 60-second grace period without losing
>   their session or queued titles, then reappear on reconnect. Pending joins, join policy and
>   moderation are consolidated in Room; the screen shows compact presence.
> - **Invite UX:** the OpenTunnel invite QR is shown by default when active, with one click to
>   switch to the LAN QR in the sticky-bottom left sidebar card (the raw link is not displayed,
>   only Share/Copy); the party screen adds the same LAN/Tunnel selector with a large QR and
>   Copy/Share. Share exposes LAN + OpenTunnel TV screen links with QR/copy and the party-screen
>   window.
> - **Thumbnails & search:** high-resolution thumbnails everywhere with fallback and a v2
>   on-disk cache through the validated `/api/thumbnail/{provider}/{source_id}` proxy; that
>   route alone carries `Cross-Origin-Resource-Policy: cross-origin` and immutable browser
>   caching (`Cache-Control: public, max-age=86400`) so the Tauri Master WebView and guest/TV
>   pages can load artwork without redownloading it on each realtime update. Guest and screen
>   images fade in over their fallback instead of being hidden while lazy-loading (which
>   prevented browsers from fetching them), and queue/member DOM rows are keyed to avoid
>   flicker. Suggestions/autocomplete remain enabled, with provider filters and infinite scroll.
>   Long provider titles are sanitized and truncated to the 120-character proposal limit with an
>   ellipsis in both Master and guest before queueing.
> - **System integration:** Linux MPRIS2 via `souvlaki` (pure-Rust zbus, MIT): metadata/artwork,
>   playback status/position/volume, and play/pause/toggle/next/previous/seek/volume handling routed
>   through host actions; non-fatal when D-Bus is unavailable. Architecture is ready for Android
>   later.
> - **Tests:** Rust workspace tests (offline, including join ack/queue, CORP headers, lock-free
>   seek concurrency, waveform duration and embedded-page JS parse checks) plus ignored live
>   probes for YouTube, SoundCloud, progressive streaming and the No Logo Live Session waveform;
>   `svelte-check`; Tauri release builds.
>
> M0: W1 passed, G1/G5 partial evidence, G2–G4/G6–G7 pending. See
> [`docs/architecture.md`](docs/architecture.md),
> [`docs/build-linux-arm64.md`](docs/build-linux-arm64.md),
> [`docs/research/innertube-rs-spike.md`](docs/research/innertube-rs-spike.md) and `specs/`.

## Repository layout

```text
apps/master/          Tauri 2 + SvelteKit 3 Master app (console, MPRIS2 media controls, guest bridge)
crates/party-core/    Pure domain: fair-turn scheduler, strict-majority skip voting, lobby, audit, Auto-DJ Director
crates/party-node/    Orchestration service: PartyService, snapshots, auto-advance, presence, moderation
crates/party-media/   Providers: innertube-rs (YouTube), rsoundcloud (SoundCloud default), optional official
                      SoundCloud OAuth, optional Invidious/yt-dlp experimental providers, bounded downloads
crates/party-audio/   Pure-Rust Opus/WebM + AAC/M4A playback, fades, Auto-DJ automation/DSP, duration probe
crates/party-server/  Embedded axum guest server: WS-first 3-tab guest app, unified /screen party page, sessions, QR/invite, mDNS, search API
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
