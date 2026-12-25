# party-player

A local-first, democratic party music player. A **Master** desktop app (Tauri + Svelte)
plays music through the speakers and serves a lightweight **guest web app** over the
local network or through an optional OpenTunnel route. Guests join by scanning a QR code,
search music, propose tracks, and vote to skip only the currently playing track.

> Status: **M0 — Foundation**. The repository is being bootstrapped. See
> [`docs/architecture.md`](docs/architecture.md) and the Spec Kit artifacts under `specs/`.

## Repository layout

```text
apps/master/          Tauri desktop master app (Host UI + embedded guest SPA + kiosk)
packages/ui/          Shared Svelte components (shadcn-svelte / Bits UI / Tailwind v4)
packages/protocol/    Generated TypeScript contracts + guest client
crates/party-core/    Domain, fair-turn scheduler, skip motions, lobby, Auto-DJ planner
crates/party-node/    Composition root (headless-capable), recovery, preflight
crates/party-toolchain/ Managed yt-dlp, Deno, FFmpeg toolchain
crates/party-media/   Search providers, cache, loudness, BeatGrid, prefetch
crates/party-audio/   Dual-deck playback engine, fades, DSP effects, output devices
crates/party-protocol/ Versioned wire schema + generated bindings
crates/party-server/  axum guest server, sessions, CSP, rate limits, mDNS
crates/party-sim/     Deterministic party simulator and transition tests
specs/                Spec Kit specifications (English)
docs/                 Architecture, ADRs, M0 spike notes
```

## Working agreements

- Default language for code, UI, docs, commits and specs: **English**.
- Spec-driven development with **Spec Kit** (`.specify/`, `.opencode/commands/`).
- Branching: **git-flow** (`main`, `develop`, `feature/*`, `release/*`, `hotfix/*`).
- Parallel work happens in git worktrees; branches and worktrees are removed after merge.

## Commands

```bash
# Rust workspace
cargo test --workspace

# JavaScript workspace (pnpm)
pnpm install
pnpm -r test
```

See [`docs/architecture.md`](docs/architecture.md) for the system design.
