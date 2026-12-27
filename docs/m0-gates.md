# M0 Go/No-Go Gates

**Date**: 2026-12-25 · **Branch**: `feature/000-foundation` · **Spec**: [000-foundation](../specs/000-foundation/spec.md)

M0 proves the risky assumptions before dependent MVP work starts. Each gate has an owner, a
method, a pass threshold and a documented fallback. **A gate is never marked passed without
dated evidence** (hardware, command/script, raw results). A failed gate activates its fallback
before any dependent spec proceeds.

## Status rules

- `pending` — not yet executed; a concrete next action is recorded.
- `passed` — pass threshold met; dated evidence is recorded in the [evidence log](#evidence-log).
- `failed` — threshold missed; fallback is activated and recorded before dependent work proceeds.

## Current status

Environment: headless Linux aarch64, no audio output device, no real phones, no LAN peer
devices, no tunnel deployment. As of 2026-12-25 **W1 is `passed`** with recorded local
evidence; **G1 and G5 have partial evidence** (managed yt-dlp nightly + Deno install/verify/
smoke, live yt-dlp search + bestaudio download probe) but remain `pending` until their full
thresholds are measured; **G2, G3, G4, G6, G7 remain `pending`**.

| Status | Count | Gates |
|---|---|---|
| `pending` | 7 | G1–G7 (G1, G5 have partial evidence) |
| `passed` | 1 | W1 |
| `failed` | 0 | — |

**M0 exit**: W1 is `passed`, and every gate G1–G7 is either `passed` with evidence or `failed`
with its fallback explicitly activated and accepted by the project owner. M0 is **not yet
exited** (G1–G7 pending).

## Gates

| ID | Gate | Owner | Method/Evidence | Pass threshold | Fallback if failed | Status | Next action |
|---|---|---|---|---|---|---|---|
| W1 | Workspace build, tests and version/licence baseline | 000-foundation | Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `pnpm install --frozen-lockfile`, `pnpm test`, `pnpm -r --if-present test`; record outputs, tool versions and dependency version metadata (see README and evidence log). | All commands exit 0 using only README commands; `party-core` has ≥ 15 tests including property tests for fairness and majority outcomes; no unresolved placeholders in Spec Kit docs; version metadata recorded. | Fix workspace/tooling before any dependent spec starts; no feature work on a broken baseline. | `passed` | Keep CI green on every merge; re-run from a fresh clone in CI. |
| G1 | Media extraction with yt-dlp nightly | 003-media-resolver | Resolve a representative corpus (YouTube + SoundCloud, ≥ 30 tracks covering music, remixes, live and long-form; no cookies, no accounts) with managed yt-dlp nightly on a real network; record per-track success or failure reason and resolve-to-first-audio latency; re-test failures on yt-dlp stable. | ≥ 90% of corpus resolves to playable audio on first attempt; p95 resolve latency ≤ 15 s; zero cookie/account use; failure reasons classified and provider fallback defined. | Activate the documented provider fallback strategy: retry/fallback to yt-dlp stable channel, optional host-configured Invidious when available, clear per-track error and queue continuation; re-baseline corpus with owner if still below threshold. | `pending` | Requires network, target hardware and curated corpus (not available in headless aarch64 M0 environment). Build the corpus and harness in 003-media-resolver, run on a real machine, record raw results. |
| G2 | Audio decoding (Opus, AAC, FLAC), CPU and fades | 004-playback-engine | Decode Opus, AAC and FLAC (44.1/48 kHz) with rodio 0.23.0 + symphonia 0.6.1 through the dual-deck path with 1.5 s fade-in, 2 s fade-out and static gain; 10-minute run on target hardware with real audio output; measure audio-thread CPU vs one core, xruns/dropouts, and offline golden renders. | All three codecs play for 10 minutes with no dropouts/xruns; audio-thread CPU ≤ 25% of one core on target hardware; fade and static-gain golden renders match spec; Opus passes (highest-risk codec). | Switch the playback backend to libmpv2 7.0.1 behind the same `party-audio` interface and re-run the gate with libmpv2. | `pending` | Requires audio output hardware and target desktop. Add a benchmark/spike binary in 004-playback-engine, run on target hardware, record CPU/xrun logs and golden-render hashes. |
| G3 | beat-this 1.1.0 downbeat accuracy and CPU on target hardware | 003-media-resolver (analysis), 004-playback-engine (consumer) | Run beat-this 1.1.0 on a hand-labelled set of ≥ 20 tracks across genres/tempos; compare beats and downbeats to labels; measure full-track analysis wall time and CPU on target hardware; verify `BeatGrid` caching by audio hash and prefetch of the next 2 tracks while playing. | Beat F1 ≥ 0.90 and downbeat F1 ≥ 0.80 (70 ms tolerance) on the labelled set; median analysis time ≤ 25% of track duration and no playback underrun while analysing; repeated analysis hits cache. | Accuracy failure → beat-only mode: keep beats/BPM-based behaviour, disable downbeat-dependent candidates (`CrossfadeBarAligned`, `BassSwapCrossfade`, `DownbeatCut`); accuracy and/or CPU still fail → no beat-aligned features, Auto-DJ uses timed `FadeOutIn` only. | `pending` | Requires target hardware, labelled corpus and managed beat-this models. Build the labelling set and benchmark in 003-media-resolver, record accuracy table, timings and hardware. |
| G4 | OpenTunnel long-lived WebSocket, reconnect and teardown | 006-opentunnel | Guest connects through OpenTunnel (HTTPS + WSS) to `party-server` for a 2 h simulated party with heartbeats/state events; induce a network drop and verify reconnect; end the party / revoke consent and probe the public endpoint; track memory and event delivery. | 2 h continuous WSS session with ≥ 99.9% event delivery and no unbounded memory growth; reconnect within 5 s after a short drop with session restored; public endpoint refuses connections within 10 s of teardown/revocation; no host/admin route reachable. | Replace OpenTunnel with an alternative `TunnelProvider` behind the same interface, or ship LAN-only (tunnel disabled by default) until a provider passes. | `pending` | Requires the 006-opentunnel provider implementation, outbound network and a 2 h soak slot on real hardware. Build the reconnect/teardown harness, run it, record logs and metrics. |
| G5 | Toolchain verification, update and rollback (incl. FFmpeg macOS source and FFmpeg-Builds checksum gap) | 002-toolchain-manager | Exercise download → verify against app-signed manifest with pinned hashes → smoke test → atomic switch; inject a tampered artifact, a failing smoke test, and an update attempt during a party; document FFmpeg 9.1 provenance for macOS source builds and the FFmpeg-Builds checksum gap. | 100% of artifacts verified before activation; tampered artifact rejected and never activated; failed smoke test triggers automatic rollback to last-known-good in ≤ 10 s without interrupting playback; party-time update refused; macOS FFmpeg and FFmpeg-Builds verification path covered by pinned hashes or bundled artifacts. | Use an app-owned pinned hash manifest recorded and signed at release for artifacts without trustworthy upstream checksums; bundle the affected FFmpeg artifacts (macOS/Windows) when a pinned manifest cannot be maintained. | `pending` | Requires 002-toolchain-manager implementation, signing keys, artifact hosting and Linux/macOS/Windows machines. Build the fault-injection harness, run it, attach manifest hashes and rollback timings. |
| G6 | mDNS register/resolve/conflict/IP change and `.local` resolution on iOS/Android | lan-discovery | Register `_partyplayer._tcp.local.` and `party-<id>.local.` via mdns-sd 0.23.1 on the target desktop; resolve from another LAN host; pre-register a conflicting name; change the host IP; open the `.local` link on iOS Safari and Android Chrome (QR still uses LAN IP or tunnel URL). | Advertised service resolvable on LAN within 3 s; TXT contains only `v=1`, `id`, `name`; conflict detected and resolved by re-registering with a fresh id within 5 s with no duplicate claim; IP change re-announced and resolvable within 10 s; `.local` result recorded for iOS Safari and Android Chrome (failure only disables the optional `.local` link). | QR code uses LAN IP (or tunnel URL) only; hide the `.local` link and treat mDNS as optional/unavailable; joining and the party are unaffected. | `pending` | Requires a LAN with multiple devices, target desktop and real iOS/Android phones. Implement advertisement in lan-discovery, run the register/conflict/IP-change script, record results per client. |
| G7 | QR join usability under 30 s without install (iOS Safari + Android Chrome) | 005-guest-web | Moderated test with 5 first-time testers (iOS Safari and Android Chrome mix): start at the QR code on screen/printout, no install, no verbal help; stopwatch from scan to proposal submitted; record attempts, time, device/browser and failures. | 5 testers, ≥ 4 succeed in joining via QR and submitting a proposal in under 30 s without installing anything. | Rework onboarding UX (QR landing copy, session exchange reliability, proposal flow steps) and re-test with 5 new testers until the threshold is met before 005-guest-web is accepted. | `pending` | Requires a runnable Guest SPA + `party-server` prototype and 5 testers with iOS/Android phones. Prepare the test script and redaction rules, run after the 005-guest-web integration slice. |

## Threshold provenance

G7's threshold comes directly from discovery (5 testers, ≥ 4 under 30 s). The other thresholds
are M0 baseline pass criteria recorded on 2026-12-25; freeze them before running each spike.
Any change must be recorded here with rationale and project-owner approval **before** results
are inspected.

## Evidence log

When a gate runs, append an entry with: date, gate ID, hardware/OS/network, command or script
path, raw output/metrics, verdict (`passed`/`failed`), and fallback activation if failed.

| Date | Gate | Environment | Command / script | Raw result summary | Verdict | Follow-up |
|---|---|---|---|---|---|---|
| 2026-12-25 | W1 | Linux aarch64 (Fedora kernel 7.3.10), Rust/Cargo 1.100.1, Node 26.15.1, pnpm 12.30.1 | `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; `pnpm install --frozen-lockfile`; `pnpm test`; `pnpm -r --if-present test` | fmt clean; clippy finished with no warnings; `party-core` 20 unit + 2 scheduler property + 3 vote property tests passed (25 total); `party-toolchain` later added 25 more tests, 73 total green; pnpm install up to date and root placeholder test exit 0; versions recorded in README/architecture | `passed` | CI workflow added; rerun in CI on push/PR |
| 2026-12-25 | G1 (probe, partial) | Linux aarch64 headless, outbound HTTPS | Managed toolchain in `/tmp/opencode/party-player-toolchain` (`party-toolchain install yt-dlp` from `manifests/dev-linux-aarch64.json`); `yt-dlp --js-runtimes deno:<managed> --flat-playlist --print ... "ytsearch3:daft punk one more time"`; `yt-dlp -f bestaudio --no-playlist -o /tmp/opencode/g1/%(id)s.%(ext)s https://www.youtube.com/watch?v=A2VpR8HahKc` | Install: sha256 `f1d318d9…` verified, smoke `--version` -> `2026.12.22.232701`. Search: 3 results in 2.43 s (first result `FGBhQbmPwH8`, 322 s). Download: format 251 (Opus, 4.97 MiB `.webm`) in 11.48 s wall including server-mandated 4 s sleep, no cookies/accounts, no ffmpeg needed for single-stream audio. | `pending` (partial evidence; corpus ≥30 tracks + p95 latency still required) | Run the ≥30-track corpus harness built in `003-media-resolver`; classify failures; re-test failed items on yt-dlp stable |
| 2026-12-25 | G5 (partial) | Linux aarch64 headless; unit/integration tests + live downloads | `cargo test -p party-toolchain` (25 tests: manifest validation, target selection, raw/zip/tar.xz installs, SHA-256 mismatch, smoke failure, traversal rejection, update freeze, rollback, atomic state); live `party-toolchain install yt-dlp` (~40.6 MB) and `install deno` (`2.9.10`, zip, 40.8 MB) with pinned official SHA-256; `set-frozen true` refused install before download | Both live installs verified pinned hashes, passed `--version` smoke tests and activated versioned dirs; frozen install exited 1 with `updates are frozen for the current party`; tampered artifact rejected before smoke/activation; failed smoke leaves state unchanged; rollback swaps active/previous in tests; total toolchain root 123 MB. FFmpeg artifact, app-manifest signing keys, real rollback timing in app and macOS/Windows remain untested. | `pending` (partial evidence) | Add pinned FFmpeg artifact (incl. macOS source) and manifest signing; run fault-injection/rollback timing harness on Linux/macOS/Windows |
| — | G2, G3, G4, G6, G7 | — | — | Not executed: require audio output hardware, labelled corpus/beat-this models, tunnel deployment, multi-device LAN and real phones | `pending` | See Next action per gate above |

## Related documents

- [Architecture](architecture.md)
- [ADR 0001](adr/0001-foundation-decisions.md)
- [Constitution](../.specify/memory/constitution.md)
