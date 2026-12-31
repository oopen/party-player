# Tasks: Metadata Worker Pool Throughput

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md) | **Status**: Implemented locally; device validation pending

- [x] T001 Replace per-probe thread creation with persistent low-priority metadata worker pool and batch size 16 (`apps/master/src-tauri/src/lib.rs`).
- [x] T002 Update architecture/host-guide/spec-kit docs for bounded worker pool; add convergence notes.
- [ ] T003 Run sequential `just check-all`/`just test-all` and rebuild signed APK for device throughput validation.
