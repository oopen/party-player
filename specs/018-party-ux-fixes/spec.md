# Feature Specification: Party UX Fixes and Search Reliability

**Feature Branch**: `feature/018-party-ux-fixes`

**Created**: 2026-12-28

**Status**: Implemented locally (CI and release matrix pending)

**Input**: Fix user-reported Master/guest/party-screen UX issues and the Android release
build regression before the next release tag: automatic search pagination on scroll
everywhere, cached/local badges on search results, leave-party keeping current playback,
skip-vote broadcast notifications, duplicate guest search submissions, clearer party
screen HUD labels, and Android folder-picker compilation.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Scroll loads more search results automatically (Priority: P1)

On Master and guest searches, scrolling near the end of loaded results automatically
requests the next page without requiring a click, with loading/error/retry handling and
no duplicate requests.

### User Story 2 - Search results identify cached and local music (Priority: P1)

Search result rows and suggestions in Master and guest surfaces show a clear **Cached**
badge for already cached audio and a **Local** badge for local-folder tracks, without
changing provider/queue behavior.

### User Story 3 - Leaving the party does not stop the music (Priority: P1)

When a guest explicitly leaves (and when offline grace removes them), their queue slot is
released and membership/session ends as before, but the currently playing track keeps
playing if it belonged to that guest.

### User Story 4 - Everyone is notified when a skip vote opens (Priority: P1)

When a guest opens a skip vote, connected guests receive a small notification naming the
requester and asking whether they also want to skip, with quick Skip/Keep actions; the
notification fires once per motion and survives reconnects without replay noise.

### User Story 5 - Guest search Enter never errors with "search already in progress" (Priority: P1)

Pressing Enter/typing a new guest search while a previous search or page load is in flight
cancels or queues the previous work and starts the latest query cleanly, never exposing
"a search is already in progress".

### User Story 6 - Party screen HUD labels are understandable (Priority: P2)

The party screen top status labels clearly explain network/tunnel availability and local
time/date instead of ambiguous "Internet ready" wording.

### User Story 7 - Android release build compiles (Priority: P1)

The Android release APK build compiles with the desktop-only folder picker properly gated
and the rquickjs Android bindgen dependency pinned, while desktop keeps native multi-folder
selection.

## Requirements

- **FR-001 Infinite search scroll**: Master and guest search auto-load next pages via
  scroll/intersection observers with request deduplication, retry after errors, and a
  manual fallback button/sentinel.
- **FR-002 Result badges**: Add cached/local metadata where needed and render clear
  Cached/Local badges in Master search results, Master suggestions/collection results, and
  guest search/suggestion surfaces.
- **FR-003 Leave keeps playback**: Explicit guest leave and offline-grace removal release
  membership/queue turn slot without clearing current playback owned by that participant.
- **FR-004 Skip broadcast**: Skip-vote opening exposes requester display name and triggers
  one guest-facing notification/toast with Skip/Keep actions on connected guests; Master
  notification wording includes requester where available; party screen may surface a
  compact skip indicator without duplicate noise.
- **FR-005 Guest search retry/cancel**: Guest search submission serializes/cancels
  in-flight page/search requests and retries instead of surfacing the server's 429
  "already in progress" message on normal Enter presses.
- **FR-006 Party screen HUD**: Network pill uses unambiguous remote/LAN wording with
  title/aria explanation; clock/date display remains clear and accessible.
- **FR-007 Android build**: `pick_collection_folders` compiles on Android with a clear
  unsupported/fallback path; Android rquickjs 0.14 bindgen pin and Cargo.lock remain valid.
- **FR-008 Validation**: Unit/integration tests updated for search/pagination, badges,
  leave playback, skip notification payload/UI, and Android-compilable cfg paths; `just
  check-all`, `just test-all`, `just build-web`, `just check-docs` pass.

## Decisions and Assumptions

- Auto-load uses existing cursor APIs; no provider API changes beyond cached metadata.
- Skip notifications are transient UI notifications; Master durable notifications remain
  event-bus based.
- No new dependencies are required.
- All work ships together in the next tag after CI and build matrix are green.
