# Testing and quality checks

Use [`just`](../../justfile) for all checks. Run local test/build commands sequentially.

## Core commands

```bash
just check-all     # fmt, clippy, JS checks, scripts, docs, versions, offline tests
just test-all      # Rust + JavaScript tests
just check-rust    # cargo fmt --check + clippy -D warnings
just test-rust     # cargo test --workspace + rodio feature tests
just check-js      # Prettier check + svelte-check
just test-js       # pnpm workspace tests
just check-scripts # bash -n + node --check
just check-docs    # links, forbidden paths, secret patterns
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
Prettier and Svelte type checking for `apps/master`; `just test-js` runs workspace test
scripts; `just build-web` verifies the production SvelteKit build. There is no committed
Playwright test suite; UI behavior changes should be checked locally with `just dev-native`
and, when practical, ad-hoc Playwright captures at 320/390/1024/1440 px before updating
documentation screenshots.

## CI

The CI workflow runs three jobs:

- **rust** — `just env-linux-deps`, `just build-web`, `just check-rust`,
  `just test-rust`;
- **js** — `just check-js`, `just test-js`, `just build-web`, `just check-scripts`,
  `just check-versions`, `just check-docs`;
- **tauri** — `just env-linux-deps`, `just build-tauri-debug`.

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
