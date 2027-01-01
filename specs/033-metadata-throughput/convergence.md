# Convergence Notes: Metadata Worker Pool Throughput

**Status**: Implemented locally; device throughput validation pending.

- The metadata loop now owns a persistent pool of 4 named low-priority worker threads
  (`party-metadata-0..3`) with std mpsc request channels and Tokio oneshot replies. No OS
  thread is created per track.
- Metadata claims are applied in batches of 16 without the old per-batch 10 ms sleep, while
  keeping the spec 032 lightweight summary and metadata-delta events.
- Per-probe timeout (9 s), worker replacement and filename-fallback completion were added
  under [spec 034](../034-analysis-model-and-controls/spec.md) so one unreadable or hanging
  file cannot stall the batch queue.
- Tag reading remains independent of playback (continues while playing or paused) and now
  exposes Pause/Resume/Stop controls from the activity bar.
- Validation: `just check-js` passed after the UI/API changes; full `check-all`/`test-all`
  and signed APK throughput measurement are tracked in spec 034 T011/T012.
