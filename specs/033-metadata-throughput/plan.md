# Implementation Plan: Metadata Worker Pool Throughput

**Spec**: [spec.md](spec.md)

## Design

- At `metadata_loop` start, spawn a bounded pool of persistent named worker threads
  (4 on Android/desktop, low priority via `party_analysis::lower_current_thread_priority`)
  each owning a std channel receiver; requests include a Tokio oneshot reply sender.
- Claim metadata batches of 16; dispatch each claimed job round-robin to workers; await all
  replies; pass updates to `CollectionManager::apply_metadata_batch` (batched DB commit
  outside lock); emit delta summary as before.
- Remove the per-batch 10 ms sleep; keep progress throttling and final full snapshot.
- Preserve claim/release error handling if a worker send/reply fails.

## Validation

- `just dev-fmt`, `just check-js`, `just check-clippy`, sequential `just check-all` and
  `just test-all` with `nice -n 19`/`flock`; rebuild signed APK for Fossibot comparison.
