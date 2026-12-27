# party-player Constitution

## Core Principles

### I. Local-First, Single Authority (NON-NEGOTIABLE)
The Master is the single source of truth for party state, fair scheduling, votes, media
resolution and playback. Guests are browsers: they send validated commands and receive state
snapshots/events; they never mutate state directly, resolve media, or download audio. The guest
listener MUST NOT expose Host/admin operations, and MUST NOT trust loopback peers, `Host`, or
forwarding headers (including when traffic arrives through OpenTunnel). Host controls live only
behind Tauri IPC (or a local listener that is never routed). Every state transition MUST be
persisted so a crash can be recovered in a paused, consistent state.

### II. Zero-Install, English-First Guest Experience
A guest MUST be able to join by scanning a QR code, opening the Master's embedded web app and
proposing a track without installing anything. The default language for the UI, docs, specs,
code, logs and commits is English; user-facing strings MUST be externalized (i18n-ready, `en`
as source locale). The guest UI is mobile-first and accessible (contrast, focus, reduced
motion). No account is required; identities are party-scoped sessions.

### III. Fairness and Transparency by Construction
Queue ordering is produced by a deterministic fair-turn scheduler: one turn per participant per
round, rotating order, bounded pending proposals, and no starvation. A skip vote applies ONLY to
the currently playing track instance, opens only after the grace window, passes on a strict
majority of active participants, and expires automatically when the track ends or a transition
starts. The scheduler and vote rules MUST be pure, property-tested logic in `party-core`. Host
overrides (skip, pause, kick) MUST be traceable in an audit log and visibly attributed.

### IV. Reliable, Verified Media and Toolchain
The default shared YouTube provider on desktop and Android is `innertube-rs`, pinned to an exact
version and wrapped behind the `MediaProvider` contract (pure in-process client; no downloaded
executable, no external subprocess). Other default providers MUST be identical across platforms
so desktop and Android expose the same feature set; optional providers (e.g. a host-configured
Invidious instance) MUST be off by default, validated, and use the same fallback chain; no
automatic rotation over public instances. On desktop, the app additionally manages a verified
media toolchain (`yt-dlp`, Deno, FFmpeg, rhythm models) in a per-user directory for optional
fallback/SoundCloud use: every download MUST be verified (checksums and/or signatures from an
app-owned signed manifest), installed into isolated versioned directories, smoke-tested, and
atomically activated with the last-known-good version kept for rollback. Updates MUST download
without admin rights, MUST NOT interrupt playback, and MUST be frozen for the duration of a
party. Guests MUST NOT submit arbitrary URLs.

### V. Audio Integrity and Safe Transitions
Always keep the best audio quality available: no lossy re-encoding. Loudness normalization is a
static gain derived from measured integrated loudness with a true-peak guard; dynamic
compression is forbidden. Every start and stop uses a fade (track start, natural end, skip vote,
Host override, pause/resume, party stop, error safety). Beat-aligned cuts and Auto-DJ MAY use a
cached `BeatGrid` (beats, downbeats, BPM) only when confidence gates pass; otherwise they MUST
fall back to timed fades. Auto-DJ decisions MUST be deterministic, explainable, and never block
playback waiting for analysis. Time-stretch/beatmatching is out of scope for the MVP.

### VI. Test-First and Provable Behaviour (NON-NEGOTIABLE)
Domain logic, scheduling, voting, transition planning and DSP automation MUST be testable without
audio hardware, network or UI. Each behaviour change ships with unit, property, contract or
golden-render tests before it is considered done. Cross-language contracts (Rust ↔ TypeScript)
are generated from a versioned schema and covered by contract tests. `party-sim` provides
deterministic scenario simulation. A real-device soak test is a release gate.

### VII. Security and Privacy by Default
No telemetry by default. Logs MUST redact invite tokens, session tokens, signed media URLs and
personal data. Guest pages run under a strict self-only CSP; external artwork is proxied/cached by
the Master; metadata is treated as untrusted input. Sessions are `HttpOnly`, revocable and rate
limited per participant/session. mDNS TXT records and instance names MUST NOT contain secrets.
Remote exposure through a tunnel requires explicit Host consent, a visible indicator and
automatic teardown at party end. Invite tokens live in the URL fragment and are exchanged for a
session; they are never logged.

### VIII. Documentation-First, No Assumptions
Verify library behaviour, versions, licences and platform constraints in official documentation
or source before adopting them; record the source and decision in an ADR when it is
architectural. Pin versions in lockfiles and re-verify at implementation start. Licences and
third-party notices for downloaded tools (e.g. yt-dlp PyInstaller builds, FFmpeg builds, models)
MUST be tracked and surfaced in the app.

## Technology and Architecture Constraints

- **Master app**: Tauri 2 (stable line), Svelte 5 + SvelteKit 3 in static SPA mode, Tailwind CSS
  v4, shadcn-svelte + Bits UI. Default language English.
- **Backend**: Rust workspace (edition 2024 where supported by the pinned toolchain) with
  independent crates: `party-core`, `party-node`, `party-toolchain`, `party-media`,
  `party-audio`, `party-protocol`, `party-server`, `party-sim`. Async runtime: Tokio.
- **Transport**: embedded axum server; LAN uses HTTP + WebSocket, remote access uses OpenTunnel
  (HTTPS + WSS). No libp2p in the MVP. Optional mDNS advertisement (`_partyplayer._tcp.local.`)
  is LAN-only discovery metadata.
- **Storage**: SQLite in WAL mode for party state, plus a bounded local cache for audio,
  artwork and analysis.
- **Platform scope**: desktop Master (Linux, Windows, macOS). No native guest app in the MVP.
- **Frontend/backend boundary**: thin Tauri shell; all domain logic in Rust crates; guest UI
  served by `party-server` from an embedded static build.
- **Observability**: local structured logs and an in-app diagnostics view (Party Doctor) with
  redacted export. No external telemetry.

## Development Workflow and Quality Gates

- **Spec-driven**: use Spec Kit (`specify → plan → tasks → implement → converge`) for every
  feature. Specs, plans, tasks and ADRs are written in English under `specs/` and `docs/`.
- **Git-flow**: `main` holds releases, `develop` integrates features. Work happens on
  `feature/<id>-<slug>` (or `bugfix/*`, `hotfix/*`, `release/*`). Merge with `--no-ff` after CI
  and review; delete merged branches.
- **Parallel work**: independent specs/crates are implemented in separate git worktrees and
  merged to `develop`; worktrees and temporary branches MUST be removed after merge.
- **Commits**: Conventional Commits in English; small, focused commits.
- **Quality gates**: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace`,
  frontend lint/typecheck/tests. CI MUST pass before merge. Audio/DSP changes require offline
  golden-render tests; protocol changes require contract tests.
- **M0 go/no-go**: media extraction success/latency, audio decoding (including Opus) with CPU
  budget, rhythm analysis accuracy/CPU, long-lived WebSocket through OpenTunnel, toolchain
  verification/rollback, mDNS conflict handling, and QR join under 30 seconds. A failed gate
  activates its documented fallback before dependent work proceeds.
- **MVP scope**: the MVP is released as a whole once every validated spec is delivered and the
  real-device soak test passes; no new feature enters the MVP without removing or deferring
  another.

## Governance

This constitution supersedes other practices where they conflict. Amendments require a written
proposal, a version bump following semantic versioning (MAJOR for incompatible redefinitions,
MINOR for new or materially expanded rules, PATCH for clarifications), and approval from the
project owner. Every change, review and release MUST verify compliance with these principles.
Any complexity that violates a principle MUST be justified in an ADR and approved before merge.
The English default, offline guest journey, single-authority model, fairness rules and security
invariants may not be weakened without an explicit amendment.

**Version**: 1.1.0 | **Ratified**: 2026-12-25 | **Last Amended**: 2026-12-25
