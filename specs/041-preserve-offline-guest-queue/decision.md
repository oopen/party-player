# Decision Note: Keep Offline/Departed Guests' Music in Up Next and Focus the Join Name Field

**Date**: 2027-01-01
**Status**: Validated locally (check-all + test-all green); device validation pending release

## Context

Guests were automatically removed from the room after an offline grace period of 15 minutes
(`GuestServerTimings::offline_grace`). Removal called `remove_offline_participant()` and
`FairTurnScheduler::remove_participant()`, which deleted every pending proposal from that
guest and made their music disappear from Up next. Explicit guest leave also deleted their
pending proposals and revoked the session cookie, preventing a return with the same identity.

## Decision

- Offline guests are no longer automatically removed from the room or party. Presence keeps
  showing them as `offline` indefinitely; their session cookie, membership and pending queue
  entries remain intact.
- An explicit `leave_party` removes the guest from the lobby/member list and closes the live
  WebSocket, but preserves their scheduler slot and pending proposals so their music stays in
  Up next. The session record/cookie remains valid so they can rejoin later with the same
  participant identity.
- Returning participants reuse their preserved scheduler slot (`ensure_scheduler_participant`),
  so rejoining never fails with `DuplicateParticipant` and never duplicates or drops queue
  entries.
- Host kick keeps its moderation semantics (removes the participant and their queue, revokes
  the session).
- A QR/invite that lands on the guest name step focuses the name field automatically for
  immediate typing.

## Validation

- `party-node` leave/rejoin unit test covering preserved pending proposals and idempotent
  scheduler rejoin.
- `party-server` integration tests covering offline presence retention, preserved pending
  queue/session after offline grace, explicit leave preserving queue and cookie, and
  reconnect/rejoin with the same participant id.
- Bounded sequential `just check-all` / `just test-all` / `just check-docs`.
