# Decision Note: Move SAF Tree Scan Batches Off the Android Main Thread

**Date**: 2026-12-31
**Status**: Implemented locally; device validation pending

## Context

Fossibot validation of spec 034 triggered an Android ANR while rescanning the SD-card
folder (10 908 files). The ANR trace showed the main thread blocked inside
`SafPlugin.scanTree` / `buildScanBatch` calling `ContentResolver.query` for SAF document
trees. The same rescan produced repeated `Choreographer: Skipped ... frames` stalls for
~34 seconds before the input timeout.

## Decision

Run each SAF scan batch on a dedicated single-thread daemon executor
(`party-saf-scan`) and resolve the Tauri `Invoke` back on the Android UI thread. Session
lookup/creation and map access remain synchronized; session state is mutated only by the
single scan thread in Rust-requested sequential batches. Unexpected batch failures are
returned as a provider error batch instead of leaving the Rust scan loop waiting.

## Validation

- `just check-all` / `just test-all` (bounded, sequential)
- Android release build via Release matrix
- Fossibot: rescan a large SD-card folder while scrolling/tapping the UI; expect no
  ANR, bounded/no Choreographer stalls, and the activity bar remaining interactive.
