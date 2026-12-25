# party-player

A local-first, democratic party music player. A **Master** desktop app (Tauri + Svelte)
plays music through the speakers and serves a lightweight **guest web app** over the
local network or through an optional OpenTunnel route. Guests join by scanning a QR code,
search music, propose tracks, and vote to skip only the currently playing track.

> Status: **M0 — Foundation complete (W1 passed; hardware/network gates G1–G7 pending) and
> `001-core-fair-queue` implemented.** Spec Kit governance, architecture docs, M0 gate register
> and the pure `party-core` domain are in place: fair-turn scheduler, current-track-only skip
> voting, admission lobby, audit trail and the deterministic Auto-DJ transition director.
> Media, audio, server and UI crates arrive with their own specs. See
> [`docs/architecture.md`](docs/architecture.md), [`docs/m0-gates.md`](docs/m0-gates.md) and
> `specs/`.

## Repository layout

```text
crates/party-core/    Domain: fair-turn scheduler, skip voting, lobby, audit, Auto-DJ Director (I/O-free)
apps/master/          Target: Tauri desktop master app (Host UI + embedded guest SPA + kiosk)
packages/ui/          Target: shared Svelte components (shadcn-svelte / Bits UI / Tailwind v4)
packages/protocol/    Target: generated TypeScript contracts + guest client
crates/party-node/    Target: composition root (headless-capable), recovery, preflight
crates/party-toolchain/ Target: managed yt-dlp, Deno, FFmpeg toolchain
crates/party-media/   Target: search providers, cache, loudness, BeatGrid, prefetch
crates/party-audio/   Target: dual-deck playback engine, fades, DSP effects, output devices
crates/party-protocol/ Target: versioned wire schema + generated bindings
crates/party-server/  Target: axum guest server, sessions, CSP, rate limits, mDNS
crates/party-sim/     Target: deterministic party simulator and transition tests
specs/                Spec Kit specifications (English)
docs/                 Architecture, ADRs, M0 gates
```

Only `crates/party-core` exists in M0; the other paths are created by their own Spec Kit
specifications on separate feature branches.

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
```

M0 verified versions (2026-12-25): Rust 1.100.1, Cargo 1.100.1, Node 26.15.1, pnpm 12.30.1.
`serde` 1.0.230, `serde_json` 1.0.157, `thiserror` 2.0.24, `proptest` 1.12.0. The full stack
snapshot is recorded in [`docs/architecture.md`](docs/architecture.md).

See [`docs/architecture.md`](docs/architecture.md) for the system design.
