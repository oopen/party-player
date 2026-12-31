# Testing and quality checks

Use [`just`](../../justfile) for all checks. Run local test/build commands sequentially.

## Local execution model for agents

- Independent exploration, audits, reviews and edits on disjoint files may run in parallel
  through subagents. Keep file ownership non-overlapping and maximize safe parallelism.
- Subagents do not run builds, tests, clippy, cargo, pnpm, `just` validation/build/test
  recipes or raw build scripts; the lead agent integrates their work and owns local
  validation.
- Local checks/builds/tests are strictly single-flight and low priority: use a shared lock
  file and `nice -n 19`, with bounded Rust parallelism. Never run concurrent cargo
  builds/tests or concurrent test/build commands. Remote CI may run jobs in parallel.

```bash
LOCK_FILE="${TMPDIR:-/tmp}/party-player-validation.lock"
nice -n 19 env CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0 RUST_TEST_THREADS=2 \
  flock "$LOCK_FILE" just check-all
nice -n 19 env CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0 RUST_TEST_THREADS=2 \
  flock "$LOCK_FILE" just test-all
```

On a fresh checkout, run `just build-web` first because `just check-all` validates the
built web outputs. Run `just check-all` first, then `just test-all`, once the relevant
implementation and documentation changes are complete.

## Core commands

```bash
just check-all      # fmt, clippy, JS checks, scripts, funding, docs, versions, workflows, web build, offline tests
just test-all       # Rust + JavaScript tests
just check-rust     # cargo fmt --check + clippy -D warnings
just test-rust      # cargo test --workspace + rodio feature tests
just check-js       # workspace Prettier + svelte-check/tsc across packages and apps
just test-js        # funding Node tests + Vitest suites across workspace apps/packages
just check-web-build # strict CSP/assets/PWA/budgets for Master + Guest/TV outputs
just check-funding  # funding config/supporter snapshots privacy and URL rules
just check-scripts  # bash -n + node --check
just check-docs     # links, forbidden paths, secret patterns
just check-versions
```

Rust recipes automatically source `scripts/host-env.sh` so ALSA metadata resolves even
when `alsa.pc` is not installed system-wide.

## Rust tests

- `cargo test --workspace` runs offline workspace tests, including property tests for
  the fair scheduler, voting and Auto-DJ, guest server contract tests, provider parsing,
  media/cache helpers, updater selection/serialization and embedded guest screen checks.
- `cargo test -p party-audio --features rodio --lib` covers buffered playback, fades,
  DSP automation, decoding and seek behavior with the rodio backend.
- Audio/DSP changes must keep offline golden-render tests deterministic.
- Protocol/serialization changes must keep contract tests green.
- URL parser allowlists, quality metadata bounds/ranking, auto-fill arming/removal and
  SAF URI normalization/matching are covered by offline Rust tests; Android folder
  permission persistence still needs a device check on internal storage and SD card.
- Collection metadata performance (spec 032) has Rust coverage for cursor batch claims,
  batched metadata apply/persistence, stale-claim ignoring and lightweight summary/delta
  DTOs; frontend helper coverage includes summary shallow merge and delta track merge.

### Live/network probes

Network-dependent tests are ignored by default. Run them explicitly and expect longer
runtime:

```bash
just test-rust-live
```

By default this runs the selected network probes: Innertube search/matrix, SoundCloud
anonymous search/download, progressive streaming, LRCLIB lyrics matching, local ONNX
model analysis and the live GitHub release check. Fixture-dependent audio tests such
as the long Opus seek probe are excluded unless you pass an explicit filter.

To target a single ignored test while debugging, pass a test-name filter through the
recipe, for example:

```bash
just test-rust-live innertube_live
```

## JavaScript and frontend checks

`just env-js` installs the pnpm workspace from the frozen lockfile. `just check-js` runs
Prettier and type checking across `packages/shared`, `packages/ui`, `apps/master` and
`apps/guest`; `just test-js` runs Node `node:test` funding tests plus Vitest suites
(shared search/filter/quality-colour/URL-parser/i18n/protocol/helpers, UI primitives/
overlays/axe accessibility/toasts/virtual list/SearchWorkspace/QualityBadge, Guest/TV PWA
helpers, collection summary/delta merge helpers, Master funding/library/quality/shared
helpers). `just build-web`
builds Master + Guest/TV and `just check-web-build` enforces strict CSP/no-inline rules
for Guest/TV, PWA/service-worker integrity and gzip budgets; `just check-all` requires
built outputs, so run `just build-web` before it on a fresh checkout. There is no committed
Playwright browser suite; UI behavior changes should be checked locally with
`just dev-native` and, when practical, manual captures at 320/390/1024/1440 px plus the
manual phone/TV checklist (guest PWA on HTTPS, reduced motion, safe areas).

## CI

The CI workflow runs a docs-only classifier plus a shared web build and fans artifacts
out to the validation jobs:

- **changes** — conservative PR docs-only classifier;
- **web** — `just build-web` once, uploading `master-frontend` and `guest-web` artifacts;
- **rust** — downloads both web artifacts, then `just env-linux-deps`, `just check-rust`,
  `just test-rust` (party-server embeds `build/guest` at compile time);
- **js** — downloads both artifacts and runs `just check-js`, `just test-js`,
  `just check-web-build`, `just check-scripts`, `just check-funding`,
  `just check-versions`, `just check-docs`, `just check-workflows`;
- **tauri** — downloads both artifacts and runs `just build-tauri-debug` with
  `PARTY_PREBUILT_WEB=1`.

CI uses the same recipes as local development. If a check changes, update the
`justfile`, this document and the workflow together.

## Release verification

Before publishing a release locally or in CI:

```bash
just check-versions
just release-verify <suffix> release-assets
```

`check-versions` validates Rust, JavaScript, Tauri, Android and `Cargo.lock` versions.
`release-verify` checks required assets, updater signatures, manifests and SHA-256
checksums.
