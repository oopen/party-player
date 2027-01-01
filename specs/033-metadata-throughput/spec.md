# Feature Specification: Restore Metadata Throughput with Responsive Worker Pool

**Feature Branch**: `bugfix/033-metadata-throughput`
**Created**: 2026-12-31
**Status**: In progress

## Context

Spec 032 made the UI fluid during 12k-track tag reading by replacing full snapshots with
summary/delta events, but tag probing became very slow on Fossibot because the metadata
loop sequentially spawned a fresh OS thread via `run_low_priority_task` for every file
and used a small DB batch with a per-batch sleep.

## Requirements

- **FR-001**: Metadata probing uses a small persistent pool of dedicated low-priority
  worker threads (bounded concurrency, no shared Tokio blocking-pool priority poisoning,
  no thread creation per track).
- **FR-002**: Keep batched metadata memory/DB application and lightweight summary/delta
  events; increase batch size to reduce transaction count without reintroducing full
  snapshots.
- **FR-003**: Keep UI responsive: worker threads are low priority; events remain small and
  throttled; no per-batch artificial sleep in the hot path.
- **FR-004**: Existing spec 032 validation remains green; update docs/spec-kit and record
  device throughput/UI measurement.

## Success Criteria

- Tag reading rate on Fossibot is materially faster than the sequential thread-per-file
  build while UI remains fluid and playback has no xrun.
