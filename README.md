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
> - **Local analysis v2 + ReccoBeats:** the `party-analysis` crate uses bounded-memory windowed
>   analysis (pure-Rust Opus for WebM/Ogg, decoding only intro/outro/style windows instead of the
>   whole long track; Symphonia streaming for MP3/AAC/M4A): Beat This! ONNX on 20 s intro/outro
>   windows for beats, downbeats, tempo and confidence; PANNs MobileNetV2 AudioSet ONNX on
>   distributed 5 s style windows for tags, categories and a vocal-presence score; pure-Rust DSP
>   for energy summary, actual intro/outro energies, RMS/peak dBFS and fallback BPM; chroma +
>   Krumhansl key detection with Camelot codes. BPM is octave-normalized for display (e.g. a
>   half-time 75 BPM detection is shown as 150 BPM with 75 kept as alternate) and transition
>   matching tries all half/double candidates. Fragmented MP4/M4A headers that under-report
>   duration (SoundCloud) are corrected from packet timestamps and the decoded span.
>   Analysis-grade resampling is a fast linear interpolator. A fast DSP partial is published
>   immediately while rhythm/style enrich it.
>   Sidecars (schema v2) are cached next to audio and mirrored in app data so cache eviction does
>   not lose analyses. Long analyses are no longer killed/discarded by a 120 s timeout; progress
>   stages are exposed to the UI and results are saved when they finish. **ReccoBeats** keyless
>   catalogue enrichment remains optional/cached/failure-tolerant. Model downloads are
>   SHA-256-verified; no audio is uploaded. Analysis runs off the UI thread with poison/panic
>   recovery and shares a heavy-CPU permit with waveform decoding.
> - **Auto-DJ real transitions:** `Off / Smooth / Smart` (Smart by default). Smart supports fade
>   out/in, beat-aligned fade, bar-aligned crossfade, bass-swap crossfade, filter fade (outgoing
>   low-pass + incoming high-pass), downbeat cut, long blend (8/16 bars when BPM drift is tiny)
>   and echo out on a dual-deck audio engine. The Director selects the best downbeat/phrase
>   boundary, handles half/double-time BPM, enforces BPM drift, harmonic Camelot compatibility and
>   vocal-overlap gates, and returns per-style availability/reasons. The upcoming transition is
>   displayed with the next track in Now Playing/Up Next and can be overridden manually (Auto or
>   any feasible style) before the handoff. Per-track RMS/peak gain matching is applied at
>   playback; Smooth allows fades/crossfades only; Off keeps plain single-track fades. Missing
>   analysis/next track falls back cleanly to plain fades; no time-stretch.
> - **Party controls & guest experience:** likes from host and guests (persisted in app-data,
>   shown across Now Playing/queue/history/screen), persistent history with outcomes (`completed`,
>   `skipped_by_vote` with vote tally, `skipped_by_host`, `failed`) and like counts, guest Now
>   Playing lyrics synced to playback, immediate skip-vote opening (no grace period), visible
>   Auto-DJ On/Off toggle, seeking in every Auto-DJ transition phase (interrupts the mix and
>   replans from the new position), and Auto-DJ mix markers on the waveform. Analysis runs in
>   bounded lanes (2 desktop / 1 Android) prioritized to current track,
>   active round and new additions for continuous re-ranking; cached sidecars preload instantly
>   and a watchdog/retry prevents stuck jobs; waveform decoding is isolated from analysis CPU
>   permits with a bounded timeout and linear fallback.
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
> - **Lyrics:** the Master's expanded Now Playing includes a LRCLIB-powered lyrics panel
>   (keyless, locally cached, attributed to LRCLIB) with synchronized LRC highlighting,
>   auto-scroll and click-to-seek when available, plain-lyrics fallback, and clear
>   instrumental/not-found/offline states; press `L` or use the dock captions button. The
>   read-only party/TV screen also displays LRCLIB lyrics with synced highlighting.
> - **History & provider fallback:** playback history persists across sessions (app data,
>   searchable in the History tab, cached/offline badge, offline replay when audio is cached).
>   YouTube 403/network failures trip a provider circuit breaker: search automatically falls
>   back to SoundCloud with a clear banner/notice, YouTube is re-probed periodically with
>   backoff and re-enabled automatically when it recovers. Optional `INNERTUBE_COOKIE(S)` and
>   `INNERTUBE_PO_TOKEN`/`POT` environment variables supply credentials/PO tokens for YouTube
>   media requests, alongside expanded fallback clients.
> - **Android background playback & mobile UI:** a foreground media-playback service with
>   persistent MediaStyle notification/MediaSession, audio focus, partial wake lock and
>   notification permission keeps playback stable when switching apps. The mobile Master UI
>   blocks pinch zoom, dismisses the keyboard after search suggestions, removes oversized
>   persistent banners, uses a compact header/player/bottom nav and a full-screen Now Playing
>   sheet, and compacts Share/Room/Settings cards.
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
> - **Search duration filter:** Master Settings offers **Search duration filter**, enabled by
>   default with an 8-minute threshold and a 1–240 minute input. When enabled it hides search
>   results whose known duration is at or above the threshold and results with unknown duration
>   (lives). The setting is persisted in Master `settings.json` and applies to both Master and
>   guest searches; guest search responses carry the filter configuration and guests have no
>   filter controls.
> - **App updates & release checks:** Master checks GitHub Releases automatically at most once
>   a day (and on demand from Settings → App updates), shows a dismissible update banner with
>   release controls, and opens the release page or matching build in the default browser.
>   Desktop self-updates use the signed Tauri updater with a `latest.json` manifest and `.sig`
>   artifacts: Linux AppImage bundles are updated in place; Windows uses the NSIS installer while
>   keeping the standalone `.exe` for manual downloads. Android downloads the matching ABI APK
>   in-app, verifies its SHA-256 against the release manifest, and opens the system package
>   installer with explicit user confirmation (Android always requires confirmation and
>   "Install unknown apps"; update in place requires release-signed APKs).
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

# Primary native host dev (incremental Cargo + Vite HMR; bootstraps cached ALSA metadata)
scripts/dev-native.sh

# Android APK (arm64) locally, output in dist/android/ + SHA256SUMS
scripts/android-env.sh
scripts/build-android-apk.sh --debug
scripts/build-android-apk.sh --release --debug-sign   # optimized local test build (debug key)

# Master app (Linux arm64): cached debug/release builds via rootless Podman
scripts/dev-linux-arm64.sh
scripts/build-linux-arm64.sh
```

## Releases

The GitHub Actions release workflow publishes binaries and signed updater artifacts. The build
matrix covers Linux amd64 and arm64 (standalone binary + AppImage), Windows x64 and arm64
(standalone `.exe` + NSIS installer), and Android APKs per ABI (`arm64-v8a`, `armeabi-v7a`,
`x86_64`, `x86`). Apple builds are skipped for now; deb/rpm/msi/dmg packages are deferred.
A manual `workflow_dispatch` validates the full matrix without publishing and suffixes artifacts
with `g<short-sha>`; pushing a version tag suffixes every artifact with the tag (for example
`-v0.1.1`). The release publishes `SHA256SUMS-<tag>`, `sbom-<tag>.cdx.json`,
`party-player-<tag>-release.json` (tag, commit, build names, sizes, SHA-256 hashes and links) and
`latest.json` (the signed static manifest consumed by Tauri's updater on desktop), plus `.sig`
files for updater-capable AppImage and NSIS artifacts. Windows NSIS signing, updater signing, and
Android release APK signing use GitHub Actions secrets (`TAURI_SIGNING_PRIVATE_KEY`,
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`,
`ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`); signing keys are never committed to the repository.

## License and source

Party Player is free software licensed under the **GNU Affero General Public License v3.0 or
later** (`AGPL-3.0-or-later`). See [`LICENSE`](LICENSE) and
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md). Public source code and releases:
<https://github.com/oOpen/party-player>. The Master app's Settings → App information panel
links to the source repository and shows the license notice.

M0 verified versions (2026-12-26): Rust 1.100+, Node 22+, pnpm 12.30.1. Provider pins:
`innertube-rs = 0.15.0`, `rsoundcloud = 0.2.6`, `opentunnel = 0.7.0`. The full stack snapshot is
recorded in [`docs/architecture.md`](docs/architecture.md).

See [`docs/architecture.md`](docs/architecture.md) for the system design.
