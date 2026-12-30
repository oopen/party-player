# Tasks: Post-v0.2.0 Fixes

**Status**: Implemented locally (CI/release matrix and device SAF validation pending)

- [x] T001 Freeze contracts/spec artifacts for auto-fill lifecycle, host label, URL/share, quality fields and SAF fixes.
- [x] T002 Implement auto-fill arming after first user-started playback; no cold-start auto-fill; keep continuous auto-fill while enabled; add `request_auto_fill` command and tests.
- [x] T003 Add host-only manual "Add a track automatically" button and clearer auto-fill settings copy; keep Guest/TV read-only.
- [x] T004 Force Host label permanently to `Host` in settings/snapshots/Guest/TV; remove Master label editing; tests for legacy migration.
- [x] T005 Implement party-media URL parser and Master `resolve_music_url`/`take_shared_url`/`open_external_url` commands with validation and tests.
- [x] T006 Android `ACTION_SEND` share intake (cold start + onNewIntent) and desktop CLI/URL arg handling; frontend URL paste/share resolution UI.
- [x] T007 Extend QualityInfo/quality classification with format/bitrate/bit depth/sample rate/channels across providers, local SQLite/tracks and DTOs.
- [x] T008 Add shared quality color level/label logic and `QualityBadge.svelte` (red/orange/yellow/green/neutral, accessible text) and migrate Master/Guest/TV/Sounds quality labels.
- [x] T009 Extract shared search workspace logic/components and align Guest/TV/Master search parity (artist selection, suggestions, chips, albums, badges, infinite scroll; host Remove slot).
- [x] T010 Fix Android SAF permission persistence matching and non-fatal per-file metadata scan; add diagnostics/error separation and tests.
- [x] T011 Run targeted checks, full validation, build web/CSP, Android matrix validation; update docs/spec convergence.

## Convergence notes

- Auto-fill (`lib.rs`): monitor starts unarmed; only a real non-auto-filled playback arms it; cold-start empty queue emits no auto-fill/queue-empty notification. Once armed, each drain fills one track while enabled. Host-only `request_auto_fill` and UI button "Add a track automatically" work on demand.
- Host identity: `host_label` is forced to `Host` on settings load/save, snapshots and PartyService (legacy custom labels normalize); only display name is edited in Settings; Guest/TV always show the permanent `Host` badge.
- URLs/share: strict YouTube/SoundCloud parser in `party-media`; Master `resolve_music_url`, `take_shared_url` (Android `ACTION_SEND` via `SharePlugin`, desktop CLI args), `open_external_url` (OS opener/xdg-open/default app); search accepts pasted URLs and Guest uses `/api/resolve-url`; URL resolution bypasses the duration filter and shows an Open link action.
- Quality: `QualityInfo` adds sample rate/bit depth/channels; provider and local lofty metadata populate them (SQLite v2 migration); shared `qualityLevel`/`qualityColorClass` red→orange→yellow→green (neutral unknown) powers `QualityBadge` on Master search/Sounds, Guest search and TV/queue surfaces when quality is present.
- Search parity: Guest and TV use shared `SearchWorkspace`/filters/quality/URL helpers in `packages/shared` and `packages/ui`; Master shares the same parser, merge/filter/quality logic and `QualityBadge`/search primitives while retaining its host-specific merged-source selector and lazy quality observer wrapper.
- Android SAF: persistable permission uses picker result flags + robust authority/tree-id matching with session-grant bridge; per-file metadata probe failures keep filename fallback; diagnostics under logcat tag `PartyPlayerSaf`; SAF folder tracks infer container format from filename (bitrate/bit-depth remain unknown until streaming probe is supported).
- Limitations: YouTube/SoundCloud playlists are not expanded (track URLs only); SAF streaming audio analysis/waveform and bit-depth probing remain unavailable; manual device verification on Fossibot F102 internal storage + SD card is still required.
- Validation: `just check-all` and `just test-all` passed locally; `:app:compileUniversalDebugKotlin` passed; local arm64 debug APK `0.2.1` built with the arm64 NDK for device testing (debug-signed, so uninstall the release app before installing it).
