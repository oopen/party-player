# Feature Specification: SoundCloud Preview Filtering and Seek Hardening

**Feature Branch**: `bugfix/014-soundcloud-preview-seek`

**Created**: 2026-12-28

**Status**: Implemented

**Input**: Fix SoundCloud 30-second preview snippets being cached and played as full tracks,
leaving metadata that claims the full track duration, and make seeking on truncated audio
clamp to the real duration or fail with a clean error instead of a raw decoder error.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Reject SoundCloud preview-only streams (Priority: P1)

A host queues a SoundCloud track that only exposes a short `snipped` preview transcoding.
Party Player refuses to play or cache the preview as the full track and reports a clear
message that only a preview snippet is available.

**Why this priority**: Playing a 30-second preview while the UI claims a multi-minute track
causes confusing early endings and broken seeks.

### User Story 2 - Heal stale preview cache files (Priority: P1)

An existing cached SoundCloud preview file whose real duration is drastically shorter than
its metadata duration is detected from its waveform/analysis sidecar or MP3 frame probe,
discarded safely and re-resolved, or reported with the preview-only error when no full
stream exists.

**Why this priority**: Hosts already have preview files cached; upgrading must heal them
without manual cache surgery.

### User Story 3 - Seek safely on truncated audio (Priority: P1)

Seeking beyond the real end of a truncated file clamps to the measured duration when known
from waveform/analysis/app metadata, or returns a clean `SeekFailed` message without raw
decoder internals. Playback duration/status stays consistent with the actual audio.

**Why this priority**: Hosts and guests must not see decoder errors or inconsistent
durations when they interact with damaged or truncated audio.

### Edge Cases

- SoundCloud track exposes both full and snipped transcodings: full transcoding is selected.
- SoundCloud track exposes only snipped/encrypted transcodings: clear preview error.
- Cached preview has analysis/waveform sidecar: rejected and removed with its sidecars.
- Cached preview has no sidecar: MP3 frame scan detects the real duration.
- Sidecar `file_size` does not match the audio file: stale sidecar is ignored.
- Seek target exceeds measured duration: clamped near the real end.
- Seek decoder failure on truncated audio: clean bounded `SeekFailed` message.

## Requirements

- **FR-001**: SoundCloud transcodings with `snipped: true` are excluded from candidate
  ordering and stream kind detection, so they are never selected, streamed or cached as
  full tracks. Search results with only preview transcodings are skipped.
- **FR-002**: When a SoundCloud track has no full unencrypted stream and only a preview
  snippet (or no usable stream), resolution fails with a clear user-facing error saying
  only a preview snippet is available and full track playback is not supported.
- **FR-003**: The official SoundCloud OAuth stream resolver never returns
  `preview_mp3_128_url`; preview-only tracks produce the same clear error.
- **FR-004**: Before reusing a cached SoundCloud file, its actual duration from validated
  analysis/waveform sidecars or an MP3 frame scan is compared with its metadata duration.
  Files drastically shorter than expected are treated as invalid previews, removed with
  stale sidecars and re-resolved (or return the clear preview error).
- **FR-005**: Newly downloaded MP3 streams whose real frame duration is drastically shorter
  than SoundCloud metadata fail before the temporary file is promoted into the cache.
- **FR-006**: Cached duration hints prefer the measured duration; waveform fallback
  durations prefer persisted analysis over conflicting metadata.
- **FR-007**: `AudioPlayer` records measured durations from waveform/analysis, updates
  status duration consistently, clamps seeks to the measured duration when present, and
  maps seek decoder failures to a clean bounded `SeekFailed` message without raw Symphonia
  error text. Near-end seek failures retry slightly before the end.
- **FR-008**: Regression tests cover snipped transcoding rejection, preview cache rejection
  and cleanup, MP3 frame duration probing, truncated MP3 seek clamping and clean seek error
  messages without network or user cache dependencies.
- **FR-009**: Developer playback documentation and user-facing FAQ/host guide mention the
  preview-only error and cache healing behavior.

## Success Criteria

- A snipped-only SoundCloud track never downloads or plays a 30-second preview as a full
  track.
- Existing cached SoundCloud previews with mismatched metadata duration are not reused and
  are cleaned at runtime using temp directories in tests.
- Seeking beyond a truncated MP3's real duration never surfaces the raw Symphonia decoder
  error; status duration matches the measured duration.
- Offline Rust tests and documentation checks pass via `just`.
