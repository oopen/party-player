# Tasks: Reduce Linux Desktop Runtime Memory

- [x] T001 Implement Linux runtime memory defaults and override-safe helper in `apps/master/src-tauri/src/lib.rs` (WebKit DMA-BUF default, safe early re-exec with glibc/child `MALLOC_ARENA_MAX` default, non-Linux unchanged).
- [x] T002 Add bounded analysis record cache wrapper and protected-key trimming in `apps/master/src-tauri/src/lib.rs`; update `store_analysis_record_memory` to use it and preserve current/lookahead candidates.
- [x] T003 Add Rust unit tests for runtime default/override decisions and analysis cache cap, refresh, protected-key preservation and clear behavior in `apps/master/src-tauri/src/lib.rs`.
- [x] T004 Update developer documentation and `docs/developer/spec-kit.md` with the Linux runtime memory defaults and spec 047 index entry.
- [x] T005 Run sequential project validation (`just check-all`, `just test-all`, `just check-docs`) and fix any failures.
- [x] T006 Build the Linux desktop binary/AppImage through a `justfile` recipe, measure isolated-profile idle PSS/CPU/I/O against explicit override baseline, and record results in `specs/047-runtime-memory/research.md`/decision artifact.
- [x] T007 Finalize spec status, review diff for secrets/local paths/unrelated changes, and commit Conventional Commit on the feature branch.
