# Decision Note: Let Guests Queue Host Local Library Tracks

**Date**: 2027-01-01
**Status**: Validated locally (check-all + test-all green); device validation pending release

## Context

Host local-folder tracks appear in guest search results with the **Local** badge, but the
guest queue button was permanently disabled (`Local only`) and the server rejected
`provider: "local"` submissions as an unsupported media provider. Guests therefore could
not add the host's local tracks even though the Master can resolve them by opaque
`source_id` and play them.

## Decision

- Guests may submit a proposal with `provider: "local"` only when the host search /
  collection adapter confirms that the opaque `source_id` is an available local track
  (`GuestSearchProvider::track_badges("local", source_id)` returns host-verified
  availability). Unknown or unavailable local ids are rejected with
  `local track is unavailable`.
- Host-verified availability and origin (`folder`) still override any guest-supplied
  `cached` / `origin` / `local` claims.
- Guest and shared search UI treat `local` as a queueable provider alongside YouTube and
  SoundCloud; the disabled `Local only` state is removed while the **Local** badge stays
  visible.
- No filesystem path or host-only operation is exposed to guests; playback still resolves
  the local file exclusively on the Master.

## Validation

- Server integration test: unknown local source rejected; host-verified local track queued
  with host-derived availability/origin.
- UI component test: local search result renders an enabled **Queue** action and invokes
  the add callback.
- Sequential `just check-all`, `just test-all`, `just check-docs`.
