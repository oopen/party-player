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

`party-analysis` analyzes downloaded audio on one background lane (desktop and Android):

1. **Fast DSP partial** — energy, intro/outro levels, RMS/peak dBFS, fallback BPM,
   chroma/key (Krumhansl), Camelot codes and a full-track normalized energy curve at
   ~2 Hz (capped at 4096 points).
2. **Beat This! ONNX** — 20-second intro/outro windows for beats, downbeats, tempo and
   confidence. BPM is octave-normalized for display (for example 75 -> 150 with 75 kept
   as alternate); transition matching tries half/double candidates.
3. **PANNs MobileNetV2 AudioSet ONNX** — distributed 5-second style windows for tags,
   categories and vocal-presence score.
4. **Optional ReccoBeats enrichment** — keyless catalog metadata, cached and
   failure-tolerant; can be disabled in Settings.

### Cue refinement and legacy sidecars

`party_analysis::dsp::refine_cue_secs` derives intro and outro cues from the full-track
2 Hz energy curve combined with the retained head/tail windows. It looks for a sustained
musical body relative to a robust reference energy and a quiet/sustained edge, so long
intros/outros beyond the 20-second windows (up to `min(60 s, 40%)` for intros and
`min(90 s, 50%)` for outros) can be detected while flat, noisy or ambiguous curves keep
the existing hints or return `None`. When a beat grid exists, cue timestamps are snapped
to the nearest downbeat; without a grid they are not trusted for downbeat handoffs.
Cue confidence is derived from analysis/grid confidence and downbeat quantization, and
old sidecars without energy curves or cues still parse and fall back to conservative
behavior.

The Master converts persisted records in memory via `analysis_record_to_track`: a valid
persisted `outro_cue_secs`/`intro_cue_secs` remains canonical, while legacy records with
an `energy_curve` are refined deterministically at runtime using the same
`refine_cue_secs` helper. This never rewrites sidecars, triggers reanalysis or changes
the sidecar schema; sidecars without usable energy/cue data keep `None`. Cue timestamps
are validated as finite, positive and within the track duration, and confidence is low
when the cue is not downbeat-quantized so the Director can reject it.

Models are downloaded with SHA-256 verification and warmed at startup. Analysis is
bounded-memory and decodes only intro/outro/style windows for long tracks. Sidecars
(schema v2) are validated, cached next to provider audio and mirrored in app data so
cache eviction does not lose analysis. Only completed local-model records are mirrored;
cancelled or DSP/ReccoBeats-only fallbacks stay ephemeral and remain retryable, and a
cancelled pass never writes final sidecars. Local tracks from Sounds are analyzed with
a cache-only sidecar policy: only
`<app-data>/analysis/local-<source_id>.analysis.v1` is written, never files inside the
host's music folders. Results are also persisted in `collection.json`, and reanalysis
forces a fresh pass regardless of cached sidecars. Long analyses are not killed by a
fixed short timeout; progress stages are exposed to the UI and a watchdog/retry prevents
stuck jobs.

Under CPU pressure, local inference stays bounded: Beat This!/PANNs run in a dedicated
Rayon pool capped at two worker threads on desktop and one on Android, analysis lanes are
single-slot, and analysis/waveform/collection threads lower only their own OS priority
(nice +10 on Linux/Android) so playback decoding, the audio callback and the UI keep
normal priority. Dev/test builds optimize the `rten`/ONNX analysis crates via Cargo
`profile.dev.package` overrides alongside the audio path, avoiding unoptimized
inference that otherwise consumes every core for minutes per track. Set
`PARTY_ANALYSIS_TIMINGS=1` to log decode/DSP/rhythm/style/metadata stage durations.

## Local library playback

Sounds lists cached provider audio and registered user folders in one host-only UI.
Queueing either source creates a normal party proposal. Local tracks use
`provider = "local"` and an opaque `source_id`; playback resolves the host file from the
collection index, while the guest snapshot/history contains no filesystem path. Local
files play through the same controller, waveform, gain matching, lyrics lookup, history
and Auto-DJ transitions as provider tracks; a missing file fails cleanly and advances
the queue. Local collection jobs share the analysis lanes after queue candidates and the
active-playback lane budget.

## Audio engine and transitions

- Playback uses a persistent cpal/rodio output device with producer-thread buffered PCM
  decoding and prebuffering; no decode work runs on the real-time audio callback. The
  producer waits for about one second of PCM before starting and then maintains a deeper
  (~3 s) bounded decode-ahead window to absorb scheduler jitter and I/O stalls.
- Dev/test builds keep the audio decoding and mixing crates optimized through Cargo
  `profile.dev.package` overrides. Unoptimized Opus/Symphonia/rodio code can fall below
  real time on ARM SBCs and cause periodic silence even when the system CPU is otherwise
  idle; release builds remain fully optimized.
- Opus/WebM is decoded in pure Rust (`symphonia` + `opus-decoder` with a local vendored
  shift-overflow fix); AAC/M4A is supported through the fallback path. Fades and
  automation are pure Rust and offline-testable.
- Track start fades in (1.5 s default) and stops/ends fade out (2.0 s, minimum 150 ms
  safety fade). Static per-track gain matching uses analysis RMS/peak data. No dynamic
  compression or time-stretch is used.
- `AudioPlayer` supports pause/resume, volume, progress and non-blocking latest-wins
  seeking. Starting a new seek cancels the previous one; a backend timeout maps to a
  clear seek error instead of blocking the UI. When waveform/analysis has measured the
  real decoded duration, status and seeks use that duration over conflicting container or
  metadata durations; seeks past a truncated file's real end clamp near the end or return
  a clean `SeekFailed` message without exposing raw decoder internals.

### Auto-DJ profiles

- **Off** — full tracks with standard fades (Fade out/in only).
- **Smooth** — fades and plain crossfades only; unchanged cut limits, styles and cue
  behavior.
- **Smart** (default) — chooses the best feasible transition from analysis, including
  cue-aware early intro/outro cuts and outro-aligned handoffs.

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

**Smart cut rules and cue-aware selection.** For Smart only, the Director resolves these
named limits from the outgoing/incoming durations (invalid or non-finite settings keep
their documented defaults):

- Smart outro cut limit: `min(90 s, 50% of outgoing duration)`.
- Smart intro cut limit: `min(60 s, 40% of incoming duration)` (matches the existing
  `smart_intro_cut_secs` path and `AutoDjDirector::intro_cut_secs`).
- Minimum-play guard: outgoing handoffs must satisfy
  `handoff >= min(duration, max(90 s, 55% of duration))`; tracks with no room under the
  guard get no Smart early outro cut and fall back safely.

When Smart has a trusted `outro_cue` (finite, positive, within duration, confidence at
least `min_intro_cue_confidence`/`DEFAULT_MIN_OUTRO_CUE_CONFIDENCE` = 0.80, snapped within
0.05 s of an outgoing downbeat) and the outgoing grid passes the configured confidence
gate, all downbeat-anchored styles (beat-aligned fade, crossfade/bass-swap/filter-sweep
crossfades, downbeat cut, Echo out and long blend when feasible) target the valid
downbeat closest to the cue within one outgoing bar. Candidates must satisfy the
minimum-play guard, Smart cut limit, overlap/effect/energy gates and quantization, with
preference for at/just before the cue and deterministic tie-breaks. The phrase-boundary
bonus only breaks distance ties inside the cue tolerance window; it cannot pull the
handoff to a later phrase boundary near the end of the track. Echo out keeps its existing
2-beat overlap, one-beat delay, feedback and wet-mix parameters and starts on the
cue-aligned outgoing downbeat rather than near track end. Decision reasons report the
cue target/confidence, chosen handoff and early cut.

**Fallback and legacy behavior.** If the outro cue is missing, invalid, low-confidence,
not downbeat-quantized, or the outgoing grid fails its confidence gate, Smart falls back
to the legacy downbeat selection within the existing 60 s / 40% limits (or the plain
timed fade) without inventing an aggressive cut. If a trusted cue has no valid downbeat
inside the cue window plus Smart limits/min-play guard, fallback selection is guarded by
the minimum-play duration; if nothing remains, the style is unavailable and the Director
falls back to a safe timed fade. Smooth and Off ignore Smart outro cues and keep their
existing decisions and defaults.

**Future-only handoffs, seek and replan.** `AutoDjDirector::plan` remains pure and
deterministic. `plan_with_options_at_position` optionally accepts the current outgoing
position and keeps planned mix starts strictly in the future: past cue/downbeat windows
are skipped in favor of the next valid future downbeat within constraints or a
future-safe timed fade. The Master clears plans on seek/queue/profile changes and checks
the attach window before starting a transition: if the mix start or end has already
passed, it never attaches mid-transition or late; it replans from the current position
(next valid downbeat or safe fade) and otherwise falls back to normal track completion.
Active transitions remain seekable; seeking cancels the mix, promotes/seeks the
appropriate deck and replans from the new position.

Each decision includes the chosen style and reasons. Missing, stale or low-confidence
analysis, or a missing next track, falls back cleanly to a timed fade. The upcoming plan
is exposed through `party://insights` and can be overridden per handoff in the UI.

## Rich DSP effects, mix modes, loudness and preloading

- **Styles:** the Director exposes ten deterministic transitions: `fade_out_in`,
  `beat_aligned_fade`, `crossfade_bar_aligned`, `bass_swap_crossfade`,
  `filter_sweep_crossfade`, `downbeat_cut`, `long_blend`, `echo_out`, `reverb_blend` and
  `riser_build`. Smart still falls back to a timed fade when analysis/grids are missing or
  incompatible.
- **Mix modes:** Smart runs in `balanced` (default, conservative effect gates) or `bold`
  (prefers higher-impact recipes when musical/energy/safety gates pass). The mode is
  persisted in `AppSettings.mix_mode` and selectable in the Master Transition sheet.
- **Effects/render:** preallocated bounded delay (mono and ping-pong), reverb, soft
  saturation, deterministic riser, bass-swap low shelf and resonant logarithmic
  low/high-pass sweeps are scheduled on a sample-clocked dual-deck renderer. Offline
  render is bit-identical across repeats/versions and covered by golden tests and RT
  memory bounds.
- **Loudness and limiting:** streaming EBU R128 integrated loudness + true-peak metering
  feeds a pure gain plan with cached per-track keys and deterministic lookahead limiting
  that keeps quiet material transparent.
- **Preloading/caching:** the next track preload handle is single-active, bounded by
  duration/bytes and cancellable/replaceable; planned mixes and curve caches are bounded
  and invalidated by analysis/settings/version changes.

## Prefetch, streaming and waveform

- A prefetch worker runs independently of playback state, prioritizing current startup
  and then pending tracks in queue order across rounds.
- Playback can start from a growing download file when the container supports streaming;
  incomplete tracks report `seekable=false` until the complete file is relinked.
- Orphaned partial downloads are removed at startup; audio cache is pruned to 2 GiB.
- Waveform peaks are computed off the UI thread on a low-priority background thread
  with a timeout and linear fallback. Sidecars (`version`, `file_size`, `duration_secs`,
  `peaks`) are validated and regenerated when stale. Decoded duration feeds back into
  active playback duration/seek clamping, including when a container header is wrong.
- Active Auto-DJ phases are marked on the waveform.
- SoundCloud preview snippets are never treated as full tracks: `snipped` transcodings
  and the official provider's `preview_mp3_128_url` are rejected with a clear preview-only
  error when no full stream exists. Cached SoundCloud files are checked against validated
  analysis/waveform sidecar durations and an MP3 frame scan; a file drastically shorter
  than its metadata duration is treated as a stale preview, removed with its sidecars and
  re-resolved. Freshly downloaded MP3 streams get the same real-frame-duration check
  before promotion into the cache.

## Lyrics

Lyrics come from LRCLIB (keyless, cached locally and attributed). Matching verifies
title overlap, artist similarity when known and hard duration gates (15 s with a known
artist, 5 s with exact-title evidence otherwise) to reject unrelated results. Synced LRC
lyrics highlight/auto-scroll and support click-to-seek; timestamped empty lines are
preserved as instrumental break markers (`♪`). Plain lyrics are shown as fallback; the
cache version is `v3` and keys include the resolved artist.

## Platform integration

- **Linux:** MPRIS2 media controls via `souvlaki` (pure-Rust zbus backend), skipped
  non-fatally when no D-Bus session is available; Next triggers the same vote-skip flow as
  the UI.
- **Android:** foreground media-playback service with Media3 `MediaSession`/notification,
  progress throttling, play/pause/Next-vote actions, headset/Bluetooth controls, audio
  focus, partial wake lock and notification permission.
- **Desktop/mobile UI:** compact sticky Now Playing dock, full-screen player, responsive
  mobile layout, waveform, queue/history panels and keyboard shortcuts.

## Known constraints

- No time-stretch or beatmatching.
- No lossy re-encoding; static gain only.
- Apple builds and native Chromecast/DLNA are out of scope.
- Managed toolchain features remain experimental/developer-facing; local music folders
  are supported on the Master desktop through **Sounds** (files are never copied/modified).
