# Feature Specification: Automatic Private Egress Detection and Consent-Based Audio Fetch Relay

**Feature Branch**: `feature/016-guest-relay`

**Created**: 2026-12-28

**Status**: In progress — pure core, detection/consent panel and Phase 3 job/upload/executor transport implemented behind OFF default (Phase 0 provider approval, download engine integration and native helper pending)

**Input**: Automatically detect each guest and party-screen device's IPv4/IPv6 egress
capabilities and download throughput, compare only salted SHA-1 egress hashes with the Master,
and—only when a lane has a different egress and acceptable throughput (>= 500 kbit/s)—propose
that the guest explicitly share its connection as an **Audio Fetch Relay**. Browser devices
fetch only signed, allowlisted audio URLs/ranges (not a generic HTTP/SOCKS proxy) and stream the
bytes back to the Master; an optional native helper covers providers that reject browser CORS
or forbidden headers. The scheduler distributes downloads to healthy relays first and falls back
to other relays/families, then the Master, using IPv4 and IPv6 as independent lanes when
available.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Detect network capabilities automatically and privately (Priority: P1)

As soon as a guest or party screen has an active session (when the host has enabled the relay
feature), its browser automatically detects its IPv4 and IPv6 public egress addresses using a
fallback chain of IP-echo providers and measures download throughput with a small provider/CORS
probe. No guest click is required to start detection. Raw addresses stay local; the client
computes a salted SHA-1 hash per family and sends only `family`, salted hash, measured
throughput, and consent state to the Master. Detection failures never block party features.

**Why this priority**: The relay scheduler needs truthful per-family egress and throughput data,
while IP addresses are personal data and must not be exposed or persisted.

### User Story 2 - Consent only when a lane is useful, without repeated prompts (Priority: P1)

A guest/screen is prompted to share its connection **only if** a lane is eligible: its salted
egress hash differs from the Master's hash for that family, its probe succeeds, and its measured
download throughput is at least 500 kbit/s. The short consent prompt explains that music
providers will see the device's IP address and that relayed audio uses its bandwidth; the guest
can enable IPv4 and/or IPv6 sharing, set quotas, pause, or revoke at any time. Once given,
consent is remembered for the device/session for the rest of the party. If the device's IP
changes, detection/hash/probe re-run automatically under the same consent; there is **no new
consent prompt**. If the lane becomes ineligible (same hash as Master or throughput below the
threshold), it pauses and active jobs move elsewhere; if it becomes eligible again, it resumes
without asking again.

**Why this priority**: Consent is required to use a guest's connection, but repeated prompts on
normal mobile IP changes would be noisy and break long downloads.

### User Story 3 - Use browser guests as scoped Audio Fetch Relays (Priority: P1)

For provider media endpoints that are readable from a browser (CORS and CSP allowlisted, normal
range GET without forbidden headers or provider cookies), a consented guest browser fetches
only the exact signed audio URL/range supplied for a Master job, streams received bytes in
bounded chunks to a Master-authenticated same-origin upload endpoint, and never exposes a
generic proxy/CONNECT/SOCKS surface. A real capability probe determines whether a provider is
compatible; if CORS/headers/range checks fail, the lane/provider is marked browser-ineligible.

**Why this priority**: Most guests have only a browser; scoped audio retrieval lets compatible
providers benefit from guest egress without pretending a browser is a generic proxy.

### User Story 4 - Fall back through relays and IPv4/IPv6 lanes before the Master (Priority: P1)

Each consented device can expose up to two independent lanes (IPv4 and IPv6) when both pass
the hash/throughput probe. Healthy, consented, eligible relay lanes are preferred for audio
downloads/prefetch; failures, 429/403, URL expiry or slow lanes trigger cooldown and fallback to
another healthy lane/guest/family, then finally to the Master. Current/first-track startup uses
a short relay timeout and fast Master fallback so playback is never delayed. When available,
IPv6 provides a second egress path per client, subject to provider/CORS/IPv6 support.

**Why this priority**: Guest relays should relieve Master/provider pressure without degrading
playback reliability or provider rate limits.

### User Story 5 - Keep the Master UI and logs private (Priority: P1)

In the Master host UI, egress privacy data is limited to whether each client consented to share
IPv4 and/or IPv6 and its measured download throughput (plus operational relay state such as
active jobs/bytes/failures). Raw IP addresses and salted hashes are never displayed, logged,
persisted, exported, or included in guest snapshots/WebSocket payloads. Guests see only their
own detection/consent/quota state and usage.

**Why this priority**: The host needs enough state to manage the relay safely without creating
an IP-address database or leaking network identity to other guests.

### User Story 6 - Keep relay jobs scoped, validated and revocable (Priority: P1)

Every fetch job is short-lived, signed/scoped to one party, relay, provider and byte range, and
built only by the Master from resolved provider media. Relays never receive arbitrary URLs,
provider cookies/account secrets or inbound sockets; Master validates size, ranges, content
type, audio decoding/duration and atomic cache write before use. Guest opt-out, host disable,
session revoke and party end stop scheduling and cancel streams immediately.

**Why this priority**: Relay endpoints and guest devices must not become an open proxy, SSRF
vector, provider-credential leak or corrupted-cache injection path.

## Technical Reality and Constraints (Normative)

- **Browser guests are not generic HTTP/SOCKS proxies, but they can be Audio Fetch Relays.**
  Browser pages cannot listen for inbound sockets, open raw TCP/UDP connections or implement
  CONNECT/SOCKS. However, they can `fetch()` a specific allowlisted audio URL/range when the
  provider permits CORS and the guest CSP allows it, stream the bytes with `ReadableStream`, and
  upload bounded chunks over an authenticated same-origin endpoint. Browser mode is limited to
  capability-probed CORS-compatible endpoints and never accepts arbitrary destinations. If the
  provider requires forbidden browser headers, cookies/session secrets, non-CORS responses, or
  redirects outside the allowlist, browser mode is ineligible for that provider.
- **Optional native helper covers the rest.** A native outbound-only helper/companion can
  perform scoped audio fetch relay and/or opaque TLS exit-node forwarding for allowlisted
  provider host:443 destinations when browser restrictions make a provider unusable. It is
  optional, never auto-installed, never opens an inbound listening socket, and is never required
  for normal playback.
- **Detection is automatic; sharing is explicit.** When the host enables the relay feature,
  IPv4/IPv6 detection and the throughput probe run automatically in the background on every
  active guest/screen session without a user click. Only **using** a connection for relay jobs
  requires explicit per-device consent after eligibility is proven.
- **Local NAT/IPv6 reality.** Local Wi-Fi guests normally share the Master's public IPv4 NAT and
  are therefore ineligible on IPv4 (same hash). IPv6 may give each client a different global
  address and a second lane, but providers may rate-limit by /64, /56, ASN or account; benefit
  must be measured per provider, not assumed.
- **Provider policy and ToS.** This feature distributes legitimate download load and respects
  provider limits; it is not for evading paywalls, DRM, account bans or provider terms. Honor
  `Retry-After`/429/403, keep per-provider budgets, and keep the feature host-enabled and
  default-off in releases until Phase 0 policy/CORS measurement approves it.

## Requirements

### Automatic detection, privacy and throughput

- **FR-001 Automatic IPv4/IPv6 detection**: When the relay feature is enabled for the party,
  each guest/screen automatically detects its public IPv4 and IPv6 egress on session start and
  on meaningful network changes (`online`, visibility resume, periodic refresh, detected IP
  change) without any user click. Providers are queried per family in fallback order:
  1. ipify: `https://api.ipify.org?format=json` (IPv4), `https://api6.ipify.org?format=json`
     (IPv6), with `https://api64.ipify.org?format=json` as auto fallback;
  2. icanhazip: `https://ipv4.icanhazip.com` / `https://ipv6.icanhazip.com`;
  3. SeeIP: `https://ipv4.seeip.org/jsonip` / `https://ipv6.seeip.org/jsonip`.
  Each request has a short timeout (2–3 s), results are cached in memory per party/session, and
  the next provider is tried only on failure/invalid/mismatched-family response. A family with
  no reachable provider is reported as unavailable; detection failure never blocks playback.
- **FR-002 Privacy-preserving hash comparison**: Raw IP values stay only in the client/helper
  memory long enough to canonicalize and hash; only a per-party salted SHA-1 digest per family
  is transmitted to the Master. The ephemeral random party salt is shared through the
  authenticated session/sync path; hash input includes canonicalized IP text and family
  (`ipv4`/`ipv6`). Because LAN HTTP is not a secure context, the guest page must include a pure
  JS SHA-1 implementation (with Rust/helper test vectors matching JS). The Master computes its
  own salted hashes the same way and compares only hashes. Raw IPs and hashes are never logged,
  persisted, exported in diagnostics, put in guest snapshots/WS broadcasts, or displayed; all
  are cleared at party end/disconnect. An optional salted `/64` IPv6 prefix hash may be used
  internally for provider rate-limit awareness without exposing addresses.
- **FR-003 Automatic throughput and capability probe**: Automatically measure each family lane
  with a small real provider/media range probe (signed allowlisted URL or Master-provided probe
  target following provider capability rules) and report sustained download throughput, RTT and
  failure state. Minimum eligible download throughput is **500 kbit/s sustained** (default,
  configurable). Probe checks CORS readability, HTTP Range/206 support, redirects, readable
  content length/type as available, and that no forbidden headers/cookies are required. Probes
  are bandwidth-capped, cached, re-run after network changes/periodically, and must not delay
  playback.
- **FR-004 Per-provider capability matrix**: Provider/capability results are tracked per lane
  and per provider/provider family (YouTube, SoundCloud), because a browser lane may pass for
  one provider and fail for another. Capability state records browser-mode eligibility,
  native-helper eligibility, IPv4/IPv6 reachability, throughput and RTT; no IP/hash is shown in
  UI.

### Consent and controls

- **FR-005 Eligibility-gated explicit consent**: Never prompt or share before eligibility.
  Prompt a guest/screen only when at least one family lane has a hash different from the
  Master's same-family hash, a passing provider probe and throughput >= 500 kbit/s (and not
  paused/metered/low-battery). The prompt offers explicit consent for sharing IPv4 and/or IPv6
  and explains that providers will see the device's IP address and that audio bytes use its
  bandwidth; a decline is remembered for the party and not repeatedly prompted. Party screens
  are host-owned: detection is automatic, but sharing requires host enablement/consent for that
  screen device. Sharing is never enabled automatically.
- **FR-006 Stable consent across IP changes**: Consent is bound to the device/session for the
  party (per enabled family), not to an IP value. If the IP changes mid-party, detection, hash
  comparison and throughput probe re-run automatically under the existing consent with **no new
  consent request**. If the new lane is still different and >= 500 kbit/s it stays/resumes
  active; if identical to Master or below threshold it is paused/ineligible and active jobs are
  reassigned; if it becomes eligible again later it is reused without re-prompting. Explicit
  pause/revoke always disables immediately and cancels/releases in-flight jobs.
- **FR-007 Quotas and automatic pause**: Guest-configured and host-configured byte/bandwidth/
  concurrency quotas are enforced per device and shared across IPv4/IPv6 lanes; the guest sees
  its own relayed bytes/quota/status and can pause/revoke at any time. Automatic pause applies
  when save-data/metered/low-battery signals are available and report such state; hidden/
  background tabs release new work without counting as failure. Hosts can disable a relay, a
  family lane, or all relay sharing and set global caps.

### Relay architecture and protocol

- **FR-008 Browser Audio Fetch Relay**: In browser mode, the Master creates a signed,
  short-lived, single-use/nonce-protected job bound to party/instance, relay/session, provider,
  allowlisted URL/range, expected max bytes and expiry. The browser fetches only that
  allowlisted audio URL/range with credentials omitted, reads the body as a stream and uploads
  bounded ordered chunks to an authenticated same-origin Master endpoint with job/sequence/
  offset validation. It never accepts arbitrary URLs, never performs CONNECT/SOCKS/proxy
  behavior, and never receives provider session cookies or Master secrets. The CSP
  `connect-src` is allowlisted only for the exact detection hosts and provider media host
  patterns required for reviewed providers plus `'self'` for uploads; no broad `https:` allowance.
- **FR-009 Streaming chunk transport and safe cache**: Browser/helper uploads are chunked
  (tunable, e.g. 128 KiB–1 MiB), bounded-memory, resumable after disconnect, cancelable via
  `AbortController`, replay/duplicate/out-of-order/offset validation enforced, and uploaded to a
  dedicated same-origin route with a larger body limit only for that route plus authentication,
  rate limits and quotas. Master reassembles into a temporary `.part` cache file, verifies total
  size/range completeness, content type/container sniffing, integrity where available, full
  audio decode/duration validation (rejecting previews/truncated/HTML/executables/oversized
  payloads), then atomically renames into cache and cleans up on failure.
- **FR-010 Optional native outbound-only helper**: Optional helper/companion authenticates as a
  party-scoped revocable relay via outbound-only confidential channel (no listening sockets),
  supports either scoped audio fetch or opaque TLS exit-node forwarding to allowlisted provider
  host:443 destinations, enforces allowlists/SSRF/DNS checks and quotas locally, survives
  reconnect and stops immediately on revocation/party end. Helper packaging/signing/pairing is
  an explicit Phase 0 decision; it is never silently installed.
- **FR-011 Never an open proxy / SSRF / allowlist**: Master and helper validate provider domain
  allowlists and HTTPS/443 only; reject arbitrary schemes, userinfo, IP-literal destinations,
  non-allowlisted hosts/ports and redirects leaving the allowlist. Guests never submit URLs or
  destinations; URLs come only from Master resolution of allowlisted provider media, and
  signed provider URLs are never logged. Block loopback/private/ULA/link-local/CGNAT/multicast/
  unspecified/cloud-metadata targets before and after DNS resolution (rebinding-safe), with
  Master and helper checks tested. Provider cookies, session/account credentials and Master
  secrets are never sent to guests/helpers.
- **FR-012 Rate limits, revocation and secret handling**: Enforce per-relay and global request/
  byte/concurrency rate limits, honor `Retry-After`, and apply per-provider cooldown/backoff
  even across lanes after 429/403 storms to avoid provider hammering. Opt-out, host disable,
  session revoke and party end take effect immediately (stop scheduling, abort streams, drop
  queued jobs, close helper channel); party relay credentials expire/rotate at party end.
  Never log tokens, cookies, signatures, raw IPs/hashes or signed provider URLs.

### Scheduling, IPv4/IPv6 lanes and fallback

- **FR-013 IPv4/IPv6 lane model**: Each consented device exposes up to two independent lanes
  (IPv4 and IPv6) with their per-family eligibility, provider capability, throughput/RTT/EWMA
  metrics and shared device quotas/consent. A lane is eligible only when its salted hash differs
  from the Master's hash for that family, its provider probe passes, throughput is >= 500 kbit/s
  sustained and consent/quotas/breaker/state allow it. Same-NAT/same-hash lanes are ineligible
  and shown only via consent/throughput state, never IP/hash.
- **FR-014 Relay-first scheduling with layered fallback**: For audio downloads/prefetch/bulk
  cache fills, prefer healthy eligible guest/screen relay lanes over the Master, ordered by a
  score using success rate, EWMA throughput/RTT, stability/disconnect history, current load,
  quota remaining, capability mode, provider compatibility and egress diversity; avoid
  concentrating chunks on one lane/device. On failure/timeout/403/429/URL expiry/integrity
  error, requeue to the next healthy relay lane/device (other family or guest), and only when
  all eligible relay candidates are unavailable/exhausted fall back to the Master. Current/
  first-track startup and progressive playback use a short relay attempt timeout with fast
  Master fallback (or hedged Master fallback) and never wait on detection/consent/relay
  discovery. Prefetch work is preempted/canceled for urgent current-track work; provider URLs
  are re-resolved when expired.
- **FR-015 Provider budget, circuit breakers and no hammering**: Track per-provider concurrency
  and retry budgets; 429/403/timeouts trip per-lane and per-provider/egress-bucket cooldowns
  with exponential backoff and `Retry-After`; half-open probes recover lanes; avoid parallel
  chunks to the same provider across many IPs in a way that causes rate-limit storms. Repeated
  failures quarantine a relay/provider without affecting playback and preserve job accounting.
- **FR-016 Range chunking and reassembly**: Support deterministic byte-range chunk planning with
  parallel and/or sequential lanes, bounded retries, ordered reassembly, overlap/duplicate/
  missing/out-of-order detection and repair; providers without Range support use whole-file
  single-candidate fetch (one relay or Master). Minimum played/download caps and max-size limits
  are enforced; cancellation/partial cleanup/cache pruning remain bounded.

### Master UI, observability and validation

- **FR-017 Master relay UI and privacy boundary**: Master relay panel shows per client/device:
  IPv4 consent state and IPv6 consent state (shared/not shared/detection pending/unknown),
  measured download throughput (kbit/s or Mbit/s, per family), and operational state (eligible/
  proposed/accepted/refused/paused/cooldown, capability mode, active jobs, bytes relayed,
  failures, last heartbeat) plus host global caps/enable-disable controls and download queue
  stats. For egress privacy it displays **only** consent IPv4/IPv6 + DL throughput; never raw
  IPs, hashes or prefix hashes. Other guests see none of this; guest UI shows only own state/
  usage and automatic-detection privacy notice. Tauri events/commands/DTOs are Master-only.
- **FR-018 Validation and phased rollout**: Phase 0 measures real browser/helper CORS, Range,
  IPv4/IPv6 and provider behavior on YouTube/SoundCloud (LAN + tunnel) before enabling browser
  providers; record ToS/policy go/no-go. Unit/property tests cover JS/Rust salted SHA-1 matching
  vectors, automatic provider fallback order, canonical IP/family hashing, eligibility and
  consent state machine (including IP-change no-reprompt), scheduler/fallback/scoring/IPv4-IPv6
  lanes, job signing/nonce/expiry, allowlists/SSRF/DNS rebinding, chunk reassembly/streaming
  upload/replay, content validation, quotas and redaction. Integration tests use fake provider/
  relay transport/TLS server without network; manual/soak tests verify automatic detection,
  consent/revocation, IP change without re-prompt, fallback relay→relay/family→Master, hidden
  tab release and no IP/hash/log leaks. `just check-all`, `just test-all`, `just build-web`,
  `just check-docs`, `just check-versions` pass locally.

## Decisions and Assumptions

- **Automatic detection, explicit sharing**: IPv4/IPv6 detection and throughput probe are
  automatic (no click) when the host enables the relay feature; only using a connection for
  relay jobs requires per-device/session/family explicit consent. Feature remains host-disabled
  by default in release until Phase 0 go/no-go.
- **Detection providers**: primary ipify (`api.ipify.org`, `api6.ipify.org`, `api64.ipify.org`),
  fallback 1 icanhazip (`ipv4.icanhazip.com`, `ipv6.icanhazip.com`), fallback 2 SeeIP
  (`ipv4.seeip.org/jsonip`, `ipv6.seeip.org/jsonip`). Sequential per-family fallback only on
  failure; timeout 2–3 s; CSP allowlists exact hosts. Detection endpoints see the client IP
  (disclosed in privacy notice); no raw IP reaches Master/logs.
- **Hash/display privacy**: per-party random salt + SHA-1 locally, canonical IP+family input;
  Master compares hashes only. Master UI displays only IPv4/IPv6 consent + DL throughput (plus
  opaque operational relay state); no IP/hash displayed/logged/persisted.
- **Throughput threshold**: minimum 500 kbit/s sustained per family lane (default configurable);
  probe uses small real provider range where possible with CORS/Range/headers checks.
- **Consent stability**: per device/session/party per family; IP change triggers automatic
  re-detection/hash/probe without re-consent; ineligible lanes pause/reassign; eligible lanes
  resume under existing consent; manual revoke always immediate.
- **Browser mode first for compatible providers, optional native helper**: browser Audio Fetch
  Relay for CORS/allowlist-compatible providers (audio bytes only, no generic proxy); optional
  native outbound-only helper for provider incompatibilities/exit-node forwarding; Master
  fallback always available.
- **Fallback order**: healthy consented relay lanes (other relay/family) → Master; current-track
  startup uses short relay timeout + fast Master fallback; prefetch prefers relays. Provider
  `Retry-After`/budgets are respected.
- **Provider policy**: browser mode/provider offload requires Phase 0 CORS/ToS measurement;
  feature default-off and honest about same-NAT IPv4 and IPv6 prefix rate limits.

## Risks and Open Decisions

- Browser CORS/CSP compliance for YouTube/SoundCloud media URLs is unproven until Phase 0
  probes; if a provider blocks browser reads or needs forbidden headers, only helper/Master
  modes work for it. CSP provider-host allowlist patterns must be reviewed before release.
- SHA-1 correctness/security across pure JS, Rust and helper must be test-vectored; salting and
  canonicalization must prevent accidental raw-IP leakage. WebCrypto is unavailable on LAN HTTP,
  so a vetted pure-JS SHA-1 implementation is required.
- Salted SHA-1 of IPv4 remains theoretically brute-forceable by the Master (which knows the
  salt); privacy goal is no raw IP/hash in logs/UI/storage/other guests. Consider stronger
  keyed/ephemeral designs if threat model changes.
- Native helper packaging/signing/platform support remains open; mobile helper deferred.
- Provider rate-limit/ToS and multi-lane (IPv4+IPv6) fetching could be viewed as circumvention if
  abused; measure provider/prefix behavior, keep budgets, document policy, default off.
- Chunk upload/reassembly and provider URL expiry add failure modes; test streaming memory,
  disconnects, retries and integrity rejection thoroughly.
- Hidden/background browser tabs and iOS/Android browser throttling can make browser relay
  intermittent; handle gracefully and rely on helper/Master where needed.

## Success Criteria

- Detection/probe run automatically for active sessions without a click; provider fallback order
  (ipify → icanhazip → SeeIP) handles failures; results are per-family and in-memory only.
- Master receives only family + salted SHA-1 + DL throughput + consent; Master UI shows only
  IPv4/IPv6 consent and DL throughput (plus opaque operational state), never raw IP/hash; no
  IP/hash appears in logs, history, diagnostics, guest payloads or persisted settings.
- No relay prompt or job before eligibility (different family hash + probe OK + >= 500 kbit/s +
  consent); IP changes re-detect automatically without re-consent; opt-out/revoke stops jobs.
- Browser guests fetch only signed allowlisted audio URLs/ranges via CORS-compatible providers
  and stream chunks to Master; no generic proxy behavior; native helper optional for
  incompatible providers; CSP is narrowly allowlisted.
- IPv4/IPv6 lanes schedule independently with shared device quotas; healthy relays/families are
  used before Master, with relay→other relay/family→Master fallback and current-track fast
  fallback; failures/429 cooldown and quotas work.
- SSRF/allowlist/job replay/content validation/privacy tests pass; real CORS/ToS Phase 0 is
  documented; `just check-all`, `just test-all`, `just build-web`, `just check-docs`,
  `just check-versions` pass locally.

## Out of Scope

- Generic HTTP/SOCKS/CONNECT proxy behavior in browsers or helpers; inbound listeners, VPN exit
  nodes or arbitrary internet relays.
- Exposing provider cookies/account sessions, provider signed URLs in logs, raw client IPs or
  hashes in UI/logs/persistence/diagnostics, or cross-guest network data.
- Anonymity, Tor, VPN, DRM/paywall evasion, account rotation or circumventing provider terms.
- Automatic helper installation, silent background sharing, mobile native helpers initially,
  or cross-party/cloud relay marketplaces.
- Rewards, gamification, rankings or payments for sharing bandwidth.
- Replacing Master as media authority or letting guests search/resolve/propose arbitrary URLs.
