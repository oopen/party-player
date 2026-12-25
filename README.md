# party-player

A local-first, democratic party music player. A **Master** desktop app (Tauri + Svelte)
plays music through the speakers and serves a lightweight **guest web app** over the
local network or through an optional OpenTunnel route. Guests join by scanning a QR code,
search music, propose tracks, and vote to skip only the currently playing track.

> Status: **Linux arm64 Master app builds and runs (Tauri 2 + SvelteKit 3 console).** Includes
> fair queue, lobby, skip votes, audit, innertube-rs search (Master + guest web), cached
> Opus/WebM (pure-Rust decode) and AAC/M4A playback via rodio/cpal with fades, Auto-DJ
> transition automation, auto-play of the next YouTube turn, embedded guest web server with QR
> invite/sessions/mDNS, opt-in OpenTunnel remote access and a read-only kiosk window with QR.
> M0: W1 passed, G1/G5 partial evidence, G2–G4/G6–G7 pending. Vertical slices exist for
> `party-core`, `party-node`, `party-media`, `party-audio`, `party-server`, `party-tunnel` and
> `party-toolchain`. See [`docs/architecture.md`](docs/architecture.md),
> [`docs/build-linux-arm64.md`](docs/build-linux-arm64.md),
> [`docs/research/innertube-rs-spike.md`](docs/research/innertube-rs-spike.md) and `specs/`.

## Repository layout

```text
crates/party-core/    Domain: fair-turn scheduler, skip voting, lobby, audit, Auto-DJ Director (I/O-free)
apps/master/          Target: Tauri desktop master app (Host UI + embedded guest SPA + kiosk)
packages/ui/          Target: shared Svelte components (shadcn-svelte / Bits UI / Tailwind v4)
packages/protocol/    Target: generated TypeScript contracts + guest client
crates/party-node/    Target: composition root (headless-capable), recovery, preflight
crates/party-toolchain/ Managed yt-dlp, Deno, FFmpeg toolchain (pinned manifest, SHA-256, rollback)
crates/party-media/   Target: search providers, cache, loudness, BeatGrid, prefetch
crates/party-audio/   Target: dual-deck playback engine, fades, DSP effects, output devices
crates/party-protocol/ Target: versioned wire schema + generated bindings
crates/party-server/  Target: axum guest server, sessions, CSP, rate limits, mDNS
crates/party-sim/     Target: deterministic party simulator and transition tests
specs/                Spec Kit specifications (English)
docs/                 Architecture, ADRs, M0 gates
```

Only `crates/party-core` and `crates/party-toolchain` exist so far; the other paths are created
by their own Spec Kit specifications on separate feature branches.

## Working agreements

- Default language for code, UI, docs, commits and specs: **English**.
- Spec-driven development with **Spec Kit** (`.specify/`, `.opencode/commands/`).
- Branching: **git-flow** (`main`, `develop`, `feature/*`, `release/*`, `hotfix/*`).
- Parallel work happens in git worktrees; branches and worktrees are removed after merge.

## Commands

```bash
# Rust workspace (toolchain: Rust 1.100.1, edition 2024)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# JavaScript workspace (Node >= 22.17, pnpm 12.30.1)
pnpm install
pnpm test
pnpm -r --if-present test   # runs tests in apps/* and packages/* once they exist

# Master app (Linux arm64): Tauri bundles via rootless Podman (see docs/build-linux-arm64.md)
scripts/build-linux-arm64.sh

# Managed media toolchain (dev spike on Linux aarch64)
cargo run -p party-toolchain --bin party-toolchain -- \
  --root .party-player/toolchain --manifest manifests/dev-linux-aarch64.json install yt-dlp
cargo run -p party-toolchain --bin party-toolchain -- \
  --root .party-player/toolchain run yt-dlp yt-dlp --version
```

M0 verified versions (2026-12-25): Rust 1.100.1, Cargo 1.100.1, Node 26.15.1, pnpm 12.30.1.
`serde` 1.0.230, `serde_json` 1.0.157, `thiserror` 2.0.24, `proptest` 1.12.0. The full stack
snapshot is recorded in [`docs/architecture.md`](docs/architecture.md).

See [`docs/architecture.md`](docs/architecture.md) for the system design.
