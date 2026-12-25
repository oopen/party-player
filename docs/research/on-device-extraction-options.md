# On-device media extraction options (desktop + Android parity)

**Status**: Research input for the MVP provider decision. Date: 2026-12-25.

**Scope**: Master apps on **desktop and Android** with **strict feature parity**, a **standalone
phone** (no Resolver companion in the MVP), and **robust Android background playback** as an MVP
requirement. iOS is deferred. Factual claims are cited from official documentation, package
registries, and project repositories fetched on 2026-12-25; this document is not legal advice and
requires the legal review listed in the open questions.

## 1. Decision frame and recommendation

### Finalized owner constraints

1. **Phone standalone via API providers**: Android Master resolves/searches/streams through APIs
   directly; there is **no Resolver companion in the MVP** (deferred).
2. **Targets**: desktop + Android. **iOS is deferred** (see §2.2 for why).
3. **Strict feature parity**: desktop and Android MUST expose the **same default provider set**
   and the same provider capabilities. Desktop MUST NOT silently have extra default providers.
4. **Robust Android background** playback/resolution is required from the MVP.

### Consequence for the existing desktop toolchain

The existing architecture (`docs/architecture.md`, ADR D5) makes the managed `yt-dlp` toolchain
(`party-toolchain`) the desktop primary provider for YouTube and SoundCloud. Under strict parity,
**desktop `party-toolchain`/yt-dlp cannot be part of the MVP parity contract unless an embedded
cross-platform extractor shared by both platforms succeeds (Option B below)**. Keeping yt-dlp only
on desktop (Option C) explicitly breaks parity and is not recommended. If the earlier stance that
“desktop keeps the managed yt-dlp toolchain” is retained, that is Option C and must be recorded as
a deliberate parity break. Adopting Option A therefore requires a follow-up ADR/architecture/spec
change to remove yt-dlp from the desktop MVP default provider path (the research file does not
edit those shared docs).

### Recommendation

**Adopt Option A for the MVP: an identical API-only shared provider set on desktop and Android.**

- **Shared providers (both platforms, default)**: local files + **host-configured Invidious**
  (self-hosted strongly preferred; public instances never a default and never rotated) for YouTube
  search/metadata/audio + **SoundCloud official API** (OAuth 2.1 PKCE for user flows, client
  credentials for public catalog) for SoundCloud, gated on the credential-custody and terms
  decisions in §9.
- **Desktop yt-dlp / `party-toolchain`**: non-MVP / experimental under Option A; not a silent
  desktop default. It cannot be part of the MVP parity contract unless Option B succeeds.
- **Pure-Rust YouTube crates**: experimental spike only; not shipped in the MVP on either platform.
- **Embedded cross-platform extractor (Option B)**: time-boxed, high-risk spike only; not the MVP
  plan. It is the only path that could keep yt-dlp-class extraction on both platforms with parity.
- **Resolver companion**: out of the MVP; revisit only if Option A fails its M0 gates and the owner
  reopens the no-companion decision.
- **Android playback**: native `MediaSessionService` (Media3/ExoPlayer) inside a `mediaPlayback`
  foreground service with audio focus and media notification; do not rely on WebView/JS timers for
  background playback (§6).
- **iOS**: deferred; not part of the MVP.

**Open owner decision (A/B/C)**:

| Option | Description | Parity | MVP stance |
|---|---|---|---|
| **A** | API-only shared providers on both platforms: self-hosted Invidious + SoundCloud official API + local files; `party-toolchain`/yt-dlp becomes non-MVP/experimental | Preserved by construction | **Recommended** |
| **B** | Embedded cross-platform extractor shared by both (embedded yt-dlp or a pure-Rust extractor inside both apps) | Preserved if the same extractor works on Android and desktop | High-risk spike only; if it succeeds, the extractor can enter the parity contract |
| **C** | Desktop keeps yt-dlp as an extra default; Android stays API-only | **Broken** | Not recommended |

## 2. Constraints shaping the options

### 2.1 Android execution and background constraints

- **W^X / no execution from app data**: Android 10 (API 29) targets cannot invoke `execve()`
  directly on files in the writable app home directory; the official guidance is that apps
  “should load only the binary code that's embedded within an app's APK file”
  ([Android 10 behavior changes](https://developer.android.com/about/versions/10/behavior-changes-10)).
  This blocks the desktop managed-toolchain model (downloading `yt-dlp`, Deno and FFmpeg into app
  storage and executing them) on Android. Any embedded extractor would have to be packaged in the
  APK and updated through app releases.
- **Foreground service is required for background music**: foreground services show a status-bar
  notification, and Android’s own example is “a music player app that plays music in a foreground
  service” ([Foreground services overview](https://developer.android.com/develop/background-work/services/fgs)).
  The `mediaPlayback` foreground service type with manifest
  `android:foregroundServiceType="mediaPlayback"` and permission
  `FOREGROUND_SERVICE_MEDIA_PLAYBACK` is documented to “continue audio or video playback from the
  background” ([FGS types](https://developer.android.com/develop/background-work/services/fgs/service-types)).
  Apps targeting Android 14+ must declare a foreground service type or `startForeground()` raises
  `MissingForegroundServiceTypeException`
  ([Android 14 FGS types](https://developer.android.com/about/versions/14/changes/fgs-types-required)).
- **Media3 `MediaSessionService`**: for background playback, the player and `MediaSession` should
  live in a separate `MediaSessionService`, which exposes the session to system media controls,
  media buttons and peripheral devices and creates the media notification
  ([Media3 background playback](https://developer.android.com/media/media3/session/background-playback)).
- **Starting services from the background**: apps targeting Android 12+ cannot start foreground
  services while in the background except for special cases
  ([FGS background-start restrictions](https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start)).
  Playback should be started from a user-visible action; media-button/system-control resumption
  must be verified in the spike.
- **Audio focus**: apps should request/handle audio focus; apps targeting Android 15+ cannot request
  audio focus unless they are the top app or running a foreground service, and ExoPlayer/Media3 can
  manage focus automatically via `setAudioAttributes(..., true)`
  ([Audio focus](https://developer.android.com/media/optimize/audio-focus)).
- **Doze/App Standby**: Doze suspends network access and ignores wake locks for idle apps; an app
  with a foreground service is not considered idle
  ([Doze and App Standby](https://developer.android.com/training/monitoring-device-state/doze-standby)).
  Streaming, prefetch and next-track resolution must therefore run inside the playback foreground
  service, and screen-off/Doze behavior must be measured on real devices.

### 2.2 iOS (deferred)

- App Review Guideline **2.5.2**: apps “should be self-contained in their bundles, and may not read
  or write data outside the designated container area, nor may they download, install, or execute
  code which introduces or changes features or functionality of the app, including other apps”
  ([App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/)). This rules
  out the managed dynamic-toolchain model and any downloaded extractor updates.
- Guideline **5.2.3**: apps “should not facilitate illegal file sharing or include the ability to
  save, convert, or download media from third-party sources (such as Apple Music, YouTube,
  SoundCloud, Vimeo, etc.) without explicit authorization from those sources. Streaming of
  audio/video content may also violate Terms of Use”
  ([App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/)).
- Embedded interpreters are only viable if fully bundled and compliant with 2.5.2; even then,
  updates to `yt-dlp`/EJS scripts would require App Review each time. The yt-dlp wiki lists an
  **experimental** Apple WebKit JS Challenge Provider plugin and notes that the EJS hook API is
  still private ([yt-dlp EJS wiki](https://github.com/yt-dlp/yt-dlp/wiki/EJS)). iOS remains deferred
  and out of MVP scope.

### 2.3 yt-dlp’s current extraction requirements (relevant to desktop toolchain and Option B)

To download from YouTube, yt-dlp “needs to solve JavaScript challenges presented by YouTube using
an external JavaScript runtime”, runs challenge solver scripts maintained in `yt-dlp-ejs`, and
requires a supported runtime (Deno recommended, Node, QuickJS, Bun)
([yt-dlp EJS wiki](https://github.com/yt-dlp/yt-dlp/wiki/EJS)). yt-dlp’s README lists `ffmpeg`,
`ffprobe`, `yt-dlp-ejs` and a JavaScript runtime as highly recommended, and says EJS is “Required
for full YouTube support” ([yt-dlp README](https://github.com/yt-dlp/yt-dlp#dependencies)).
Extraction is therefore an actively moving target, not a one-time API integration.

### 2.4 Legal and terms baseline

- YouTube Terms of Service prohibit accessing, reproducing, downloading, distributing, or
  transmitting Content except as expressly authorized by the Service or with prior written
  permission, prohibit circumventing restrictions, and prohibit automated access except as
  permitted ([YouTube ToS](https://www.youtube.com/t/terms)).
- The YouTube API Services Terms grant no rights to reproduce or distribute audiovisual content
  other than through the YouTube API Services in accordance with the Agreement
  ([YouTube API Services ToS](https://developers.google.com/youtube/terms/api-services-terms-of-service)).
  The public YouTube Data API videos resource documents metadata plus owner-only `fileDetails`/
  `processingDetails`, not general audio-stream URLs for arbitrary videos
  ([Data API videos resource](https://developers.google.com/youtube/v3/docs/videos)); there is no
  official YouTube audio-stream API for playback outside YouTube’s player.
- Invidious’s README carries a liability disclaimer: it takes no responsibility for use of the tool
  or third-party instances, recommends abiding by local regulations, and refuses liability for
  inappropriate use “such as illegal downloading” ([Invidious README](https://github.com/iv-org/invidious)).
- SoundCloud API Terms add specific restrictions (no persistent caching/offline, no mixing with
  other services such as YouTube) that directly affect a party player aggregating sources (§4).
- These are the same class of legal/ToS caveat as the current yt-dlp design. Legal review is an M0
  exit criterion (§10), not a resolved assumption.

## 3. Invidious (YouTube API-only provider)

### 3.1 Official API capabilities

Invidious documents its API at [docs.invidious.io/api](https://docs.invidious.io/api/) and states
it “does not use official YouTube APIs” ([README](https://github.com/iv-org/invidious)).

- **Search**: `GET /api/v1/search` accepts `q`, `page`, `sort` (`relevance`, `views`), `date`,
  `duration`, `type` (`video`, `playlist`, `channel`, `movie`, `show`, `all`), `features`, and
  `region`; it returns result objects with `videoId`, `title`, `author`, thumbnails, description,
  view count, published, `lengthSeconds`, `liveNow`, `paid`, `premium`
  ([API docs](https://docs.invidious.io/api/)).
- **Video metadata/formats**: `GET /api/v1/videos/:id` returns `title`, `videoId`,
  `lengthSeconds`, `adaptiveFormats`, `formatStreams`, `captions`, `hlsUrl`, `dashUrl`, and related
  fields. `adaptiveFormats` entries include `url`, `itag`, `type`, `container`, `encoding`,
  `qualityLabel`, `bitrate`, `clen`, `audioQuality`, `audioSampleRate`, and `audioChannels`
  ([API docs](https://docs.invidious.io/api/)). Audio-only adaptive formats can therefore be
  selected without muxed video.
- **Stream proxying**: `local=true` is documented as “Proxy video streams, equivalent to enabling
  `Proxy videos?` in preferences” ([URL parameters](https://docs.invidious.io/url-parameters/)). In
  the Invidious source, the video API reads `local=1|true` and passes `proxy` into the API JSON
  serializer, which rewrites stream URLs through the instance
  ([videos.cr](https://github.com/iv-org/invidious/blob/master/src/invidious/routes/api/v1/videos.cr)).
  This lets the Android/desktop client stream audio through the configured instance rather than
  exposing direct YouTube URLs; the M0 spike must verify range/seek behavior through `local=true`.
- **Health**: `GET /api/v1/stats` returns software version and usage metadata
  ([API docs](https://docs.invidious.io/api/)). The public instance list requires
  `statistics_enabled: true` ([Instances docs](https://docs.invidious.io/instances/)).

### 3.2 Public instance snapshot (2026-12-25)

Source: [https://api.invidious.io/instances.json](https://api.invidious.io/instances.json),
fetched 2026-12-25. The snapshot contains **10 entries** total:

| Entry | Type | `api` | `cors` | `stats` | Notes |
|---|---|---:|---:|---:|---|
| `inv.nadeko.net` | https | **false** | false | present | API exposed as disabled |
| `invidious.nerdvpn.de` | https | **false** | false | present | API exposed as disabled |
| `yt.chocolatemoo53.com` | https | **true** | true | present | Only entry with `api: true` |
| `invidious.tiekoetter.com` | https | `null` | `null` | `null` | API flag unknown |
| `inv-ygg.nadeko.net` | https (Yggdrasil) | `null` | `null` | `null` | Yggdrasil equivalent |
| `inv.nadeko.ygg` | https (Yggdrasil) | `null` | `null` | `null` | Yggdrasil equivalent |
| `nadekoohummkxncchcsylr3eku36ze4waq4kdrhcqupckc3pe5qq.b32.i2p` | i2p | `null` | `null` | `null` | I2P eepsite |
| `invidious-nerdvpn.i2p` | i2p | `null` | `null` | `null` | I2P eepsite |
| `inv.nadekonw7plitnjuawu6ytjsl7jlglk2t6pyq6eftptmiv3dvqndwvyd.onion` | onion | `null` | `null` | `null` | Tor onion |
| `nerdvpneaggggfdiurknszkbmhvjndks5z5k3g5yp4nhphflh3n3boad.onion` | onion | `null` | `null` | `null` | Tor onion |

**Docs warnings**:

- The instances page says the list of public instances “is short due to the recent YouTube issues”
  (linking [invidious#4734](https://github.com/iv-org/invidious/issues/4734)) and asks users to
  “host Invidious at home instead of using a public instance”
  ([Instances docs](https://docs.invidious.io/instances/)).
- Rule 14 for listed public instances: “Public instances MUST deploy effective measures to limit
  automated or abusive traffic (e.g., anti-bot systems, rate limiting, challenge-based access
  controls).” Rule 15 also requires rotating IP addresses toward YouTube
  ([Instances docs](https://docs.invidious.io/instances/)).
- Rule 2 requires listed instances to be no more than a month out of date; rule 3 requires
  statistics/`/api/v1/stats` enabled
  ([Instances docs](https://docs.invidious.io/instances/)).

**Implication**: only 1 of 10 entries advertises `api: true`, two explicitly expose `api: false`,
and the rest are unknown/non-clearnet. Public instances are unreliable as a default backend, may
rate-limit or block automated traffic, and most do not expose the API at all. **Public Invidious
instances must not be a default provider, must not be rotated automatically, and must not be used
as a silent fallback.** A **host-configured, self-hosted Invidious instance is the supported
YouTube API-only option** on both desktop and Android.

### 3.3 Self-hosted Invidious requirements and implications

- Official installation docs list minimum **20 GB disk, 2 GB free RAM** for Invidious plus its
  companion (public instances ideally 60 GB disk, 4 GB RAM, 2 vCPU, 200 Mbps, 20 TB traffic) and
  require **PostgreSQL**, plus the **Invidious companion** (which replaced `inv-sig-helper` and
  `youtube-trusted-session-generator`) ([Installation](https://docs.invidious.io/installation/)).
- Post-install guidance says Invidious “must be restarted often, at least once a day, ideally every
  hour”, and recommends a reverse proxy with `https_only: true`, a domain and `external_port: 443`
  ([Installation](https://docs.invidious.io/installation/)).
- The companion is packaged as a separate binary/compose service and an Invidious Docker deployment
  also runs PostgreSQL ([Installation](https://docs.invidious.io/installation/)).
- The software is AGPL-licensed ([README](https://github.com/iv-org/invidious)).
- **Implication**: this is a server/NAS/VPS component, not something that runs inside the phone
  app. For the selected MVP, both desktop and Android point at the same host-configured instance
  URL (self-hosted strongly preferred), with TLS, health checks and no public-instance fallback.
  Operating it is an ongoing cost owned by the Host/owner.

## 4. SoundCloud official API

### 4.1 Registration, credentials and auth

- **App registration**: a SoundCloud **Artist Pro subscription is required** to register API
  applications and receive credentials. Credentials are a Client ID and Client Secret, created via
  the SoundCloud API CLI (Node.js 18+) with remote pairing or manually at Your Apps
  ([Register app](https://developers.soundcloud.com/docs/api/register-app)).
- **Secret handling**: SoundCloud instructs developers to “Never commit it to source control,
  include it in a prompt, or expose it in client-side code”
  ([Register app](https://developers.soundcloud.com/docs/api/register-app)).
- **Auth method**: OAuth 2.1 with **PKCE required** for the authorization code exchange; base URL
  `https://api.soundcloud.com`, auth URL `https://secure.soundcloud.com`; access tokens expire in
  about 1 hour, refresh tokens are single-use, and requests use
  `Authorization: OAuth ACCESS_TOKEN` ([API Guide](https://developers.soundcloud.com/docs/api/guide)).
- **Supported flows** ([API Guide](https://developers.soundcloud.com/docs/api/guide)):
  - **Authorization Code + PKCE**: user resources (upload, private content, user-scoped actions),
    requires user consent; mobile/desktop apps use a custom-scheme `redirect_uri` (and
    `display=popup` on mobile).
  - **Client Credentials**: public resources only (search, playback, URL resolution); HTTP Basic
    with `client_id:client_secret` at `POST https://secure.soundcloud.com/oauth/token` with
    `grant_type=client_credentials`; credentials in the request body are not supported.
- **Confidential-client constraint**: “All clients are currently treated as confidential rather
  than public, meaning a secret is required to obtain a token.” Client Credentials token limits are
  50 tokens/12 h per application and 30 tokens/1 h per IP address; tokens should be reused and
  refreshed ([API Guide](https://developers.soundcloud.com/docs/api/guide)).

### 4.2 Endpoints and constraints

- **Search**: `GET https://api.soundcloud.com/tracks?q=...` with filters such as
  `access=playable`, `genres`, `ids`, BPM/duration ranges, `limit` and
  `linked_partitioning=true`; collections default to up to 50 items (maximum 200) and paginate via
  `next_href` ([API Guide](https://developers.soundcloud.com/docs/api/guide)). The OpenAPI spec
  tags `GET /tracks`, `GET /playlists`, and `GET /users` as search endpoints
  ([OpenAPI YAML](https://github.com/soundcloud/api/blob/master/openapi/api.yaml)).
- **Resolve**: `GET /resolve?url=https://soundcloud.com/...` converts a SoundCloud permalink into an
  API resource ([API Guide](https://developers.soundcloud.com/docs/api/guide)).
- **Track and streaming**: `GET /tracks/:id` returns a track resource with `stream_url` when
  streamable; `GET /tracks/:id/stream` streams it; the OpenAPI spec documents
  `GET /tracks/{track_urn}/streams` as “Returns a track's streamable URLs (needs to keep using
  authentication)” ([API Guide](https://developers.soundcloud.com/docs/api/guide),
  [OpenAPI YAML](https://github.com/soundcloud/api/blob/master/openapi/api.yaml)).
- **Track access**: `playable` (fully streamable), `preview` (snippet), or `blocked` (metadata
  only; stream endpoints return an error). Restricted tracks have no `stream_url`
  ([API Guide](https://developers.soundcloud.com/docs/api/guide)).
- **Custom-player attribution**: credit the uploader as creator, credit SoundCloud as the source
  with a logo, link to the SoundCloud URL, and for private tracks link to the creator’s profile
  ([API Guide](https://developers.soundcloud.com/docs/api/guide)).
- **Rate limits** (subject to change; inspect `X-Ratelimit-*` headers): a general budget on the
  order of **100 requests/minute** per application; additional caps such as **1,500 stream
  requests/24 h**, **3,000 search requests/hour**, **10 download requests/minute**, 500 likes/24 h;
  exceeded limits return HTTP 429 with `Retry-After` when present
  ([Rate limits](https://developers.soundcloud.com/docs/api/rate-limits)). Token requests are
  limited separately (§4.1).

### 4.3 Terms-of-use constraints relevant to party-player

Effective 2024-03-30, the SoundCloud API Terms of Use include
([API Terms of Use](https://developers.soundcloud.com/docs/api/terms-of-use)):

- **No caching/download/offline**: apps “must not include file-save functionality, or otherwise
  designed to cache, download or persistently store any User Content”; only session-based caching
  necessary for the session is allowed, and “must not offer offline access to any User Content”
  including temporary downloads for offline listening.
- **No mixing with other services**: apps must not “create any kind of alternative digital content
  service, including: any service that aggregates and streams User Content from multiple users into
  an on-demand listening service, or any playback experience which aggregates and streams User
  Content with content from other services (e.g. SoundCloud with YouTube)”.
- **Attribution/branding**: credit Uploader and SoundCloud, link to the SoundCloud URL, follow
  branding rules, and do not imitate SoundCloud.
- **Commercial use** is limited to specified acceptable cases; SoundCloud may revoke API access at
  any time and access is currently free but may be charged in future.
- **General prohibitions** include stream ripping/stream capture and circumventing restrictions.

### 4.4 Assessment for party-player

- The SoundCloud API is **not a substitute for the YouTube catalog**. It covers SoundCloud tracks
  only, with per-track access restrictions and application rate limits.
- **Phone-only credential conflict**: SoundCloud requires a client secret and says not to expose
  it in client-side code. An Android-only app with no backend/Resolver cannot ship a confidential
  secret safely; options are user-supplied app credentials stored in Android Keystore (still a
  client-side secret), a minimal token broker (which reintroduces a server/companion), or explicit
  SoundCloud approval/public-client support. This is an open decision and blocker for shipping
  SoundCloud on Android (§9).
- **Terms conflict for the shared provider set**: mixing SoundCloud with YouTube/Invidious in one
  party queue and caching/prefetching to disk both conflict with the API Terms as written. Either
  obtain SoundCloud approval/legal sign-off, isolate SoundCloud (no mixing, no persistent cache), or
  omit SoundCloud from the shared MVP provider set on both platforms to keep parity.

## 5. On-device extractor options

### 5.1 Pure-Rust YouTube extraction crates (crates.io, 2026-12-25)

Facts from the crates.io API and crate sources/repositories fetched 2026-12-25:

| Crate | Latest version | Published (UTC) | License | Repository / maintenance evidence | Mechanism and findings |
|---|---|---|---|---|---|
| `rusty_ytdl` | **0.7.4** | **2024-08-10** | MIT OR Apache-2.0 | [crates.io](https://crates.io/crates/rusty_ytdl), [repo](https://github.com/Mithronn/rusty-ytdl). Repo has commits through 2026-01-18 (e.g. `android_sdkless` default player, consent-wall fix) but crates.io still publishes 0.7.4; open issue [#53](https://github.com/Mithronn/rusty_ytdl/issues/53) “403 errors on downloads, crates.io outdated” (2026-04-24) and [#52](https://github.com/Mithronn/rusty_ytdl/issues/52) “crates.io is out dated” | Pure Rust; 0.7.4 uses `boa_engine` to evaluate player JS for signature/`n` transforms and embeds hard-coded 2024 Innertube WEB/IOS/TV client versions. No `yt-dlp-ejs` challenge solver or external JS runtime; only its own Boa-based signature/`n` evaluation. **Unverified against current YouTube EJS/JS challenges (2026-12)** |
| `youtube-dl` | **0.10.0** | **2024-04-16** | MIT/Apache-2.0 | [crates.io](https://crates.io/crates/youtube-dl), [repo](https://github.com/GyrosOfWar/youtube-dl-rs). Last release/commit 2024-04-16 | **Not pure-Rust extraction**: crate description and README say it “Runs yt-dlp and parses its JSON output” and downloads the `yt-dlp` executable as an option. Requires a `yt-dlp` binary plus Python/EJS/JS runtime; cannot solve phone-only W^X/APK constraints by itself |
| `rustube` | **0.6.0** | **2022-10-16** | MIT OR Apache-2.0 | [crates.io](https://crates.io/crates/rustube), [repo](https://github.com/DzenanJupic/rustube). Repo last commit 2024-06-19; 25 open issues; README notes age-restricted videos broken; recent issues include [#84](https://github.com/DzenanJupic/rustube/issues/84) “YouTube API changed” (2026-11-05), [#81](https://github.com/DzenanJupic/rustube/issues/81) “Youtube again changed it's API” (2025-09-14), [#78](https://github.com/DzenanJupic/rustube/issues/78) “Couldn't extract initial JavaScript function” (2025-05-01), [#76](https://github.com/DzenanJupic/rustube/issues/76) “403” | Rust signature descrambler using regex-extracted transform plans and a fixed transform map; no `n`-parameter transform/EJS handling found in 0.6.0 source; `get_video_info` marked broken/FIXME. **Stale** |

**Assessment**:

- `youtube-dl` is a CLI wrapper, not an on-device extractor.
- `rustube` is stale (last release 2022, unresolved API-change issues through 2026).
- `rusty_ytdl` is the only actively maintained pure-Rust attempt, but its published release predates
  current YouTube EJS requirements, its repo fixes are unreleased, and an open issue reports 403s.
- YouTube changes frequently and yt-dlp itself requires a JavaScript runtime plus EJS scripts
  ([yt-dlp EJS wiki](https://github.com/yt-dlp/yt-dlp/wiki/EJS)). None of these crates is verified to
  handle current YouTube JS challenges.
- **Classification**: prototype-only / research spike. Do **not** recommend any of these as a
  primary or default provider; do not ship them in the Android MVP.

### 5.2 Embedding Python/yt-dlp in mobile apps (Option B)

**Android (Chaquopy/native embedding pattern)**:

- Chaquopy packages the Python interpreter and native components into the APK as pre-compiled
  native libraries; Python code and pip requirements are built into the app at build time. Each
  ABI adds several MB plus the size of native requirements; `minSdk` is 24; Python 3.12+ supports
  only 64-bit ABIs; Python modules are normally loaded directly from the APK, while data files are
  extracted to the app filesystem at runtime ([Chaquopy Android docs](https://chaquo.com/chaquopy/doc/current/android.html)).
- yt-dlp requires Python 3.11+ and, for full YouTube support, `yt-dlp-ejs`, `ffmpeg`/`ffprobe`, and
  a supported JavaScript runtime (Deno recommended, Node, QuickJS, Bun)
  ([yt-dlp README](https://github.com/yt-dlp/yt-dlp#dependencies),
  [EJS wiki](https://github.com/yt-dlp/yt-dlp/wiki/EJS)). EJS scripts must be kept in lockstep with
  yt-dlp.
- Android 10 W^X forbids `execve()` on files in the writable app home; apps should load only binary
  code embedded in the APK
  ([Android 10 behavior changes](https://developer.android.com/about/versions/10/behavior-changes-10)).
  The Python interpreter, a JS runtime executable, EJS scripts, and FFmpeg would all have to be
  packaged per ABI and updated through app releases; invoking a separate JS runtime from an APK is
  not a documented mobile embedding path in the yt-dlp docs, and QuickJS use in yt-dlp creates
  temporary files per script execution with noted TOCTOU risk
  ([EJS wiki](https://github.com/yt-dlp/yt-dlp/wiki/EJS)). This path is high-complexity, carries
  store/release-cadence risk, and is **not recommended for the MVP** (Option B spike only).

**iOS (deferred)**:

- Guideline 2.5.2 forbids downloading, installing, or executing code that introduces or changes
  app features; an embedded CPython could only be compliant if the interpreter and all Python/JS
  code are bundled at build time and no code is downloaded at runtime
  ([App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/)). Every
  yt-dlp/EJS/JS-runtime update would then require App Review. Guideline 5.2.3 also restricts
  downloading/converting media from third-party sources without authorization. The yt-dlp Apple
  WebKit JSI plugin is experimental and the EJS hook API is still private
  ([EJS wiki](https://github.com/yt-dlp/yt-dlp/wiki/EJS)). iOS remains deferred and out of MVP
  scope.

## 6. Android Master: concrete API-only recommendation (with robust background)

1. **Shared provider layer**: implement the capability set on both desktop and Android from the same
   provider definitions/configuration: local files, host-configured Invidious, and SoundCloud
   official API (feature-flagged off until §9 decisions close). No yt-dlp default on desktop under
   Option A; no public Invidious fallback/rotation on either platform.
2. **Invidious client**:
   - Require a Host-configured base URL, HTTPS, and a health check against `/api/v1/stats`;
     self-hosted instance strongly preferred. Do not bundle or discover public instances.
   - Search with `GET /api/v1/search?q=...&type=video` and resolve with
     `GET /api/v1/videos/:id?local=true`; choose audio-only `adaptiveFormats` (prefer the documented
     audio fields `audioQuality`, `audioSampleRate`, `audioChannels` and bitrate) and play the
     proxied URL.
   - Handle instance failures with a clear per-track error; never silently switch instances.
3. **SoundCloud client (gated)**:
   - Public search/playback: `POST https://secure.soundcloud.com/oauth/token` with Client
     Credentials (HTTP Basic), then `GET /tracks?q=...&access=playable` and the authenticated
     stream URL endpoint (`/tracks/{id}/streams`); refresh tokens before the ~1 h expiry and reuse
     tokens. Authorization Code + PKCE for any user-scoped feature; custom-scheme redirect URI.
   - Show uploader/SoundCloud attribution and links; respect `blocked`/`preview` access states; do
     not cache or store SoundCloud audio persistently; surface 429/`Retry-After` with backoff.
   - Credential custody must be decided before shipping (§9): do not embed a shared client secret in
     the APK against SoundCloud guidance.
4. **Local files**: play device-local audio through the Android system picker/MediaStore; include
   local files in the same provider capability set on desktop and Android.
5. **Background playback architecture (MVP requirement)**:
   - Put playback in a native Android **foreground service** using Media3 **`MediaSessionService`**
     + ExoPlayer, with manifest `android:foregroundServiceType="mediaPlayback"` and permissions
     `FOREGROUND_SERVICE` and `FOREGROUND_SERVICE_MEDIA_PLAYBACK`. This produces the media
     notification and exposes controls to Bluetooth/headsets/lock-screen/system media controls
     ([FGS types](https://developer.android.com/develop/background-work/services/fgs/service-types),
     [Android 14 FGS types](https://developer.android.com/about/versions/14/changes/fgs-types-required),
     [Media3 background playback](https://developer.android.com/media/media3/session/background-playback)).
   - Configure ExoPlayer audio attributes as media/music and handle audio focus (Media3 can manage
     focus automatically); pause/duck appropriately on transient/permanent focus loss
     ([Audio focus](https://developer.android.com/media/optimize/audio-focus)). On Android 15+,
     audio focus requires being the top app or running a foreground service.
   - Start playback from a visible user action (Android 12+ background FGS start restrictions);
     verify media-button/system-control resumption in the spike
     ([FGS start restrictions](https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start)).
   - Run streaming, prefetch and next-track resolution inside the same playback service so they are
     not killed as background work; verify behavior with screen off/locked under Doze/App Standby on
     real devices ([Doze](https://developer.android.com/training/monitoring-device-state/doze-standby)).
   - Keep queue/party state durable so activity/WebView destruction or process recreation does not
     stop playback; bind UI (WebView/Tauri or native) to the service via `MediaController` rather
     than owning the player in the WebView.
6. **Pure-Rust crates**: exclude from the Android MVP dependency graph; evaluate only in the
   separate experimental spike (§10).

## 7. Other instances and third-party API services

- **Other/public Invidious-compatible instances**: not a default and not a fallback. The official
  list is short due to YouTube issues, public instances must limit automated/abusive traffic, and
  the 2026-12-25 snapshot has only one entry with `api: true` (§3.2). Any third-party instance used
  at all would have to be explicitly configured by the Host (same rule as self-hosted), with TLS,
  health check, privacy/availability review and no rotation; self-hosted is strongly preferred.
- **Third-party API services** (unofficial extraction/streaming/downloader APIs): they are the
  same legal/ToS class as yt-dlp and Invidious (no official YouTube audio-stream API; YouTube ToS
  prohibit unauthorized downloading/automated access; YouTube API Services grant no audiovisual
  redistribution rights). They also add an opaque third-party dependency for availability, terms,
  privacy, credentials and rate limits. They must not be a default provider or a silent fallback.
  If considered later, evaluate each service individually for legal terms and security, and use it
  identically on desktop and Android to preserve parity.
- **Legal caveat**: Invidious’s README disclaims responsibility for use of the tool or third-party
  instances and refuses liability for inappropriate use such as illegal downloading
  ([Invidious README](https://github.com/iv-org/invidious)). The same caution applies to API-only
  streaming: legal review is required before MVP release. No DRM circumvention is in scope.

## 8. Decision matrix

### 8.1 Platform parity options (A/B/C) and deferred Resolver companion

| Option | YouTube coverage | SoundCloud coverage | Reliability | Phone-only (Android) | Desktop parity | Setup / ops | Legal / store risk | Offline | Effort | Verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| **A — Shared API-only providers** (self-hosted Invidious + SoundCloud official API + local files) | Host-configured Invidious only; good while instance is healthy; no public fallback | Official API only if credential/ToS gates pass; not a YouTube substitute | Medium: depends on self-hosted Invidious upkeep and SoundCloud API; upstream YouTube blocking risk | Yes (API calls direct; Invidious hosted separately) | **Full by construction** (identical default provider set) | High ops for Invidious (PostgreSQL, companion, restarts, TLS); medium app work (OAuth, clients) | Medium-high: Invidious/YouTube ToS same class as yt-dlp; SoundCloud mixing/caching restrictions; Android distribution review | Local files only; no SoundCloud offline/cache; remote caching needs legal review | Medium app + ongoing instance ops | **Recommended MVP** (gated on §9 decisions) |
| **B — Embedded cross-platform extractor** (same embedded yt-dlp or pure-Rust extractor in both apps) | Potentially full if extractor stays current; unproven | Via extractor if supported; unproven | Low/unproven: must track YouTube JS challenges/EJS; update cadence tied to app releases | Yes technically if all binaries are packaged in APK; W^X prevents dynamic toolchain updates | Preserved if the same extractor works on both | Very high: per-ABI packaging, Python/JS runtime or Rust engine, EJS, release cycle | High: same ToS class; app-store review/update risk | Local files + any in-app cache (same ToS caveat) | Very high | **High-risk spike only**; not MVP plan |
| **C — Desktop keeps yt-dlp extra** (Android API-only) | Desktop full via yt-dlp; Android only via Invidious | Desktop via yt-dlp; Android via API if gated | Asymmetric; desktop higher | Android only | **Broken**: desktop has extra default provider | Two provider stacks and two test matrices | Mixed: desktop yt-dlp + Android API; same ToS class | Desktop cache; Android local only | Medium-high | **Not recommended** under strict parity |
| **Resolver companion** | Full via yt-dlp on companion | Full via yt-dlp on companion | High (single toolchain update point) | No (requires companion host; phone is client) | Parity possible if both desktop/Android use companion | Medium-high (pairing, discovery, streaming, auth) | Same class as yt-dlp; store risk still applies to client | Companion cache; phone client streaming | Medium-high | **Out of MVP** (deferred; revisit only if A fails M0 and owner reopens) |

### 8.2 Provider option matrix

| Option | YouTube coverage | Reliability | Phone-only | Desktop parity | Setup | Legal / store risk | Offline | Effort | MVP role |
|---|---|---|---|---|---|---|---|---|---|
| **Resolver companion** | Full (yt-dlp) | High subject to toolchain updates | No | Possible if shared | Medium-high | Same yt-dlp/ToS class | Companion cache | Medium-high | **Out of MVP** |
| **Self-hosted Invidious** | Search/metadata/audio via official API; subject to upstream blocking and instance health | Medium; needs ops (restart daily/hourly, companion, PostgreSQL, 20 GB/2 GB min) | Yes (client; server hosted elsewhere) | Yes if used by both | High ops; low app client work | AGPL; Invidious disclaimer; YouTube ToS class; legal review | No offline for remote tracks (local files separate) | Low client + ongoing ops | **Core of Option A** (host-configured, self-hosted strongly preferred; no public default) |
| **SoundCloud official API** | None (SoundCloud catalog only) | High where tracks are playable; rate-limited and revocable | Partial: confidential client secret cannot be embedded safely per SoundCloud guidance | Yes if used by both (same gate on both) | Medium-high: Artist Pro required, app registration, OAuth/token handling, attribution | Official terms, but no mixing with YouTube and no persistent cache/offline | No (ToS forbids offline/persistent storage) | Medium | **Part of Option A, gated**; not YouTube substitute |
| **Pure-Rust crate** (`rusty_ytdl`, `youtube-dl`, `rustube`) | Unverified/stale; `youtube-dl` crate is just a yt-dlp wrapper | Low/unverified; `rustube` stale, `rusty_ytdl` release 2024 and open 403 issue | Rusty_ytdl/rustube yes in theory; wrapper crate needs binary | Could be shared if it worked | Low for a spike; high to maintain | Same YouTube ToS/store class | No built-in offline; local files separate | Low spike, high ongoing | **Experimental only**; no default/MVP integration |
| **Embedded yt-dlp** (Python + JS runtime + EJS; Option B) | Full if current | Fragile on mobile: W^X, APK packaging, release-bound updates, JS runtime/EJS | Android yes if bundled; iOS blocked/constrained (2.5.2) | Yes only if embedded on both (Option B) | Very high: Chaquopy/CPython or native embedding, per-ABI JS runtime, FFmpeg, EJS, release cycle | High: ToS class; iOS 2.5.2/5.2.3 if ever targeted; store review | Partial if in-app cache allowed | Very high | **Not MVP**; only Option B spike |

**Public Invidious instances**: rejected as a default or fallback. The 2026-12-25 snapshot shows
only `yt.chocolatemoo53.com` with `api: true`; `inv.nadeko.net` and `invidious.nerdvpn.de` expose
`api: false`; the remaining seven have unknown/null API flags or are onion/I2P/Yggdrasil endpoints.
Public instances must rate-limit automated traffic and are short in number due to YouTube issues
(§3.2). No public-instance rotation.

## 9. Open questions (each with next action)

1. **Owner parity decision A/B/C**: choose Option A (recommended), B (high-risk spike) or C
   (rejected parity break). *Next action*: owner records the decision in the MVP spec/ADR; if A,
   schedule an ADR update superseding D5 and scoping `party-toolchain` out of the MVP default
   provider path (separate docs change, not in this file).
2. **SoundCloud credential custody on Android without a Resolver/backend**: SoundCloud treats all
   clients as confidential and says not to expose the client secret in client-side code
   ([API Guide](https://developers.soundcloud.com/docs/api/guide),
   [Register app](https://developers.soundcloud.com/docs/api/register-app)). *Next action*: owner
   chooses between user-supplied SoundCloud app credentials stored in Android Keystore (accepting
   the documented risk), requesting SoundCloud approval/public-client support or a token broker
   (reintroduces a server), or disabling SoundCloud on both platforms; contact SoundCloud developer
   support before M0 exit.
3. **SoundCloud API Terms compatibility**: mixing SoundCloud with YouTube/Invidious and persistent
   caching/prefetch conflict with the API Terms as written
   ([API Terms](https://developers.soundcloud.com/docs/api/terms-of-use)). *Next action*: owner
   legal review/request written SoundCloud approval; if not approved, either omit SoundCloud from
   the shared MVP set on both platforms or isolate it with no mixing and no persistent cache.
4. **Who hosts the Invidious instance**: location (LAN/NAS/VPS), domain/TLS, public exposure,
   updates/restarts, backups and uptime owner. *Next action*: owner designates an instance owner and
   provides a test URL for the M0 spike; confirm whether the instance is LAN-only/VPN-protected or
   internet-facing with rate limits.
5. **Artist Pro and app registration ownership**: SoundCloud API registration requires Artist Pro
   ([Register app](https://developers.soundcloud.com/docs/api/register-app)). *Next action*: owner
   confirms account ownership/cost and registers the application; no credentials committed to the
   repo.
6. **Android app shell and Media3 integration**: whether Android Master remains a Tauri Android
   shell with a native Kotlin plugin or moves to a native Android shell around the shared Rust
   provider core. *Next action*: Android architecture spike proving `MediaSessionService` +
   `mediaPlayback` foreground service + `MediaController` binding from the UI, with playback
   continuing when the activity/WebView is destroyed.
7. **Android background verification across OEMs**: Doze/App Standby and OEM battery managers can
   affect long-running services. *Next action*: test on at least two physical Android devices
   (including one with aggressive battery management) in the M0 background spike; record
   screen-off/Bluetooth behavior and document user-facing battery-optimization guidance without
   requesting restricted exemptions unless policy-compliant.
8. **Offline/cache policy for remote providers**: SoundCloud forbids persistent caching/offline;
   YouTube/Invidious caching raises the same ToS/download questions as yt-dlp. *Next action*: legal
   review before implementing persistent remote media cache; MVP defaults to local files for
   offline and bounded in-memory/session buffering only.
9. **Local files parity**: confirm Android local-file access via system picker/MediaStore and
   desktop local files expose the same capability set. *Next action*: include local-file playback
   in the parity contract test and M0 corpus (desktop + Android).
10. **Pure-Rust crate timebox**: decide whether to spend a small spike on `rusty_ytdl` / other
    crates. *Next action*: if approved, timebox to one spike on a 10-track current corpus; do not
    add to the MVP dependency graph before it passes and shows maintenance capacity (§10).

## 10. M0 spike criteria

These gates block the API-only MVP until evidence is recorded. Both desktop and Android run the
**same provider configuration**; the M0 corpus is small but representative (aligned with the
existing G1 intent).

| Area | Method | Pass threshold | Fallback / next action |
|---|---|---|---|
| **Corpus & resolve success/latency** (desktop + Android) | 30-track corpus: 20 YouTube tracks discovered via Invidious search (music, remixes, live, long-form) + 10 SoundCloud tracks discovered via API (`access=playable`); no user accounts/cookies; measure per-track success/failure reason and resolve-to-first-audio latency on both platforms | ≥ 90% of corpus resolves to playable audio on first attempt per platform; p95 resolve-to-first-audio ≤ 15 s; failures classified; identical capability matrix on desktop and Android | Record failures; if threshold missed, adjust provider configs/instance (not parity) or escalate to owner A/B/C decision |
| **Invidious API availability** | Against the host-configured self-hosted instance: `GET /api/v1/stats`, `GET /api/v1/search?q=...&type=video`, `GET /api/v1/videos/:id?local=true`; verify audio-only `adaptiveFormats` and proxied stream playback + seek/range; monitor availability for 7 days | Search/video/stream endpoints work; `local=true` audio plays and seeks; instance availability ≥ 90% over the 7-day window; zero public-instance fallback | Fix instance/companion/TLS or replace host; block M0 exit until stable; do not enable public rotation |
| **SoundCloud auth & API availability** | Register app (Artist Pro), acquire token via Client Credentials, refresh before ~1 h expiry with single-use refresh token; run search `/tracks?q=...&access=playable` and stream endpoints; inspect 429/`X-Ratelimit-*`; verify attribution and secret custody | Token acquisition + refresh works; SoundCloud subset ≥ 90% playable; no 401 and no rate-limit exhaustion in the corpus run; secret never in source/logs/APK; legal sign-off on §9 items 2–3 | If auth/legal cannot pass, disable SoundCloud on **both** platforms (parity) and record blocker; do not embed a shared secret in the APK |
| **Parity contract** | Automated config/capability comparison test between desktop and Android builds; inspect default provider registration and feature flags | Identical default provider set (local files + Invidious + enabled SoundCloud flag); no desktop-only yt-dlp default; no public Invidious default | Fail the build until identical; if owner selects Option C, record explicit parity break (not recommended) |
| **Android background** | Physical Android device(s), Bluetooth speaker, screen off/locked for 60 minutes; cover playback, lock-screen/media notification controls, headset/Bluetooth controls, audio focus loss/regain (call/notification), Doze/App Standby, and next-track prefetch/resolve while backgrounded | Playback continues for 60 minutes with no service kill/crash; media notification and system/Bluetooth controls work; audio focus handled correctly; next-track resolution succeeds in background within latency target | Fix `MediaSessionService`/FGS architecture and retest; **robust background is an MVP requirement**, so M0 is blocked until passed |
| **API availability / auth evidence** | Record token lifecycle/timings, Invidious endpoint statuses, error/429 samples and redacted logs | Evidence retained in M0 gate register (redacted); no secrets or signed stream URLs in logs | Re-run after fixes; do not mark M0 passed without dated evidence |
| **Pure-Rust crate spike (separate, non-blocking)** | Timeboxed spike on 10 current YouTube tracks using a pinned crate (start with `rusty_ytdl`); check 403s, signature/`n` handling, search results and maintenance signal | ≥ 90% playable and no 403/JS-challenge failures; active maintenance | Keep experimental only; do not ship in MVP or treat as fallback |

**M0 exit recommendation**: pass the shared API-only gates above for Option A, or explicitly reopen
Option B with a timeboxed embedded-extractor spike if Option A cannot meet the corpus/availability
thresholds. Option C requires a deliberate owner decision to break parity and is not recommended.
Resolver companion work stays out of MVP.

## 11. Sources (accessed 2026-12-25)

- Invidious API docs: https://docs.invidious.io/api/
- Invidious instances docs: https://docs.invidious.io/instances/
- Invidious instances JSON snapshot: https://api.invidious.io/instances.json
- Invidious URL parameters (`local=true`): https://docs.invidious.io/url-parameters/
- Invidious installation: https://docs.invidious.io/installation/
- Invidious source (`videos.cr`): https://github.com/iv-org/invidious/blob/master/src/invidious/routes/api/v1/videos.cr
- Invidious README (disclaimer, AGPL): https://github.com/iv-org/invidious
- Invidious issue #4734 (public instance shortage context): https://github.com/iv-org/invidious/issues/4734
- SoundCloud API guide (OAuth 2.1/PKCE, endpoints, streaming): https://developers.soundcloud.com/docs/api/guide
- SoundCloud app registration (Artist Pro, CLI, secret handling): https://developers.soundcloud.com/docs/api/register-app
- SoundCloud rate limits: https://developers.soundcloud.com/docs/api/rate-limits
- SoundCloud API Terms of Use: https://developers.soundcloud.com/docs/api/terms-of-use
- SoundCloud OpenAPI YAML: https://github.com/soundcloud/api/blob/master/openapi/api.yaml
- crates.io `rusty_ytdl`: https://crates.io/crates/rusty_ytdl and API https://crates.io/api/v1/crates/rusty_ytdl
- `rusty_ytdl` repo/issues: https://github.com/Mithronn/rusty-ytdl (issues #53, #52)
- crates.io `youtube-dl`: https://crates.io/crates/youtube-dl and API https://crates.io/api/v1/crates/youtube-dl
- `youtube-dl-rs` repo: https://github.com/GyrosOfWar/youtube-dl-rs
- crates.io `rustube`: https://crates.io/crates/rustube and API https://crates.io/api/v1/crates/rustube
- `rustube` repo/issues: https://github.com/DzenanJupic/rustube (issues #84, #81, #78, #76)
- Android 10 behavior changes (W^X / no exec from app home): https://developer.android.com/about/versions/10/behavior-changes-10
- Android foreground services overview: https://developer.android.com/develop/background-work/services/fgs
- Android foreground service types (`mediaPlayback`): https://developer.android.com/develop/background-work/services/fgs/service-types
- Android 14 foreground service types required: https://developer.android.com/about/versions/14/changes/fgs-types-required
- Android FGS background-start restrictions: https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start
- Android Media3 background playback (`MediaSessionService`): https://developer.android.com/media/media3/session/background-playback
- Android audio focus: https://developer.android.com/media/optimize/audio-focus
- Android Doze and App Standby: https://developer.android.com/training/monitoring-device-state/doze-standby
- Apple App Review Guidelines (2.5.2, 5.2.3): https://developer.apple.com/app-store/review/guidelines/
- yt-dlp EJS wiki: https://github.com/yt-dlp/yt-dlp/wiki/EJS
- yt-dlp README dependencies: https://github.com/yt-dlp/yt-dlp#dependencies
- Chaquopy Android docs: https://chaquo.com/chaquopy/doc/current/android.html
- YouTube Terms of Service: https://www.youtube.com/t/terms
- YouTube API Services Terms of Service: https://developers.google.com/youtube/terms/api-services-terms-of-service
- YouTube Data API videos resource: https://developers.google.com/youtube/v3/docs/videos
