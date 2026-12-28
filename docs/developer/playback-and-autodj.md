# Playback, fair queue and Auto-DJ

This document describes the domain rules, media analysis and audio behavior implemented
across `party-core`, `party-node`, `party-media`, `party-analysis` and `party-audio`.

## Fair rounds and queue ordering

- Pending proposals are grouped into monotonic **sliding rounds**.
- A participant has at most one pending/playing title per round; new titles go to the
  earliest round at or after the active round where that participant has no slot.
- A late newcomer enters the active round ahead of already queued future rounds. Host
  removal frees that participant's slot; skipped or failed titles consume their slot.
- Titles inside a round are ordered by transition cost from BPM, style similarity,
  energy and cut cost using an anchored nearest-neighbor + 2-opt path. The first title
  of round `R` matches the last title of round `R-1`; changing a round's last title
  cascades to following rounds. Current playback stays pinned.
- The seeded queue is deterministic for identical inputs and is property-tested in
  `party-core`.

## Skip voting and moderation

- A skip motion targets only the currently playing track instance.
- A guest Skip click is an automatic Yes vote and opens/joins the motion; Keep is No;
  absence counts as Keep. Passing requires a strict majority of eligible online
  participants (`yes > eligible / 2`).
- Each member gets one final vote per track and there is one motion per track. A passed
  skip cancels active downloads without incrementing played count.
- Host Skip is an immediate override; host queue removal and guest moderation are
  audited. History records outcomes (`completed`, `skipped_by_vote`,
  `skipped_by_host`, `failed`) and like counts.
- Presence uses live WebSocket activity; disconnected guests become offline immediately
  and leave the presence list after a 60-second grace period without losing their
  session or queued titles.

## Local analysis pipeline

`party-analysis` analyzes downloaded audio on background lanes (2 desktop / 1 Android):

1. **Fast DSP partial** — energy, intro/outro levels, RMS/peak dBFS, fallback BPM,
   chroma/key (Krumhansl) and Camelot codes.
2. **Beat This! ONNX** — 20-second intro/outro windows for beats, downbeats, tempo and
   confidence. BPM is octave-normalized for display (for example 75 -> 150 with 75 kept
   as alternate); transition matching tries half/double candidates.
3. **PANNs MobileNetV2 AudioSet ONNX** — distributed 5-second style windows for tags,
   categories and vocal-presence score.
4. **Optional ReccoBeats enrichment** — keyless catalog metadata, cached and
   failure-tolerant; can be disabled in Settings.

Models are downloaded with SHA-256 verification and warmed at startup. Analysis is
bounded-memory and decodes only intro/outro/style windows for long tracks. Sidecars
(schema v2) are validated, cached next to audio and mirrored in app data so cache
eviction does not lose analysis. Long analyses are not killed by a fixed short timeout;
progress stages are exposed to the UI and a watchdog/retry prevents stuck jobs.

## Audio engine and transitions

- Playback uses a persistent cpal/rodio output device with producer-thread buffered PCM
  decoding and prebuffering; no decode work runs on the real-time audio callback.
- Opus/WebM is decoded in pure Rust (`symphonia` + `opus-decoder` with a local vendored
  shift-overflow fix); AAC/M4A is supported through the fallback path. Fades and
  automation are pure Rust and offline-testable.
- Track start fades in (1.5 s default) and stops/ends fade out (2.0 s, minimum 150 ms
  safety fade). Static per-track gain matching uses analysis RMS/peak data. No dynamic
  compression or time-stretch is used.
- `AudioPlayer` supports pause/resume, volume, progress and non-blocking latest-wins
  seeking. Starting a new seek cancels the previous one; a backend timeout maps to a
  clear seek error instead of blocking the UI.

### Auto-DJ profiles

- **Off** — full tracks with standard fades.
- **Smooth** — fades and crossfades only.
- **Smart** (default) — chooses the best feasible transition from analysis.

The Director evaluates transition styles with BPM drift, harmonic Camelot compatibility,
vocal-overlap gates and available analysis:

- fade out/in (always available fallback);
- beat-aligned fade;
- bar-aligned crossfade;
- bass-swap crossfade (low-shelf around 200 Hz);
- filter fade (outgoing low-pass + incoming high-pass);
- downbeat cut;
- long blend (8/16 bars when BPM drift is tiny);
- echo out on the dual-deck engine.

Each decision includes the chosen style and reasons. Missing, stale or low-confidence
analysis, or a missing next track, falls back cleanly to a timed fade. The upcoming plan
is exposed through `party://insights` and can be overridden per handoff in the UI.
Active transitions remain seekable; seeking cancels the mix, promotes/seeks the
appropriate deck and replans from the new position.

## Prefetch, streaming and waveform

- A prefetch worker runs independently of playback state, prioritizing current startup
  and then pending tracks in queue order across rounds.
- Playback can start from a growing download file when the container supports streaming;
  incomplete tracks report `seekable=false` until the complete file is relinked.
- Orphaned partial downloads are removed at startup; audio cache is pruned to 2 GiB.
- Waveform peaks are computed off the UI thread with a timeout and linear fallback.
  Sidecars (`version`, `file_size`, `duration_secs`, `peaks`) are validated and
  regenerated when stale. Decoded duration feeds back when a container lacks duration.
- Active Auto-DJ phases are marked on the waveform.

## Lyrics

Lyrics come from LRCLIB (keyless, cached locally and attributed). Matching verifies
title overlap, artist similarity when known and hard duration gates (15 s with a known
artist, 5 s with exact-title evidence otherwise) to reject unrelated results. Synced LRC
lyrics highlight/auto-scroll and support click-to-seek; timestamped empty lines are
preserved as instrumental break markers (`♪`). Plain lyrics are shown as fallback; the
cache version is `v3` and keys include the resolved artist.

## Platform integration

- **Linux:** MPRIS2 media controls via `souvlaki` (pure-Rust zbus backend), skipped
  non-fatally when no D-Bus session is available.
- **Android:** foreground media-playback service with MediaStyle notification,
  MediaSession, audio focus, partial wake lock and notification permission.
- **Desktop/mobile UI:** compact sticky Now Playing dock, full-screen player, responsive
  mobile layout, waveform, queue/history panels and keyboard shortcuts.

## Known constraints

- No time-stretch or beatmatching.
- No lossy re-encoding; static gain only.
- Apple builds and native Chromecast/DLNA are out of scope.
- Local file and managed toolchain features remain experimental/developer-facing.
