# Implementation Plan: Post-v0.2.0 Fixes

**Branch**: `feature/026-post-v020-fixes` | **Spec**: [spec.md](spec.md)

## Technical Context

- Master backend/Tauri: `apps/master/src-tauri/src/{lib.rs,collection.rs,db.rs,android_saf.rs}`, Android Kotlin `apps/master/src-tauri/gen/android/app/src/main/java/app/partyplayer/master/{SafPlugin.kt,MainActivity.kt}` plus new share bridge.
- Media: `crates/party-media/src/{lib.rs,discovery.rs,innertube.rs,soundcloud.rs,soundcloud_anon.rs,provider.rs,lyrics.rs}` for URL parsing/metadata and quality details.
- Shared UI/logic: `packages/shared/src/{search,format,quality}`, `packages/ui/src/lib/components` used by `apps/master`, `apps/guest`, TV.
- Guest server: `crates/party-server/src/{search.rs,http.rs}` for shared DTO parity/resolve URL if exposed.

## Design

1. **Auto-fill state (`lib.rs`)**: Monitor tracks `auto_fill_armed`/`user_playlist_started`; arm only when playback starts from a non-auto-filled user queue; suppress empty-trigger/auto-fill on cold start; attempt fill only when armed or via explicit `request_auto_fill` command. Keep existing suppression/removal rules. UI adds host-only "Add a track automatically" action and clearer "Automatic queue fill" setting copy.
2. **Host label**: Force `host_label = "Host"` on settings load/mutation/apply/snapshot. Remove label edit field from Master Settings; only display name editable. Keep DTO field for compatibility.
3. **URL support**:
   - Pure URL parser in `party-media` for YouTube (`youtube.com/watch`, `youtu.be`, `music.youtube.com`, `shorts`) and SoundCloud (`soundcloud.com/<user>/<track>`, `on.soundcloud.com` with bounded allowlisted redirects).
   - `resolve_music_url` Master command resolves track metadata via existing Innertube/SoundCloud provider metadata paths; Guest optional endpoint via shared provider adapter.
   - Android: `SharePlugin`/`MainActivity` capture `ACTION_SEND` text for cold start and `onNewIntent`; Master command `take_shared_url` returns/clears pending URL; frontend polls on start/focus/visibility and resolves+adds/queues.
   - Desktop: inspect CLI args for supported URL (`take_shared_url`), and add allowlisted `open_external_url` command using OS opener (xdg-open/browser/Android ACTION_VIEW) for UI link action.
   - Shared search detects supported URLs and offers "Open URL"/resolves as a result row.
4. **Shared search**: Add shared search workspace controller/helper in `packages/shared` (search session state, artist selection, suggestions, provider/artist/duration filtering, album grouping, quality resolution callbacks) and shared `SearchWorkspace.svelte`/`SearchResults.svelte` components in `packages/ui` built from existing primitives (`SearchField`, `SearchResultRow`, `Chip`, `QualityBadge`, `VirtualList`). Migrate Guest `SearchTab` and TV artist overlay to the shared workspace; align Master search controls/rows/quality/artist behavior to reuse the same primitives where feasible without destabilizing the large single-page integration. Host-only Remove remains a Master-only action slot.
5. **Quality metadata and color**: Extend Rust/TS `QualityInfo` with `sample_rate_hz`, `bit_depth`, `channels` (serde defaults). Populate from Innertube/SoundCloud stream metadata and local `lofty` audio properties (SQLite migration and DTOs). Add shared deterministic `qualityColorLevel`/`qualityColorClass` + label builder; create `QualityBadge.svelte` with red/orange/yellow/green/neutral tokens (accessible text, contrast), reused by Master/Guest/TV/Sounds. Update quality ranking/tiebreaks with bit depth/sample rate.
6. **Android SAF fix**:
   - `SafPlugin.onPickTreeResult`: take persistable permission with `data.flags` masked to READ/WRITE (ensure READ), verify persistence, return canonical URI.
   - `hasPersistedReadPermission`: accept exact URI or same authority + tree document ID (normalize trailing slash/encoding).
   - Rust `scan_tree`: per-file metadata open failures become non-fatal (filename fallback); only tree/query permission loss reports revoked; distinct error codes/messages.
   - SAF metadata probe also extracts audio quality properties where available; extend TreeDocumentEntry/tracks accordingly or mark unknown.
   - Add focused diagnostics/log points; test local compile and CI Android matrix.

## Validation

- Rust: `just check-rust`, targeted tests, `just test-rust`.
- JS: `just check-js`, `just test-js`, `just build-web`, `just check-web-build`, `just check-docs`.
- Android Kotlin compile/local debug build if environment allows; main release matrix includes all four ABIs.
- Local full `just check-all && just test-all`.
