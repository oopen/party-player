# Tasks: Party Screen Layout, Master Moderation Vote, Cached Build System & Mobile Targets

- [ ] T001 Party screen: wrap `Now playing` + `Scan to join` in left column; move invite under hero as compact horizontal strip; make `Up next` full-height right column; verify TV/mobile layouts and existing tests.
- [ ] T002 Master Skip vote: add `request_skip_vote`/host-vote flow mirroring guest `request_skip` (open motion + Yes, cast Yes when open, graceful closed/grace errors), update dock/expanded/`S` button states and vote UI; add Keep if enabled.
- [ ] T003 Master moderation: split direct force-skip into explicit `moderate_skip_current`/Remove action with confirmation dialog and audit; keep it distinct from vote Skip.
- [ ] T004 Cargo unification: move `apps/master/src-tauri` into root workspace, remove duplicate workspace/lockfile, pin `rust-toolchain.toml` to 1.101.0, update Tauri paths/scripts/tests.
- [ ] T005 Native dev bootstrap: `scripts/host-env.sh` (cached ALSA sysroot or package detection) + `scripts/dev-native.sh`; document host incremental dev as primary workflow.
- [ ] T006 Cached container build: add pinned `Containerfile` builder image and named Podman volumes (cargo registry/git, rustup, pnpm store, sccache, target, node_modules); update release/dev container scripts; verify warm rebuilds without redownload/full recompile.
- [ ] T007 Android scaffolding: complete local `$HOME/Android/Sdk` (cmdline-tools, platform-tools, platforms, build-tools), JDK 21 LTS cache, use existing NDK path, `tauri android init`, commit `gen/android`, gate desktop-only code, `scripts/build-android-apk.sh` (debug + optional release keystore), output `dist/android` + SHA256.
- [ ] T008 iOS scaffolding/CI preparation: `tauri ios init` on macOS/CI, commit `gen/ios`, Info.plist essentials, macOS simulator build + conditional signed IPA job.
- [ ] T009 GitHub Actions: update `ci.yml` with pinned toolchains, apt deps, Rust/pnpm caches, Tauri checks; add release matrix desktop Linux x64/arm64, Windows x64, macOS x64/arm64, Android APK/AAB, iOS simulator/conditional IPA; upload artifacts/checksums.
- [ ] T010 AGPL/license/release hygiene: add AGPL-3.0-or-later LICENSE, third-party notices, source links, pinned image/toolchains, checksums/SBOM instructions; document secrets.
- [ ] T011 Verification: layout checks, Master vote/override tests, full Rust/JS/Tauri suites, local APK build/inspect, matrix validation, documentation/handoff/release checks.
