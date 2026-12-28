# Tasks: Release Update Checks and Signed Updates

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

- [x] T001 Add release discovery, semver comparison, manifest parsing and trusted URL
      handling in the Master backend.
- [x] T002 Add Tauri commands for update checks, desktop self-update, Android APK update
      and opening release URLs.
- [x] T003 Add update state, daily cache, dismissible banner and Settings → App updates
      UI.
- [x] T004 Configure desktop updater signing and `.sig` staging in the release workflow.
- [x] T005 Generate signed `latest.json` manifests from release assets.
- [x] T006 Implement Android APK download, SHA-256 verification, permission handling and
      system installer plugin.
- [x] T007 Align application and Android versions to `0.1.1` / versionCode `1001`.
- [x] T008 Add offline updater tests and run live release validation.
- [x] T009 Publish `v0.1.1` artifacts with signatures, checksums, SBOM and manifests.
- [x] T010 Document updater security, signing secret names and upgrade caveats.
