# Tasks: Sliding Rounds, BPM/Style Ordering & Smart Auto-DJ

- [x] T001 Replace played-count ranking with sliding rounds (1 title/participant/round, newcomer in active round, freed slots on host removal, unlimited pending).
- [x] T002 Add transition-cost ordering (BPM/style/energy/cut) with anchored path ordering and cross-round cascade.
- [x] T003 Add Round separators, BPM/style badges and updated fairness hints in Master Up next.
- [x] T004 Add `party-analysis` crate: Beat This! ONNX + PANNs AudioSet ONNX via rten, DSP fallback, `.analysis.v1` sidecar cache, model download/checksum.
- [x] T005 Add ReccoBeats keyless client (enabled by default, cached, circuit breaker, non-blocking fallback).
- [x] T006 Integrate analysis worker and feature updates into `PartyService` snapshots.
- [x] T007 Add Auto-DJ `Off/Smooth/Smart` settings (Smart default), ReccoBeats toggle persistence, 60s/40% cut limits, intro cut and early outro cut with safe fallback.
- [x] T008 Update tests, docs, Open-source attribution, release build and smoke checks.
