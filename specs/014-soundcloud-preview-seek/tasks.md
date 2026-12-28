# Tasks: SoundCloud Preview Filtering and Seek Hardening

**Spec**: [spec.md](spec.md)

- [x] T001 Create Spec Kit bugfix artifacts for SoundCloud preview filtering and seek
  hardening (FR-001..FR-009).
- [x] T002 Reject `snipped` SoundCloud transcodings in candidate ordering/kind detection
  and return a clear preview-only error when no full stream exists (FR-001, FR-002).
- [x] T003 Remove the official SoundCloud preview fallback and return the clear preview
  error for preview-only `/streams` responses (FR-003).
- [x] T004 Validate cached SoundCloud duration from analysis/waveform sidecars and an MP3
  frame scanner; remove invalid preview cache files and sidecars at runtime (FR-004).
- [x] T005 Validate newly downloaded MP3 streams against metadata duration before caching
  (FR-005).
- [x] T006 Prefer measured sidecar durations in app hints/status and waveform fallbacks
  (FR-006).
- [x] T007 Track measured duration in `AudioPlayer`, clamp seeks to it, retry near-end
  failures and sanitize seek error messages (FR-007).
- [x] T008 Add offline regression tests for snipped transcodings, preview cache healing,
  MP3 probing, truncated MP3 seek clamping/clean errors and sidecar duration handling
  (FR-008).
- [x] T009 Update playback developer docs, host guide and FAQ (FR-009).
- [x] T010 Run relevant `just` checks/tests and `just check-docs` (FR-008, FR-009).
- [x] T011 Maintainer approval before commit/push.
