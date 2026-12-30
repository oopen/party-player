# Spec 026: Post-v0.2.0 UX, Search, Quality and SAF Fixes

**Input**: User feedback after testing the v0.2.0 Android APK on a Fossibot F102 (Android 13, internal storage and SD card).

## Requirements

- **FR-001 Auto-fill lifecycle**: Auto-fill MUST NOT add a track on a cold start with an empty queue. It arms when the user first starts playback of a user-provided playlist/queue, and then fills exactly one track when that queue drains while enabled. A host-only explicit action ("Add a track automatically" / `request_auto_fill`) adds one track on demand with clear semantics distinct from Auto-DJ transitions.
- **FR-002 URL support**: Support YouTube and SoundCloud track URLs: paste/resolve in Master search, receive shared URLs on Android (`ACTION_SEND` text/plain) and desktop command-line/`xdg-open` arguments, and safely open external YouTube/SoundCloud links via the OS opener (xdg-open/browser). Reject arbitrary hosts and never trust raw input; resolve metadata through existing providers.
- **FR-003 Fixed Host label**: The Host badge label is permanently `Host` in Master, snapshots, Guest and TV. Only the Master display name is editable. Legacy customized labels are ignored/normalized to `Host`.
- **FR-004 Shared search experience**: Guest search uses the same logic, controls, visual language and interactions as Master search (shared components/controllers): suggestions, provider chips, duration filter, artist suggestion/click/removable filter chip, artist results header, album grouping, clickable artists, Cached/Local badges, colored quality badges, infinite scroll/manual Load more/retry. Host-only actions (e.g. Remove/moderation) are omitted for Guest/TV.
- **FR-005 Color-coded quality labels**: Quality/format labels use a deterministic red → orange → yellow → green scale computed from codec/container, bitrate and (when available) bit depth/sample rate. Lossless/hi-res and high-bitrate streams are green; very low bitrate is red; unknown is neutral. Labels always include accessible text (never color alone) and show format/bitrate/bit depth details. Apply to search results, Sounds/local tracks, TV and other quality surfaces.
- **FR-006 Android SAF reliability**: Fix folder add/rescan on Android 13 internal storage and SD card. Persist URI permissions using granted result flags, compare persisted grants by authority/tree document id, treat per-file metadata failures as non-fatal, and emit accurate errors/diagnostics. The folder must be added without requiring re-authorization.
- **FR-007 Validation & delivery**: Local Rust/JS/tests/builds/CSP checks pass; Android APK compiles; PR to `develop`, main matrix green before release.

## Out of scope (initial pass)

- YouTube/SoundCloud playlist expansion (track URLs first).
- Removing or changing existing Auto-DJ transition semantics.
