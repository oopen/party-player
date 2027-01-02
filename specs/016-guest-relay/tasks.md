# Tasks: Automatic Private Egress Detection and Consent-Based Audio Fetch Relay

**Spec**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

**Status**: In progress — Phase 1 pure core and Phase 2 detection/consent/panel integration implemented (feature OFF by default; provider probe/offload and native helper pending)

## Phase 0 - Measurement, ADR and decisions (no feature code)

- [ ] T001 Measure real provider behavior with minimal legitimate probes: YouTube/SoundCloud
  CORS/Range/redirect/forbidden-header compatibility from browser and helper on LAN/tunnel,
  IPv4 same-NAT vs different-egress rate limits, IPv6 per-device/prefix behavior, throughput
  and ToS/policy; record results and go/no-go in an ADR (FR-003, FR-004, FR-018).
- [ ] T002 Finalize reviewed provider host allowlist/CSP patterns, detection provider chain
  behavior, helper packaging/signing/trust and pairing design, and Phase 0 decisions in spec
  (FR-001, FR-010, FR-018, Decisions).

## Phase 1 - Pure relay core

- [x] T003 Create `crates/party-relay` workspace crate (document any new stable dependencies
  in `docs/developer/versions.md`) with salted SHA-1 canonical IPv4/IPv6 hashing, optional
  salted IPv6 `/64` prefix hash, JS-compatible test vectors and clearing/redaction rules
  (FR-002, FR-005, FR-018).
- [x] T004 Implement lane/consent/eligibility state machine: per-device/session/party/family
  consent, eligibility requiring different family hash + probe pass + >= 500 kbit/s, decline
  memory, IP-change automatic re-evaluation without re-prompt, pause/reassign/auto-resume,
  shared device quotas; deterministic fake-time tests (FR-002, FR-005, FR-006, FR-013, FR-016).
- [x] T005 Implement canonical signed job/chunk payloads, nonce/expiry/single-use and
  party/relay/provider binding with tamper/replay/wrong-relay/expiry tests (FR-008, FR-012).
- [x] T006 Implement provider domain allowlist and SSRF policy (HTTPS/443 only, no IP
  literals/userinfo/off-allowlist redirects, public-IP-only DNS resolution with pinning, block
  loopback/private/ULA/link-local/CGNAT/multicast/metadata/IPv4-mapped IPv6, DNS rebinding)
  with exhaustive unit tests (FR-011).
- [x] T007 Implement chunk planner/reassembly state with property tests for out-of-order,
  parallel, duplicate, overlapping, missing/failed chunks, no-range whole-file fallback,
  bounded retries and max-size enforcement (FR-009, FR-016).
- [x] T008 Implement relay/provider capability matrix and scheduler/scoring (success rate,
  EWMA RTT/throughput, stability, load, quota, capability mode, IPv4/IPv6 lanes, ephemeral
  egress diversity, provider budgets/cooldowns/`Retry-After`, fallback order relays→other
  relay/family→Master, preemption/current-track fast fallback) with deterministic tests
  (FR-004, FR-013, FR-014, FR-015).
- [x] T009 Implement quota, pause/revoke/metered/low-battery/hidden-tab accounting rules with
  tests for soft/hard caps, concurrency/rate limits and immediate ineligibility (FR-007,
  FR-016).

## Phase 2 - Automatic detection, probe, privacy and consent UI

- [x] T010 Add relay feature config + per-party ephemeral salt to GuestSyncView/session sync
  (non-secret config only; no raw IP/hash in guest payloads) and CSP `connect-src` exact
  allowlist for ipify (`api.ipify.org`, `api64.ipify.org`, `api6.ipify.org`), icanhazip
  (`ipv4.icanhazip.com`, `ipv6.icanhazip.com`), SeeIP (`ipv4.seeip.org/jsonip`,
  `ipv6.seeip.org/jsonip`) plus `'self'`; tests for CSP scope/secret exclusion (FR-001, FR-002,
  FR-008, FR-012).
- [x] T011 Implement guest/screen automatic background IPv4/IPv6 detection (no click) with
  ipify→icanhazip→SeeIP sequential fallback per family, 2–3 s timeouts, invalid/mismatched
  response handling, caching, re-detection on online/visibility/periodic/network change;
  pure-JS canonicalization+SHA-1 salted hash; raw IP never sent/logged (FR-001, FR-002).
- [ ] T012 Implement automatic per-family/provider throughput + capability probe (small real
  provider Range/CORS/206/readable-stream/redirect/forbidden-header check, sustained throughput,
  >= 500 kbit/s default eligibility, RTT/failure state, bandwidth caps, caching/re-probe) with
  browser/helper capability reports and honest unknown states (FR-003, FR-004, FR-007).
  Progress: bounded Range throughput probe exists and is gated by `probe_urls`; URLs remain
  empty until Phase 0 provider CORS/ToS approval, so lanes honestly report `probe_ok=false`.
  Phase 3 job/signature plumbing does not enable probes; Phase 0 approval is still required.
- [x] T013 Implement Master automatic detection orchestration/ephemeral hash comparison (Master
  own egress via same providers, hash-only comparison, in-memory lane state, party-end clearing,
  no raw IP/hash in logs/diagnostics/persistence) with redaction tests (FR-002, FR-005, FR-011,
  FR-018).
- [ ] T014 Add guest/screen eligibility-gated consent UX: privacy disclosure (automatic
  detection calls providers, raw IP stays local, salted hash only, providers see IP when relay
  used), IPv4/IPv6 share toggles, quotas/rate caps, pause/revoke, own usage/status; prompt only
  when eligible, decline remembered, no re-prompt on IP change; screen host consent via Master
  (FR-005, FR-006, FR-007, FR-017).
  Progress: privacy card, automatic detection, family toggles, eligibility-gated prompt,
  decline/pause/resume/revoke and own status implemented; configurable byte/rate quotas and
  screen-specific host consent remain pending.
- [ ] T015 Add Master relay panel and privacy boundary DTOs/events (`party://relays`): per
  client IPv4/IPv6 consent status and measured DL throughput plus opaque operational state
  (capability/active jobs/bytes/failures/cooldown/last heartbeat), host enable/disable/family
  disable/global caps, queue stats; no IP/hash fields displayed or sent; guest payload tests
  exclude host/other-client data (FR-004, FR-005, FR-017).
  Progress: panel, host enable/disable toggle, per-lane consent/throughput/operational DTOs,
  queue stats and no-IP/no-hash boundary implemented; per-family disable and configurable
  global caps remain pending. Phase 3 uploads now update `bytes_relayed` on completion.

## Phase 3 - Browser Audio Fetch Relay and scheduler/fallback

- [ ] T016 Implement signed job issuance for browser audio fetch (allowlisted provider URL/
  range, short TTL, nonce, relay/session binding, re-resolve on expiry/403/410) and job-token
  auth; provider signed URLs/tokens never logged (FR-008, FR-011, FR-012).
  Progress: Master `RelayManager::issue_job` creates HMAC-signed allowlisted jobs behind
  enabled + Phase 0 approval; authenticated `GET /api/relay/job` returns pending jobs only to
  the bound participant; uploads require the signed-job signature token plus session binding;
  signed URLs are never logged. Provider URL resolution/re-resolution on expiry/403/410 remains
  pending with T019.
- [ ] T017 Implement browser Audio Fetch Relay executor: CORS-capability-gated `fetch` with
  `credentials: 'omit'` and Range, `ReadableStream` bounded chunking, `AbortController` cancel/
  preemption, no generic proxy/arbitrary URLs/provider cookies; reconnect/resume behavior (FR-008,
  FR-009, FR-016).
  Progress: guest `relay-executor.ts` polls `/api/relay/job`, validates allowlisted provider URLs
  and expiry, fetches with `credentials: 'omit'` + Range, streams deterministic 256 KiB chunks
  to `/api/relay/upload`, aborts on pause/revoke/decline/hidden/offline/config/member changes,
  and updates usage jobs/bytes. Bounded retry/resume and reconnection behavior remain pending.
- [ ] T018 Add authenticated same-origin `/api/relay/upload` route with deduplicated body:
  larger body limit only for this route, strict job/offset/sequence/replay/rate/byte/session
  validation, `.part` reassembly, content/size/MIME/decode/duration validation rejecting
  previews/truncated/HTML/oversized payloads, atomic cache finalize/cleanup, quotas (FR-009,
  FR-012, FR-016, FR-018).
  Progress: `/api/relay/upload` added behind session auth with a 1 MiB route-specific body
  limit and strict header/job/device/signature-token validation; Master reassembles chunks in
  `.part`, validates sequence/offset/overlap/replay/total size, checks container magic,
  decodes/probes duration and preview mismatch, rejects HTML/oversized payloads, atomically
  renames and cleans parts on failure; missing per-relay/global rate/byte quotas remain pending.
- [ ] T019 Integrate route-aware download/prefetch engine with IPv4/IPv6 lanes and fallback:
  prefer healthy eligible relays for bulk/prefetch, requeue failed lanes to other relay/family
  then Master, current/first-track short relay timeout + fast Master fallback, provider
  cooldown/`Retry-After`/budgets, hidden-tab release, re-resolution/expiry; preserve
  cancellation/cache bounds (FR-013, FR-014, FR-015, FR-016).
  Progress: Master job issuance/upload sink and party-relay scheduler/fallback primitives are
  ready; wiring into `prepare_audio_download`/`fetch_and_play`/`prefetch_loop`, provider URL
  resolution and provider cooldown/re-resolution remain pending.
- [ ] T020 Add deterministic integration tests with fake provider/CORS relay and fake
  chunk/upload endpoint: IPv4/IPv6 lane selection, 500 kbit/s threshold, different-hash
  eligibility, relay→relay/family→Master fallback, provider 429/403 cooldown, chunk
  reassembly/resume/replay/offset validation, timeout/expiry/current-track fallback, no
  provider secrets/logs (FR-013, FR-014, FR-015, FR-016, FR-018).
  Progress: added offline tests for the authenticated job/upload routes (config/session gate,
  header/body limit, disabled rejection) and Master signed-job upload/reassembly/validation
  (out-of-order, replay/overlap/token/binding/offset, HTML/preview rejection, atomic finalize);
  full fake-provider/CORS scheduler/fallback integration remains pending T019.

## Phase 4 - Optional native outbound-only helper

- [ ] T021 Implement optional helper crate/binary pairing/registration with party-scoped
  revocable credentials, outbound-only confidential channel (pinned Master TLS identity or
  tunnel WSS), reconnect/backoff, metered/battery/capability reporting and no listening sockets
  (FR-010, FR-007).
- [ ] T022 Implement helper job execution/verification: signed job/allowlist/expiry/nonce,
  DNS/SSRF pinning, scoped audio fetch and/or opaque TLS exit-node forwarding for allowlisted
  provider host:443, stream IDs/flow control, local quotas/rate caps and immediate revocation/
  cancel (FR-010, FR-011, FR-012, FR-016).
- [ ] T023 Integrate helper lanes with route-aware download engine and failover/fallback;
  end-to-end fake provider/TLS tests; helper never receives provider cookies/paths/plaintext in
  exit-node mode (FR-010, FR-011, FR-014, FR-018).

## Phase 5 - Privacy, docs, validation and approval

- [ ] T024 Add privacy/redaction tests across Rust/JS/helper logs, diagnostics export, error
  messages, guest snapshots/WebSocket and persisted settings for raw IPs, salted hashes,
  tokens, cookies, signatures and signed provider URLs; verify party-end state clearing (FR-002,
  FR-005, FR-012, FR-018).
- [ ] T025 Update architecture/host/developer docs, privacy notice and Spec Kit index for
  automatic detection, salted SHA-1 privacy boundary, 500 kbit/s eligibility, IPv4/IPv6 lanes,
  consent stability across IP changes, browser Audio Fetch Relay, fallback ordering, helper
  optionality and provider policy limits (FR-018).
- [x] T026 Run `just check-rust`, `just test-rust`, `just check-js`, `just test-js`,
  `just check-all`, `just test-all`, `just check-docs`, `just check-versions` and
  `just build-web`; fix failures and add helper crate checks if added (FR-018).
  Local validation passed (bounded sequential checks/tests) and a local debug arm64 APK was
  built at `dist/android/party-player-master_0.2.3_debug_aarch64.apk` using the local arm64
  NDK override; device soak (T027) remains pending.
- [ ] T027 Manual/soak validation in `just dev-native` with desktop + phone(s)/TV: automatic
  detection without click, fallback provider chain, eligibility prompt only when different
  hash + >= 500 kbit/s, IP change without re-prompt, IPv4/IPv6 lane switch, revoke/pause/quotas,
  relay→other relay/family→Master failover, current-track latency unaffected, hidden-tab
  release, provider 429 handling, no IP/hash in Master UI/logs (FR-006, FR-014, FR-017,
  FR-018).
- [ ] T028 Obtain maintainer review of Phase 0 ADR/go-no-go (browser providers, CSP allowlist,
  helper packaging, provider ToS policy) and local visual/soak validation before commit/push
  (FR-018, Risks/Open Decisions).
