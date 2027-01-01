# Decision Note: Reduce Linux Desktop Runtime Memory

**Date**: 2027-01-01
**Status**: Implemented and validated locally; release publication pending

## Context

The v0.2.6 Linux AppImage audit measured ~582 MiB PSS at rest on the user profile,
dominated by WebKitGTK (~280–335 MiB), the Tauri/GTK process (~188–199 MiB), and two
AppImage runtimes (~31 MiB). The profile had almost no business data (0 local library
tracks), so the primary idle-memory lever was WebKitGTK and glibc runtime behaviour.
Separately, the in-memory `analysis_records` map had no size bound and could retain
full beat grids and energy curves for every analyzed track over a long session.

## Decision

- Apply `WEBKIT_DISABLE_DMABUF_RENDERER=1` and `MALLOC_ARENA_MAX=2` by default on Linux
  desktop startup when the variables are absent or empty. Because the crate forbids
  `unsafe` code, startup safely re-execs the current executable with
  `std::os::unix::process::CommandExt::exec` and the missing defaults in its
  environment; glibc reads the arena limit at process start and WebKit children inherit
  both variables. Explicit non-empty user/packager values are preserved; re-exec
  failure is logged and non-fatal. Non-Linux startup is unchanged.
- Replace the unbounded `analysis_records` map with a bounded cache (128 records,
  insertion-order eviction) that refreshes recency on insert, preserves the current
  playback and analysis lookahead keys, and clears ordering state consistently.
  Persisted SQLite/sidecar analyses remain the source for reloading evicted records.
- Add focused unit tests, document the defaults in `docs/developer/architecture.md`,
  and index spec 047 in `docs/developer/spec-kit.md`.

## Validation

- `just check-all`, `just test-all`, `just check-docs` green, run sequentially with
  `nice -n 19`, bounded Cargo jobs and a 5 s RAM monitor (peak used ~10.9 GiB of
  15.1 GiB, no crash).
- Isolated-profile release AppImage v0.2.6 flag experiments (2 repetitions):
  baseline 420.4 MiB PSS -> `WEBKIT_DISABLE_DMABUF_RENDERER=1` +
  `MALLOC_ARENA_MAX=2` 314.4 MiB PSS (-106.0 MiB, -25.2 %), zero block-device I/O.
- Built debug binary (`just build-tauri-debug` with prebuilt web) isolated-profile
  measurement (2 repetitions): built-in defaults 373.3 MiB total PSS vs explicit
  overrides (`WEBKIT_DISABLE_DMABUF_RENDERER=0`, `MALLOC_ARENA_MAX=1000`) 544.0 MiB
  (-170.7 MiB, -31.4 %); idle CPU 1.05 % vs 1.15 % of one core; zero block-device I/O;
  default/override env values verified in the running process.
- The debug binary has a higher absolute baseline than the release AppImage; the
  release-flag experiments are the reference for the expected release profile (~314 MiB
  fresh-profile PSS).
