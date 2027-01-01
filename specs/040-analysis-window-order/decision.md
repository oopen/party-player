# Decision Note: Keep DJ Analysis Window in Exact Up-Next Queue Order

**Date**: 2027-01-01
**Status**: Implemented locally; validation pending

## Context

On v0.2.3 users reported that most tracks in Up next were no longer analyzed or appeared
stuck on demand. Spec 034 intentionally bounds heavy DJ analysis to the current track plus
`ANALYSIS_LOOKAHEAD = 2` queued tracks, but `analysis_candidate_order()` reordered the
pending proposals: it selected the active round first, then sorted later rounds by
`submitted_seq` descending (newest submission first), then remaining proposals, truncating
to three candidates.

`snapshot.pending_proposals` is already ordered by the scheduler in exact playback queue
order (round ascending, playback order within each round). The extra reordering therefore
analyzed later/newer tracks instead of the actual Up next tracks: when the active round had
fewer than two pending proposals (common with two participants) or no pending proposals,
the true next queued tracks stayed on demand and analysis work was spent on tracks farther
down the queue.

## Decision

Build the bounded analysis window as:
1. the current playback (when present);
2. the next `ANALYSIS_LOOKAHEAD` unique proposals from `snapshot.pending_proposals` in the
   exact order exposed by the snapshot.

Remove the active-round/newest-submission reordering and truncate only after preserving
queue order. Spec 034 behavior (current + next 2 queued tracks, everything else On demand)
is unchanged.

## Validation

- Regression test covering multi-round queue order, an empty active round, and queued-only
  windows.
- Bounded sequential `just check-all` / `just test-all` / `just check-docs`.
- Build and install the next signed release on Fossibot; verify the top Up next tracks
  become DJ-ready while tracks beyond the two-track lookahead remain On demand.
