# Implementation Plan: Automatic Private Egress Detection and Consent-Based Audio Fetch Relay

**Branch**: `feature/016-guest-relay` | **Date**: 2026-12-28 |
**Spec**: [spec.md](spec.md)

## Technical Context

- Proposed new workspace crate `crates/party-relay`: pure, network-free logic for salted
  SHA-1 canonical IP hashing (test vectors shared with JS/helper), lane/consent model,
  eligibility/probe state, provider capability matrix, signed job/chunk payloads,
  allowlist/SSRF policy, chunk planning/reassembly, scheduler/EWMA scoring, circuit breakers,
  quotas and transient egress records. Add stable dependencies to `docs/developer/versions.md`
  if any new crate is introduced.
- `crates/party-media`: existing provider resolution/download boundaries extended with a
  route-agnostic audio fetch interface, provider capability metadata (CORS/Range/headers
  profile), bounded chunk/whole-file validation, size/type/integrity checks and decode/duration
  validation preserving the SoundCloud preview/truncation guards.
- `crates/party-server`: guest-facing egress detection/probe configuration endpoint or sync
  fields (party salt, provider endpoints, thresholds), consent/status reporting, chunk upload
  endpoint `/api/relay/upload` for browser Audio Fetch Relay, helper control channel endpoint,
  per-party relay credential issuance/revocation and strict auth/rate/body limits. Guest
  listener exposes no host/admin routes; never trusts loopback/`Host`/forwarding headers.
  Current self-only CSP is extended only with exact detection hosts (`api.ipify.org`,
  `api64.ipify.org`, `api6.ipify.org`, `ipv4.icanhazip.com`, `ipv6.icanhazip.com`,
  `ipv4.seeip.org`, `ipv6.seeip.org`) and reviewed provider media host patterns; no broad
  `https:` allowance.
- Master backend (`apps/master/src-tauri/src/lib.rs`): feature flag/policy, automatic detection
  orchestration and per-party ephemeral salt, hashed egress comparison only, throughput/probe
  scheduling, consent state store (device/session/party/family), relay lane registry, download
  engine route selection integrated with `fetch_and_play`, `prepare_audio_download`, prefetch
  loop, provider download paths, host caps/disable, DTOs/events `party://relays` and
  `party://downloads`. Logs/diagnostics redact raw IPs/hashes/tokens/provider signed URLs.
- Master frontend: `apps/master/src/lib/api.ts` DTOs/events/commands; relay panel showing only
  per-family consent + measured DL throughput plus opaque operational state (eligible/proposed/
  accepted/refused/paused/cooldown, capability mode, jobs, bytes, failures, last heartbeat),
  host caps/enable-disable and queue stats; no IP/hash fields exist in DTOs.
- Guest/screen UI (`crates/party-server/src/guest/index.html`, `screen.html`): automatic
  background IPv4/IPv6 detection and small throughput/CORS/Range probe with no click; local pure
  JS SHA-1 + canonicalization (WebCrypto unavailable on LAN HTTP), salted hash only to Master;
  privacy disclosure; eligibility-gated consent card with IPv4/IPv6 toggles, quotas, pause/
  revoke, own usage/status; browser Audio Fetch Relay fetch/stream upload; optional
  `navigator.connection`/Battery hints; screen participates via host enablement after detection.
- Optional native helper: outbound-only crate/binary with party-scoped pairing/revocable
  credential, capability/metered/battery reporting, signed job verification, allowlist/SSRF/DNS
  pinning, scoped audio fetch and/or opaque TLS exit-node forwarding, quotas/kill switch, no
  inbound sockets.
- Crypto/protocol: reuse `serde`, `sha2`, `hex`, `getrandom`, existing TLS/HTTP stack; if HMAC
  or helper TLS needs a new stable crate, pin/document it. Salted SHA-1: random per-party salt
  + SHA-1 over canonical `family:ip` input, computed in pure JS (guest) and Rust (Master/helper).
  Job signing uses HMAC/ed25519 or equivalent stable audited primitive from implementation
  phase; provider signed URLs/tokens are never logged.

## Design

1. **Pure relay core (`crates/party-relay`)**
   - Privacy-hash module: canonical IPv4/IPv6 text normalization, salted SHA-1 of `family:ip`,
     optional salted `/64` prefix hash for IPv6 scheduling awareness, JS/Rust shared test
     vectors. Only family/hash/throughput/consent cross guest→Master; Master computes own hashes.
   - Lane/consent state machine: per device/session/party/family consent (none/prompted/
     accepted/declined/revoked), eligibility (`hash != master_hash`, probe pass, throughput >=
     500 kbit/s, not paused/metered), IP-change handling (re-evaluate under existing consent, no
     re-prompt; pause/reassign/auto-resume), shared device quotas across IPv4/IPv6 lanes.
   - Job model: job id, party/instance, provider/source, allowlisted URL/destination, byte
     range/chunk index/total, max bytes, expiry, single-use nonce, relay/session binding,
     signature envelope and canonical verification tests (tamper/replay/wrong-relay/expiry).
   - Allowlist/SSRF policy: provider domain patterns, HTTPS/443 only, reject userinfo/IP literals/
     non-allowlisted redirects; block loopback/private/ULA/link-local/CGNAT/multicast/
     unspecified/documentation/cloud metadata and IPv4-mapped IPv6 before/after DNS resolution
     with rebinding-safe pinning/SNI checks; tests for IPv6 edge cases.
   - Chunk planner/reassembler: expected length→byte ranges, assigned/completed/failed/retried
     chunks, duplicate/overlap/missing/out-of-order validation, bounded retries, no-range
     whole-file fallback, max-size enforcement, streaming ordered finalization.
   - Scheduler: hard filters (consent/family/eligibility/provider capability/throughput >=
     500 kbit/s/quota/metered/breaker); score success rate, EWMA RTT/throughput/stability,
     active load, quota remaining, capability mode and ephemeral egress diversity; per-lane and
     per-provider circuit breakers/cooldowns/`Retry-After` budgets; deterministic fake-time
     tests for fallback ordering (relays → other relay/family → Master), preemption and
     current-track fast fallback.
   - Quota accounting: per-device shared bytes/rate/concurrency caps, host global caps,
     precise accounting and immediate pause/revoke transitions.

2. **Automatic detection, probe and privacy (no-click)**
   - When host enables the relay feature, guest/screen session sync receives party ephemeral
     salt, relay config, provider probe targets/host allowlist, 500 kbit/s threshold and
     detection provider list. Client automatically:
     1. queries detection providers per family in order: ipify (`api.ipify.org`,
        `api6.ipify.org`, `api64.ipify.org`) → icanhazip (`ipv4.icanhazip.com`,
        `ipv6.icanhazip.com`) → SeeIP (`ipv4.seeip.org/jsonip`, `ipv6.seeip.org/jsonip`),
        sequential fallback on timeout/error/invalid/mismatched family; 2–3 s per request;
     2. canonicalizes + computes salted SHA-1 locally, discards raw IP, sends only family +
        salted hash + probe stats/consent state;
     3. automatically runs a small bandwidth/capability probe per family and provider (Range/
        CORS/readability/redirect check + sustained throughput/RTT/failure) when provider media
        exists/track context allows; caches results, bandwidth-capped; no click; failures never
        block party UI/playback.
   - Master computes its own salted hashes via same provider chain (or configured egress) and
     compares only hashes; stores ephemeral lane records in memory only and clears at party
     end/disconnect. No raw IP/hash in logs, diagnostics, persisted files, guest broadcasts or
     Master UI. Detection results may be cross-checked across providers (disagreement marks
     lane unstable).
   - Re-detection triggers: session start, `online`, visibility resume, periodic refresh,
     network/interface change; IP change re-runs hash/probe under existing consent with no
     re-prompt. If lane becomes same-as-Master or throughput < 500 kbit/s → ineligible/pause
     and reassign jobs; auto-resume if eligible later.
   - Probe details: browser capability probe checks `fetch` with `Range`, 206/readable stream,
     CORS headers (`Access-Control-Allow-Origin`; readable `Content-Length`/`Content-Range` when
     exposed), redirect allowlist, and forbidden-header/cookie independence; provider-specific
     matrix (YouTube/SoundCloud). Native helper reports raw-socket/capability/metered/battery.
     If all detection/probes fail, lanes show unknown/disabled but playback remains unaffected.

3. **Consent UX and Master/guest privacy UI**
   - Guest UI: transparent privacy notice (automatic ipify/icanhazip/SeeIP detection, raw IP
     never sent, salted hash only, providers see IP only when relay used); eligibility-gated
     prompt only once per device/session/party when a family lane is eligible; IPv4/IPv6 family
     toggles, quotas/bandwidth caps, pause/revoke, own bytes/status; decline remembered; no
     re-prompt on IP changes; screen host consent/enablement via Master (screen itself still
     auto-detects/probes).
   - Master relay panel DTOs deliberately omit raw IP/hash fields: only IPv4 consent status,
     IPv6 consent status, per-family DL throughput, capability mode and opaque operational
     state. Host can disable per-relay, per-family or all sharing and set global caps; no IPs
     persisted; queue stats live via `party://relays`/`party://downloads`.

4. **Browser Audio Fetch Relay transport**
   - Eligible consented browser lanes register job capability. Master creates signed job with
     allowlisted provider media URL/range (fresh TTL; re-resolve on expiry/403/410) and opens a
     short-lived job token for `/api/relay/upload`.
   - Browser job executor: `fetch(url, { credentials: 'omit', headers: Range, redirect follow
     validated by response.url/probe })`, reads `ReadableStream`, sends ordered bounded chunks
     via authenticated same-origin upload (HTTP POST/streaming or WebSocket binary) with job id/
     sequence/offset; uses `AbortController` on cancel/preemption; never holds whole file in
     RAM; never accepts arbitrary URLs/headers/cookies; CSP allowlists only detection + reviewed
     provider hosts + `'self'`.
   - Upload endpoint: dedicated `/api/relay/upload` route with larger body limit only there,
     strict session/job-token authorization, per-relay/global rate/byte quotas, replay/offset/
     order checks; Master reassembles in `.part`, validates size/ranges/MIME/container/decode
     duration vs metadata (preview/truncated rejection), atomically renames to cache, cleans
     failures; chunk transport resumes/retries cleanly. If CORS/headers/range probe fails for a
     provider, browser mode stays disabled for that provider and helper/Master fallback is used.

5. **Optional native outbound-only helper**
   - Pairing/registration with party-scoped revocable credential over confidential outbound-only
     channel (pinned Master TLS identity or tunnel WSS); reconnect/backoff; no listening socket.
   - Supports scoped audio fetch relay and opaque TLS exit-node forwarding for allowlisted
     provider host:443 where browser restrictions apply; helper validates signed jobs, expiry/
     nonce, allowlist and DNS/SSRF checks, enforces local byte/rate/concurrency caps and
     revocation; never receives provider cookies/paths/plaintext beyond opaque TLS records in
     exit-node mode. Packaging/signing/trust decided in Phase 0.

6. **Download engine, IPv4/IPv6 lanes and scheduling**
   - Route-aware `DownloadEngine` with routes Master direct, browser Audio Fetch Relay, native
     helper (fetch/exit-node); provider resolution remains Master-owned. Each client exposes up
     to two lanes (IPv4/IPv6) with shared consent/quota/device identity and per-provider
     capability, throughput/RTT EWMA; only lanes with different family hash + probe pass +
     >= 500 kbit/s + consent are eligible.
   - For bulk/prefetch/cache fills, prefer healthy eligible relay lanes (score), then other
     relay/family candidates, then Master; current/first-track startup attempts best relay with
     short timeout and fast Master fallback (or hedged Master fetch) and never waits on discovery
     or consent. Preempt prefetch when current-track work arrives; cancel/requeue on hidden tabs,
     opt-out, revocation or IP-change ineligibility; provider URL expiry triggers re-resolution;
     429/403/timeouts trip per-lane and per-provider cooldown/backoff/budgets and fail over.
   - Chunked range fetch/reassembly; no-range providers use one candidate (relay or Master).
     Preserve existing cancellation, partial cleanup and cache bounds.

7. **Security, provider policy and validation**
   - Phase 0 real CORS/Range/throughput/IPv4/IPv6 probes for YouTube/SoundCloud from guest
     browser + helper on LAN/tunnel; record provider behavior/ToS/rate-limit policy and
     browser-mode go/no-go; keep feature host-enabled default off until approved.
   - Tests: JS/Rust salted SHA-1 test vectors, canonicalization, provider fallback order,
     eligible-only prompts, no re-prompt on IP change, 500 kbit/s threshold, IPv4/IPv6 lanes,
     provider capability matrix, fallback order, job signing/replay/expiry, allowlist/SSRF/DNS
     rebinding, streaming upload/offset/replay/resume/abort, content/decode/preview rejection,
     quotas/circuit breakers/provider budgets, UI/DTO no-IP/no-hash and log/diagnostic redaction.
     Integration tests with fake provider/CORS relay/TLS server; manual dev-native multi-device
     soak (LAN IPv4 same NAT, IPv6, tunnel, mobile/tab background).

## Phased Delivery

1. **Phase 0 — Measurement/ADR**: real provider CORS/Range/redirect/header and IPv4/IPv6/prefix
   throughput/rate-limit behavior; ToS/policy review; decide reviewed provider host allowlist,
   helper packaging/trust, browser-mode go/no-go; default feature gate remains off.
2. **Phase 1 — Pure core**: `party-relay` salted hashing/canonicalization test vectors,
   lane/consent/eligibility/IP-change state machine, job signing, allowlist/SSRF, chunking,
   scheduler/scoring/circuit breakers/provider budgets, quotas.
3. **Phase 2 — Automatic detection, probe and privacy UI**: provider fallback chain, CSP exact
   allowlist, local JS SHA-1 hash, automatic per-family/provider probe, ephemeral Master hashes,
   eligibility-gated consent UI, Master relay panel (consent IPv4/IPv6 + DL only + operational
   state), host feature flag/caps; no offload yet.
4. **Phase 3 — Browser Audio Fetch Relay**: signed jobs, provider capability gating, streaming
   fetch/upload route `/api/relay/upload`, chunk reassembly/validation/atomic cache, fallback
   ordering IPv4/IPv6 lanes → other relays → Master, provider cooldown, current-track fast
   fallback, quotas/revocation/preemption.
5. **Phase 4 — Native helper optional**: pairing/outbound channel, exit-node/scoped fetch,
   allowlist/SSRF/DNS pinning, revocation/limits, integration with route-aware download engine.
6. **Phase 5 — Soak/tuning/docs**: multi-device LAN IPv4/IPv6/tunnel soak, failover/revocation/
   background-tab/network-change tests, privacy/redaction audit, docs/privacy notices and
   release gates.

## Validation

- `just check-rust`, `just test-rust`, `just check-js`, `just test-js`, `just check-all`,
  `just test-all`, `just check-docs`, `just check-versions`, `just build-web` (and helper
  crate checks if added).
- Unit/property tests: hash cross-language vectors, provider chain fallback, canonicalization,
  consent state/no-reprompt on IP change, eligibility threshold (500 kbit/s), IPv4/IPv6 lanes,
  scheduler/scoring/diversity/fallback, circuit breakers/Retry-After/provider budgets, job
  signing/replay/expiry, allowlist/SSRF/DNS rebinding, chunk/reassembly/streaming upload,
  content validation/preview rejection, quotas/redaction.
- Integration tests without external network: local fake provider/CORS relay + fake native
  helper/TLS server; browser upload auth/body/rate limits; CSP checks; host/guest authorization
  boundaries; no IP/hash in DTOs/logs/diagnostics/persistence.
- Manual/soak in `just dev-native` with desktop + phone(s)/TV: automatic detection without
  click, eligibility prompt once, IP change without re-prompt, revoke/pause/quotas, IPv4/IPv6
  lane switching, relay→relay/family→Master fallback, current-track latency unaffected,
  background-tab release, provider 429 cooldown.
- Phase 0 provider measurement/ToS decision recorded before enabling relay/provider offload.

## Risks and Open Decisions

- Browser CORS/CSP compatibility for YouTube/SoundCloud media is unproven until Phase 0; CSP
  host patterns and forbidden-header/provider-cookie cases must be validated. If no provider
  passes, browser mode is disabled for it and helper/Master handle playback.
- Pure-JS SHA-1/canonicalization must match Rust/helper exactly and avoid raw-IP leaks; WebCrypto
  unavailable on LAN HTTP. Salted IPv4 SHA-1 remains theoretically brute-forceable by Master
  (which knows salt); privacy requirement is no raw IP/hash in UI/logs/storage/guest payloads.
- Provider ToS/rate-limit behavior and multi-IP/multi-family fetching need policy review and
  budgets; feature default-off until approved.
- Native helper packaging/signing/pairing/platform support unresolved; mobile helper deferred.
- Hidden/mobile browser throttling and IP/network changes make lanes intermittent; state
  machine/fallback must degrade cleanly without playback impact.
- Streaming upload and chunk reassembly add attack surface; strict body/rate/order/auth/job
  validation and decode checks are mandatory.
