# Phase 0 ADR: Guest Relay Detection, Provider Probing and Rollout Gate

**Date**: 2026-12-31
**Status**: Partially measured; browser provider offload remains OFF (`phase0_approved = false`)

## Context

Spec 016 requires real measurements before enabling browser Audio Fetch Relay for providers
or authorizing provider-host CSP patterns. The relay feature is host-enabled and disabled by
default. Phase 1 pure core (`crates/party-relay`, `packages/shared/src/relay`) is implemented
and test-vectored; this ADR records the Phase 0 gate for the first integration drop.

## Measurements performed (2026-12-31, development host)

Probe scripts used 3 s timeouts and only inspected status, content type and CORS headers.

| Detection endpoint | Reachability | Content type | `Access-Control-Allow-Origin` |
| --- | --- | --- | --- |
| `https://api.ipify.org?format=json` | HTTP 200 | `application/json` | not observed on host probe |
| `https://ipv4.icanhazip.com` | HTTP 200 | `text/plain` | `*` |
| `https://ipv4.seeip.org/jsonip` | HTTP 200 | `application/json` | `*` |
| `https://api64.ipify.org?format=json` | HTTP 200 | `application/json` | not observed on host probe |
| `https://api6.ipify.org?format=json` | HTTP 200 over IPv6 | `application/json` | not observed on host probe |
| `https://ipv6.icanhazip.com` / `https://ipv6.seeip.org/jsonip` | no IPv6 path on this host | — | — |

Raw addresses were discarded and are intentionally not recorded here.

## Decisions

1. **Detection providers** stay exactly as specified (`api.ipify.org`, `api6.ipify.org`,
   `api64.ipify.org`, `ipv4/ipv6.icanhazip.com`, `ipv4/ipv6.seeip.org`). CSP `connect-src`
   allowlists only those exact hosts plus `'self'`/`ws:`/`wss:`.
2. **Feature default OFF**, persisted host opt-in (`relay_enabled = false` by default).
3. **Provider probe URLs remain empty** in this drop (`probe_urls = []`) until a real guest
   browser and helper on LAN/tunnel measure SoundCloud/YouTube CORS, Range/206, redirect and
   forbidden-header behavior. Without provider probe results, lanes report honest
   `probe_ok = false` / throughput 0 and never prompt for consent.
4. **`phase0_approved = false`**: browser Audio Fetch Relay offload/publish of provider CSP
   media hosts is not enabled. The first APK is for detection, privacy boundary, host toggle,
   dev UI and consent-state plumbing only.
5. **Browser-first** remains the target; native helper remains optional Phase 4 and is not
   required for detection/consent or normal playback.
6. **Provider policy gate**: no provider host is allowlisted for CSP `connect-src` until
   measurements and ToS/rate-limit review are recorded here or in a follow-up ADR.

## Pending Phase 0 work before `phase0_approved = true`

- Run the same probes from a real guest browser on LAN and tunnel (IPv4 same-NAT vs IPv6,
  mobile browser hidden-tab behavior).
- Attempt small allowlisted SoundCloud/YouTube media Range/CORS/redirect probes and record
  whether browser mode is viable per provider; document `Retry-After`/429 behavior and budgets.
- Decide helper packaging/signing/pairing if provider incompatibility requires it.
- Update provider CSP allowlist and `probe_urls` only after review.
