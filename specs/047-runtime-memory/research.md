# Research: Runtime Memory Reduction

## Baseline audit (v0.2.6 running AppImage, user profile)

- Total process-tree PSS at idle: ~582 MiB (RSS sum ~741 MiB), CPU ~1.0 % of one core
  over 30 s, zero block-device I/O, ~8 KiB swap.
- Main contributors: `WebKitWebProcess` 280–335 MiB PSS, Tauri/GTK main process
  188–199 MiB PSS, AppImage runtimes ~31 MiB PSS.
- Application data was small in that profile (0 local library tracks, 73 analyses,
  170 history rows), so the largest win had to come from WebKit/GTK/glibc runtime
  behaviour and avoiding unbounded in-memory analysis retention.

## Isolated runtime-flag experiments

Each variant launched the published v0.2.6 arm64 AppImage with a fresh temporary
`HOME`/`XDG_*` profile (no user data), waited 18 s for idle, and summed `Pss` from
`/proc/<pid>/smaps_rollup` across the Tauri main process, WebKit web/network
processes, and AppImage runtime. Two repetitions were run per variant.

| Variant | Mean total PSS | Delta vs baseline |
|---|---:|---:|
| Baseline | 420.4 MiB | — |
| `WEBKIT_DISABLE_DMABUF_RENDERER=1` | 349.4 MiB | -71.0 MiB |
| `MALLOC_ARENA_MAX=2` | 376.2 MiB | -44.2 MiB |
| `WEBKIT_DISABLE_DMABUF_RENDERER=1` + `MALLOC_ARENA_MAX=2` | 314.4 MiB | -106.0 MiB (-25.2 %) |
| plus `WEBKIT_DISABLE_COMPOSITING_MODE=1` | 302.4 MiB | -118.0 MiB (-28.1 %) |

Decision: adopt **`WEBKIT_DISABLE_DMABUF_RENDERER=1` + `MALLOC_ARENA_MAX=2`**. Disabling
compositing mode only added ~12 MiB in the sample and carries higher rendering/CPU
risk, so it is not adopted. Fresh-profile PSS with the chosen pair is ~314 MiB, and
idle CPU stayed ~0.6 % of one core.

## Implementation notes

- WebKitGTK reads `WEBKIT_DISABLE_DMABUF_RENDERER` when initializing; set it before
  GTK/Tauri/WebKit creation in `run()`.
- glibc reads `MALLOC_ARENA_MAX` at process startup for the main process; setting it
  inside `main()` is too late for the main allocator. The crate forbids `unsafe` code
  (so `set_var`/`mallopt` are unavailable), therefore startup re-execs the current
  executable via safe `std::os::unix::process::CommandExt::exec` with the missing
  defaults added to its environment. This gives the main process and child WebKit
  processes the defaults from their first allocation.
- Only set defaults when the corresponding environment variable is absent or empty;
  preserve explicit non-empty user/packager overrides. Non-Linux startup is unchanged.
- The in-memory `analysis_records` map is unbounded today. Add a bounded cache type
  (cap 128) with recency order, insertion/refresh semantics, and protected
  current/lookahead keys; SQLite/sidecar analysis remains the reload source.

## Implementation validation

- Local validation passed sequentially in the feature worktree: `just check-all`,
  `just test-all`, `just check-docs`; validation and build ran under `nice -n 19` with
  bounded Cargo parallelism and RAM monitoring (peak used ~10.9 GiB of 15.1 GiB).
- Built debug binary (`just build-tauri-debug`, prebuilt web, isolated temporary
  profile, two repetitions) verified the integrated defaults:
  - Built-in defaults: 373.3 MiB total PSS, 1.05 % CPU of one core, 0 disk bytes.
  - Explicit override baseline (`WEBKIT_DISABLE_DMABUF_RENDERER=0`,
    `MALLOC_ARENA_MAX=1000`): 544.0 MiB total PSS, 1.15 % CPU, 0 disk bytes.
  - Reduction: -170.7 MiB (-31.4 %) with the expected env values observed in the
    running Tauri process and WebKit children.
- The release v0.2.6 AppImage flag experiments remain the release-profile reference:
  420.4 -> 314.4 MiB PSS (-106.0 MiB, -25.2 %) for the selected setting pair.
- Added Rust unit tests covering Linux default/override resolution and analysis cache
  bounds, protected current/lookahead records, refresh ordering and clear behavior.
