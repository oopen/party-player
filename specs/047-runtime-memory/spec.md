# Feature Specification: Reduce Linux Desktop Runtime Memory

**Feature Branch**: `feature/047-runtime-memory`

**Created**: 2027-01-01

**Status**: Implemented (validated locally)

**Input**: Optimize idle RAM consumption of the Linux AppImage Master app after the
v0.2.6 audit showed ~582 MiB PSS at rest, dominated by WebKitGTK (~335 MiB), the
Tauri/GTK process (~188 MiB), and two AppImage runtimes (~31 MiB).

## User Scenarios & Testing

### User Story 1 - Lower idle memory on Linux desktop (Priority: P1)

A host launches the Linux Master AppImage on a Linux desktop and leaves the party UI
idle in the background. The app uses validated memory-conscious defaults for the
WebKitGTK renderer and glibc allocator, while preserving any explicit environment
overrides chosen by the user or packager. Idle memory drops measurably without
increasing idle CPU, changing audio behaviour, or blocking the UI.

**Why this priority**: WebKit and GTK/glibc runtime allocations dominate the measured
idle footprint and offer the largest immediate gain.

**Independent Test**: Launch the same build in a fresh isolated profile twice, once
with the built-in defaults and once with the overrides disabled, wait for idle, and
compare total PSS across the app process tree plus idle CPU and disk I/O. Verify that
explicit user environment variables are not overwritten.

**Acceptance Scenarios**:

1. **Given** a fresh isolated profile and no memory environment overrides, **When**
   the Linux desktop app reaches idle, **Then** its total PSS is at least 20 % below
   the v0.2.6 baseline (~420 MiB fresh-profile PSS).
2. **Given** `WEBKIT_DISABLE_DMABUF_RENDERER=0` or `MALLOC_ARENA_MAX=4` is set by the
   user, **When** the app starts, **Then** the explicit value is preserved and not
   replaced by the built-in default.
3. **Given** the app is idle for 30 seconds, **When** CPU and disk I/O are sampled,
   **Then** idle CPU is not higher than baseline and block-device I/O remains zero.

---

### User Story 2 - Bound in-memory analysis records on long sessions (Priority: P2)

A host runs a long party with a large library and many analyzed tracks. The in-memory
analysis record cache stays bounded instead of growing with every analyzed track,
while records for the current and lookahead tracks remain available for Auto-DJ and
transition planning. Persisted SQLite/sidecar analysis remains the source of truth so
evicted records can be reloaded when needed.

**Why this priority**: The current analysis map has no size bound and can retain full
beat grids and energy curves for every analyzed track over a long session.

**Independent Test**: Insert more records than the configured cap into the cache,
including protected current/lookahead keys, and assert the cache stays at the cap,
oldest non-protected keys are evicted, protected keys remain, and persisted data is
still accessible.

**Acceptance Scenarios**:

1. **Given** more than the cap of analyzed tracks, **When** new analysis records are
   stored, **Then** the in-memory map never exceeds the cap.
2. **Given** the current or lookahead track is at risk of eviction, **When** the cache
   trims, **Then** those keys are retained.
3. **Given** an evicted track later re-enters the analysis window, **When** it is
   preloaded, **Then** its record is restored from persisted storage.

### Edge Cases

- User sets a non-numeric or zero `MALLOC_ARENA_MAX`; the app must not panic and must
  preserve the user-provided value.
- Re-exec is unavailable or fails (for example `current_exe()` cannot be resolved or
  `exec` returns an error); startup continues normally and logs a diagnostic.
- Analysis cache insertion of an existing key must refresh its recency without
  duplicating entries or exceeding the cap.
- Tests or callers that clear the analysis map must also reset cache ordering state.

## Requirements

### Functional Requirements

- **FR-001 Linux runtime defaults**: On Linux desktop startup, before WebKit/GTK
  initialization, apply `WEBKIT_DISABLE_DMABUF_RENDERER=1` and `MALLOC_ARENA_MAX=2`
  when those variables are not already set. Re-exec the current executable safely with
  those defaults in its environment so glibc reads the allocator limit at process start
  and child WebKit processes inherit both defaults, without using `unsafe` code.
- **FR-002 Override preservation**: Explicit non-empty environment values always win;
  defaults are applied only when the variable is absent. Startup must not panic on
  invalid `MALLOC_ARENA_MAX` values.
- **FR-003 Platform scope**: Runtime defaults apply only to Linux desktop; Windows,
  macOS and Android builds keep current behavior and compile cleanly.
- **FR-004 Bounded analysis cache**: Cap in-memory `TrackAnalysisData` records at a
  fixed maximum (128), evict oldest non-protected records, preserve current/lookahead
  candidate keys, and keep persisted SQLite/sidecar analysis as the reload source.
- **FR-005 Tests and traceability**: Add focused Rust tests for runtime default
  decisions and cache bounding/eviction, document the behavior in developer docs and
  the Spec Kit index, and record measured before/after results under the spec.
- **FR-006 No new dependencies**: Do not add Rust/JS dependencies, network calls,
  secrets, local paths, or `docs/website/` changes.

### Key Entities

- **Linux runtime memory configuration**: Startup defaults for WebKitGTK DMA-BUF
  rendering and glibc allocator arena count, plus user override handling.
- **Analysis record cache**: Bounded in-memory collection of `TrackAnalysisData`
  keyed by `provider:source_id`, with recency order and protected current/lookahead
  keys. Persisted SQLite/sidecar analyses remain canonical.

## Success Criteria

### Measurable Outcomes

- **SC-001**: Fresh-profile idle PSS for the Linux desktop process tree is reduced by at
  least 20 % compared with the v0.2.6 baseline; target from runtime-flag experiments is
  ~25 % (420 MiB to ~314 MiB).
- **SC-002**: Idle CPU does not regress and block-device I/O remains zero during a
  steady idle sample.
- **SC-003**: Explicit user overrides are preserved and covered by tests; non-Linux
  builds and existing analysis behaviour remain intact.
- **SC-004**: `just check-all`, `just test-all`, `just check-docs` and the focused
  runtime measurement pass; measured results and validation commands are recorded in
  the spec artifacts.

## Assumptions

- The primary target is the Linux arm64 AppImage on a Wayland/glibc desktop using
  WebKitGTK 4.1; the same defaults may also help other Linux desktop sessions.
- Disabling the DMA-BUF renderer trades a small amount of GPU rendering path for lower
  memory; the Master UI is a control surface without video playback, and it must still
  render normally under the default Wayland session.
- The analysis cap of 128 is a safety bound for large libraries/long sessions rather
  than the main measured idle-memory win; analyses remain persisted and reloadable.
