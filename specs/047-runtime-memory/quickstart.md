# Quickstart Validation: Runtime Memory

## Automated gates

Run sequentially through the root `justfile` (shared validation lock):

- `just check-all`
- `just test-all`
- `just check-docs`

Focused Rust tests can be run with the repository test recipe filter once compiled,
plus the existing script/workflow checks.

## Runtime measurement

1. Build or use the Linux desktop binary/AppImage with a fresh isolated profile by
   setting `HOME` and `XDG_*_HOME` to temporary directories (never the user profile).
2. Launch with built-in defaults and wait for idle (~18 s).
3. Find processes whose environment references the temporary profile; sum `Pss` from
   `/proc/<pid>/smaps_rollup` for the Tauri, WebKit and AppImage-runtime processes.
4. Repeat with explicit `WEBKIT_DISABLE_DMABUF_RENDERER=0` and
   `MALLOC_ARENA_MAX=1000` to emulate the pre-change baseline on the same binary.
5. Sample CPU ticks and `/proc/<pid>/io` over a 30 s idle window; verify no CPU
   regression and zero block-device I/O.

Expected: fresh-profile total PSS ~314 MiB with defaults vs ~420 MiB baseline
(v0.2.6 release experiments; at least 20 % reduction), user overrides preserved, and
analysis cache stays at or below 128 records.
