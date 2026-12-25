# Spike: `innertube-rs` 0.15.0 as shared YouTube provider (desktop + Android)

- **Date**: 2026-12-25
- **Branch / worktree**: `feature/innertube-spike` (worktree `.worktrees/innertube-spike`)
- **Status**: Research complete; input for an ADR / owner decision. No production code changed.
- **Related**: [ADR 0001 D5](../adr/0001-foundation-decisions.md), [M0 gates G1](../m0-gates.md),
  [Architecture](../architecture.md), [Constitution](../../.specify/memory/constitution.md)
- **Question**: Can `innertube-rs` replace `yt-dlp` as the shared YouTube provider for desktop
  and Android, given the strict desktop/Android feature-parity constraint, the fact that managed
  `yt-dlp` binaries cannot execute on Android, and the requirement that phones work standalone
  via APIs? Linux arm64 is the first build target.

## 0. Verdict (short)

**Conditional go** for adopting `innertube-rs` behind a `MediaProvider` abstraction as the
*default YouTube provider on desktop + Android*, pinned to an exact version and with a fallback
path. **No-go** for removing `yt-dlp` or claiming desktop/Android parity on the basis of this
spike alone.

- The crate is real and works on the target Linux arm64 host: `Innertube::new` took
  1.0–1.1 s, search 0.81–0.93 s, video metadata 0.35–0.37 s, and highest-bitrate audio-only
  stream URL resolution 0.34–0.37 s. The resolved URL returned HTTP 200/206
  (`audio/webm`, Opus, itag 251, 5,216,064 bytes) and downloaded cleanly with no cookies,
  accounts, or PO token. No errors occurred in five runs (details in §2).
- It is also **very young and volatile**: first release 2026-08-24, 14 releases in four months,
  7 releases in December 2026 alone, `0.15.0` published *today* (2026-12-25, 8 downloads at the
  time of checking), 11 GitHub stars, one dominant maintainer, zero filed issues. It is a
  0.x port of YouTube.js that regex-parses YouTube's obfuscated player script and executes it
  in embedded QuickJS. It must be pinned, wrapped, audited and given a fallback.
- **Android is plausible but untested.** The library path uses no subprocesses; QuickJS, SQLite
  and `ring` are compiled from bundled C via `cc`, which is cross-compilable with the Android
  NDK, and TLS is rustls (no OpenSSL). This host has no Android SDK/NDK and no Android Rust
  target installed, so no Android build or run was performed.
- **`innertube-rs` is YouTube-only** (YouTube + YouTube Music endpoints). It does not replace
  `yt-dlp` for SoundCloud. Strict desktop/Android parity still needs an official SoundCloud API
  (or SoundCloud dropped from MVP); `yt-dlp` cannot be part of the shared parity path for it.
- Adopting it as primary changes ADR D5 and the constitution ("yt-dlp as primary media
  provider", optional providers "fall back to yt-dlp"), so an owner-approved ADR/constitution
  amendment is required before implementation.

## 1. Metadata, maturity and maintenance risk

### 1.1 crates.io facts (checked 2026-12-25)

| Field | Value |
|---|---|
| Crate | `innertube-rs` (latest `0.15.0`, `max_stable_version` `0.15.0`) |
| Description | "A fast, lightweight Rust port of YouTube.js (InnerTube API client)" |
| First published | `0.5.0` on 2026-08-24T02:25:47Z |
| `0.15.0` published | 2026-12-25T14:45:11Z (same day as this spike) |
| License (version metadata / repo) | MIT |
| Crate size / checksum | 608,451 bytes / `a04292d547fc0653b2d067a07da921d8af3a1d8989a8a9ae95505e6efb38821f` |
| Edition / MSRV / features | Rust 2021 / none declared (`rust_version: null`) / no Cargo features |
| Downloads | 3,727 total, 2,992 recent; `0.15.0`: 8; `0.14.1`: 374; `0.12.0`: 266; `0.10.1`: 440; `0.9.0`: 884; `0.6.0`: 1,576 |
| Links | repo `github.com/caya8205-2/innertube-rs`, docs `docs.rs/innertube-rs`, site `innertube-rs.caya.web.id` |

Version history (14 releases, all non-yanked, all MIT):

| Version | Published (UTC) | Notes |
|---|---|---|
| 0.5.0 | 2026-08-24 | first release |
| 0.6.0 | 2026-08-24 | same day |
| 0.7.0 | 2026-08-27 | |
| 0.8.0 | 2026-08-31 | |
| 0.9.0 | 2026-09-05 | |
| 0.10.0 | 2026-11-01 | |
| 0.10.1 | 2026-11-04 | |
| 0.11.0 | 2026-11-11 | |
| 0.12.0 | 2026-11-12 | |
| 0.12.1 | 2026-12-05 | |
| 0.13.0 | 2026-12-06 | |
| 0.14.0 | 2026-12-07 | |
| 0.14.1 | 2026-12-08 | 374 downloads (most-used recent release) |
| 0.15.0 | 2026-12-25 | published today; 8 downloads at check; only new commit since 0.14.1 is the bump + CLI Firefox cookie support |

### 1.2 GitHub and maintainer

- Repo created 2026-08-23; last push 2026-12-25T14:43:55Z. **11 stars, 4 forks, 0 watchers,
  4 open items** (all four are Dependabot PRs #55–#58). A GitHub issue search
  (`repo:caya8205-2/innertube-rs is:issue`) returns **0 issues ever filed**.
- Contributors: `caya8205-2` 180 commits, `ripdog` 22, `dependabot[bot]` 16, `benza-1156c` 12,
  `PierceLBrooks` 1. Effectively a **single-maintainer** project with no bus-factor cushion.
- Releases: `v0.15.0` 2026-12-25, `v0.14.1` 2026-12-08, `v0.14.0` 2026-12-07, `v0.13.0`
  2026-12-06, `v0.12.1` 2026-12-05.
- License file is MIT with `Copyright (c) 2021 LuanRT` and `Copyright (c) 2026 Caya8205`: it is a
  Rust port of [YouTube.js](https://github.com/LuanRT/YouTube.js). The packaged `CHANGELOG.md`
  is YouTube.js's changelog (starts at YouTube.js 18.0.0), not an `innertube-rs` changelog.
- The crate ships ~52,766 lines of Rust across 137 `.rs` files under `src/`, 18 `.proto` files,
  265 test attributes, a CLI binary `innertube`, and 41 examples. Only a small central path was
  audited in this spike (§1.4); the full crate was not line-by-line reviewed.

### 1.3 Documented claims and docs inconsistencies

README / live site (`innertube-rs.caya.web.id`) / docs.rs claims verified by reading the README
and source:

- "An asynchronous Rust client for YouTube's internal API (InnerTube), ported from YouTube.js."
- **Embedded decipher engine**: uses `rquickjs` to execute the player's `sig` decipher and
  `n-token` transformation in memory.
- **Async runtime**: `tokio` + `reqwest` with HTTP/2 multiplexing and rustls (no OpenSSL).
- **Stream extraction**: resolves direct HTTPS stream URLs with format filters for audio-only
  and video formats.
- **Endpoints**: Player, Search, Browse (channels, playlists), YouTube Music, Comments, Live
  Chat, Transcripts, OAuth. (This spike only exercised `Innertube::new`, `search`,
  `get_video_info`, `get_stream_url`, `get_streaming_data`; YouTube Music was not tested.)
- **No external subprocesses**: "single native binary without Node.js runtimes, Python
  interpreters, or `yt-dlp` subprocesses." Confirmed for the library path (§3.1).

Docs inconsistencies found:

- **docs.rs quickstart still shows a git dependency.** `docs.rs/innertube-rs/0.15.0` renders the
  crate-level docs from `src/lib.rs:9-16`:
  `innertube-rs = { git = "https://github.com/caya8205-2/innertube-rs" }`.
  The README, the live guide and GitHub `site/` instead show `cargo add innertube-rs` /
  `innertube-rs = "0.15.0"`. We will pin the crates.io release, never the git main branch.
- **Benchmarks on the site are vendor self-reported** (Windows x64): binary 10.3 MB vs yt-dlp
  22.5 MB; CLI `--help` cold start 31 ms vs 1.84 s (does not measure real client init; our
  `Innertube::new` takes ~1.0–1.1 s); video metadata 1.17 s vs 3.11 s; audio stream URL 1.16 s vs
  2.91 s. Not independently reproduced beyond our own Linux arm64 numbers in §2.
- The site's own disclaimer states the client uses YouTube's **undocumented** InnerTube API,
  "which may change without notice", and that users are responsible for ToS/copyright
  compliance.

### 1.4 Code-level audit notes for `0.15.0` (relevant to wrapping)

- `Innertube::new()` = `Session::create(SessionOptions::default())` + `Player::create(...)`.
  Init fetches `https://www.youtube.com/iframe_api` (to discover the player id),
  `.../s/player/<id>/player_es6.vflset/en_US/base.js` (player JS) and
  `https://www.youtube.com/sw.js_data` (bootstrap config, best-effort). It extracts
  `signatureTimestamp` and the `nsig` function by regex from `base.js`; failure to find the
  function name returns an error (`"Failed to find nsig function name in base.js"`), so client
  construction is coupled to YouTube's obfuscated player script and needs network access unless
  we later cache/vendor the script ourselves.
- `/player` has a fallback chain across YouTube clients (including `ANDROID_VR`, `IOS`) when
  playability/streams are missing. Optional cookies and `po_token` are supported via
  `SessionOptions`; our probe used none.
- **Side effects to contain in the wrapper:** `Session::create` calls `crate::log::load_dotenv()`
  when no cookie is supplied, which reads `.env` from the process CWD, `../.env`, or `.env` and
  sets *any* unset process environment variable from it; it also auto-reads `INNERTUBE_COOKIE` /
  `INNERTUBE_COOKIES` from the environment. A desktop app launched from a user-controlled
  directory could be influenced by a stray `.env`. Run with a controlled working directory /
  clean env, or patch this in a vendored copy.
- The internal `reqwest::Client` sets no request timeout (only HTTP/2 header-list size, cookie
  store, gzip/brotli). The wrapper must impose per-call timeouts and a circuit breaker.
- `get_stream_url` calls `get_video_info` internally (one extra `/player` request per resolve).
  `get_streaming_data` returns the full `StreamingFormat` (itag, mime, bitrate, content length,
  audio channels/rate) with the deciphered URL, which is more useful to `party-media` than the
  bare string from `get_stream_url`.
- Types are loose for callers: `SearchVideoItem.duration` is `Option<String>` (e.g. `"5:22"`),
  `VideoDetails.length_seconds` is a `String` (e.g. `"320"`), view counts are formatted strings.
  The wrapper must parse/normalize into our domain types.
- `rusqlite` with **bundled SQLite** is an unconditional dependency used only by
  `utils/firefox_cookies.rs` (reading a local Firefox cookie DB, not used by us); `tokio` is
  pulled with the `full` feature. Both add compile time and binary size to every consumer,
  including Android.
- `Innertube` is `Clone` (Arc-wrapped session/player) and is `Send + Sync` (compile-checked in
  the probe); concurrent resolves succeeded (§2.3).

### 1.5 Maturity and maintenance risk assessment

**Risk: high on maturity, acceptable only with containment.**

- 0.x API with 14 releases in 4 months and 7 in December alone; minor bumps in 0.x are
  potentially breaking. `0.15.0` is hours old with essentially no field usage.
- Single maintainer, 11 stars, 4 forks, 0 issues; abandonment, slow fixes to YouTube breaking
  changes, or a compromised release are realistic tail risks. The crate's own release cadence
  shows it is actively maintained *today*, which is the main positive signal.
- The crate fundamentally depends on undocumented YouTube behavior (InnerTube, `base.js`
  regexes, n-token, PO tokens). All providers in this class (yt-dlp, Invidious) share that
  fragility, but yt-dlp has a much larger contributor base and daily releases.
- The dependency tree is large: 185 package versions (180 crate names) for Linux including the
  probe and its direct deps; release build took 12m38s wall under a heavily loaded shared host
  (18m26s user CPU). Not a clean benchmark, but it is a noticeably heavier build than the
  current workspace.

**Required containment if adopted:** exact pin (`innertube-rs = "=0.15.0"` or whichever version
passes the gates) + committed `Cargo.lock`; wrap behind our `MediaProvider` trait so upstream
types do not leak; keep the ability to vendor/patch via `[patch.crates-io]`; review each bump
and its dependency diff; record licences/notices.

## 2. Live probe on Linux arm64

### 2.1 Environment and probe setup

- Host: `Linux VYK-ROCK 7.3.10-300.fc45.aarch64` (Fedora kernel, aarch64), `rustc`/`cargo`
  1.100.1. Outbound HTTPS to youtube.com works (`robots.txt` HTTP 200, 0.28 s).
- Scratch project (**not in the repo**): `/tmp/opencode/innertube-probe`.
  `Cargo.toml`: `innertube-rs = "=0.15.0"`, `tokio` (macros, rt-multi-thread, time),
  `reqwest` 0.12 (rustls-tls, stream), `url = "2"`.
- `cargo build --release`: `Finished release profile in 12m38s` (wall 12m38.6 s, user 18m26.4 s,
  sys 1m09.6 s) on a shared host under load average ~25. Resulting probe binary: 13,072,136 bytes
  (9,451,192 bytes stripped).
- Run artifacts: `/tmp/opencode/innertube-probe/run1` … `run5-concurrent` (`run.log`,
  `time.txt`, `stream-url.txt`, `head.txt`, `range-headers.txt`, `first-256k.bin`). Signed
  stream URLs are deliberately not copied into this report.

### 2.2 Exact API used (0.15.0)

```rust
use innertube_rs::{FormatFilter, FormatType, Innertube, QualityPreference, SearchResultItem};

let yt = Innertube::new().await?;                       // init: session + player JS + QuickJS
let results = yt.search("daft punk one more time", None).await?; // SearchResults { items, continuation_token, .. }
let info = yt.get_video_info("A2VpR8HahKc").await?;      // PlayerResponse { playability_status, video_details, streaming_data, .. }

let filter = FormatFilter {
    format_type: FormatType::AudioOnly,
    quality: QualityPreference::Highest,
    container: None,
};
let url: String = yt.get_stream_url("A2VpR8HahKc", &filter).await?;

// Extra: same selection plus format metadata
let fmt = yt.get_streaming_data("A2VpR8HahKc", &filter).await?; // StreamingFormat { itag, mime_type, bitrate, content_length, url, .. }
```

Note: in 0.15.0 `get_stream_url` takes `&FormatFilter` (the README examples also pass `&filter`;
passing by value would not compile). `SearchResultItem::Video(SearchVideoItem)` carries
`video_id`, `title`, `author`, `channel_id`, `duration: Option<String>`, `view_count:
Option<String>`, thumbnails.

### 2.3 Results (raw observations)

**Runs 1–3 (video `A2VpR8HahKc`, "Daft Punk - One More Time (Official Audio)")**

| Step | Run 1 | Run 2 | Run 3 |
|---|---|---|---|
| `Innertube::new()` | 1.112 s | 1.062 s | 1.035 s |
| `search("daft punk one more time", None)` | 0.881 s | 0.927 s | 0.810 s |
| search items (videos / channels / playlists) | 19 (17 / 0 / 2) | 19 (18 / 0 / 1) | 20 (19 / 0 / 1) |
| `get_video_info` | 0.373 s | 0.359 s | 0.374 s |
| `get_stream_url` | 0.366 s | 0.343 s | 0.373 s |
| `get_streaming_data` | 0.354 s | 0.371 s | 0.357 s |
| Process wall / max RSS | 3.15 s / 79,180 KB | 3.11 s / 76,160 KB | 2.99 s / 77,584 KB |

Run 1 process CPU: user 0.66 s, sys 0.04 s (whole process, all steps). Search result counts
fluctuate by one or two items between runs (YouTube ranking); the first two results are stable.

Search top results (run 1; runs 2–4 had the same top 2 and a different live-video third):

1. `FGBhQbmPwH8` — "Daft Punk - One More Time (Official Video)" — Daft Punk — 5:22 — 630,094,464 views
2. `A2VpR8HahKc` — "Daft Punk - One More Time (Official Audio)" — Daft Punk — 5:21 — 39,202,189 views
3. `fa5IWHDbftI` — "One More Time" — Daft Punk — 5:21 — 83,416,965 views (runs 2–4: `BMC8nTo5oJo`, "Daft Punk   One More Time (Live)", 2:37)

`get_video_info("A2VpR8HahKc")`:

- `playability_status = OK`, reason `None`; title `"Daft Punk - One More Time (Official Audio)"`,
  author `"Daft Punk"`, channel_id `UC_kRDKYUlrbtrSiyu5Tflg`, `length_seconds = "320"`,
  view_count `39,202,189`.
- `streaming_data`: `formats = 0`, `adaptive_formats = 23`, audio-only adaptive = 5,
  `hls_manifest_url` present, `dash_manifest_url` absent, `expires_in_seconds = 21540` (~5 h 59 m).
- Audio-only adaptive formats (all `direct_url=true`, `cipher=false`):

| itag | mime | bitrate (bps) | audio_quality | content_length (bytes) |
|---|---|---|---|---|
| 139 | `audio/mp4; codecs="mp4a.40.5"` | 50,174 | LOW | 1,955,086 |
| 140 | `audio/mp4; codecs="mp4a.40.2"` | 130,594 | MEDIUM | 5,186,748 |
| 249 | `audio/webm; codecs="opus"` | 60,567 | LOW | 2,077,598 |
| 250 | `audio/webm; codecs="opus"` | 77,979 | LOW | 2,712,007 |
| **251** | **`audio/webm; codecs="opus"`** | **145,805** | MEDIUM | **5,216,064** |

`get_stream_url` / `get_streaming_data` selected **itag 251** (highest bitrate; same format
`yt-dlp -f bestaudio` selected in the repo's G1 partial evidence, 4.97 MiB).

- URL: success, 1,163 chars, `https://rr1---sn-04poxu-5n0e.googlevideo.com/videoplayback?...`
  (query 1,104 chars), `has_sig=true`, `has_n=false`. `get_streaming_data`:
  `mime=audio/webm; codecs="opus"`, `bitrate=145805`, `content_length=5,216,064`,
  `approx_duration_ms=320401`, `audio_channels=2`, `audio_sample_rate=48000`.
- HTTP probe with `curl` against that URL:
  - `HEAD` → **HTTP 200**, `Content-Type: audio/webm`, `Content-Length: 5,216,064`,
    `Accept-Ranges: bytes`, `Server: gvs 1.0`, 0.064 s.
  - `GET Range: bytes=0-262143` → **HTTP 206**, `Content-Range: bytes 0-262143/5216064`,
    262,144 bytes in 0.117 s (~2.24 MB/s), `content_type=audio/webm`.
  - First bytes: `1a 45 df a3 9f 42 86 81 ...` (EBML/WebM header; `file` → "WebM").
  - `ffprobe` on the partial 256 KiB file: `codec_name=opus`, `sample_rate=48000`,
    `channels=2`, `format_name=matroska,webm`, `duration=320.401000`.

**Extra track — `FGBhQbmPwH8` (Official Video, run 4)**

- Init 1.061 s, search 0.805 s, `get_video_info` 0.350 s (OK, 321 s, 17 adaptive formats,
  5 audio-only), `get_stream_url` 0.351 s, `get_streaming_data` 0.350 s.
- Selected itag 251: `audio/webm; codecs="opus"`, 153,905 bps, 5,412,391 bytes, 321,421 ms.
  URL 1,199 chars, `has_sig=true`, `has_n=false`.
- `HEAD` → HTTP 200 `audio/webm`, `Content-Length: 5,412,391` (0.049 s); ranged GET
  `0-131071` → HTTP 206, 131,072 bytes in 0.103 s (~1.28 MB/s), WebM magic bytes.
- Process wall 2.96 s, max RSS 76,480 KB.

**Concurrency check (run 5)**

- Compile-time assertion `Innertube: Send + Sync` passes.
- Four concurrent `get_stream_url` calls on `Arc<Innertube>` (`A2VpR8HahKc`, `FGBhQbmPwH8`,
  `dQw4w9WgXcQ`, `A2VpR8HahKc`): **4 ok, 0 fail**, 0.421–0.478 s each, 0.501 s total wall.
  Init in this run took 3.058 s (host was heavily loaded at that moment; baseline init is
  1.0–1.1 s).

**Errors:** none in any run. No HTTP 403, no BotGuard/PO-token challenge, no login/cookie
required. `n=` was absent from all resolved URLs; only `sig=` was present (the n-token code path
exists in the crate but was not exercised here).

### 2.4 Interpretation

- On the first target (Linux arm64) the crate does what we need for YouTube: typed search,
  metadata, and a directly downloadable best-bitrate audio-only URL, faster than the repo's
  existing yt-dlp G1 probe (yt-dlp: 2.43 s search for 3 results, 11.48 s download including a
  server-mandated 4 s sleep). Init cost (~1.0–1.1 s) is paid once per client; resolve is
  ~0.7 s cold (metadata + URL) and ~0.35 s per extra call. RSS of the whole probe process was
  ~76–79 MiB.
- Caveat: two video IDs and one query on one network on one day is a smoke test, not a
  corpus. `n=`-protected URLs, PO-token/BotGuard challenges, age/region-restricted or
  VEVO/live/long-form tracks, and multi-hour reliability are not covered here.

## 3. Android feasibility

### 3.1 Dependency and native-code analysis (static, no Android build)

Resolved Linux graph: 185 package versions / 180 crate names. Key points for Android:

- **No external runtime or subprocess on device.** QuickJS is compiled into the binary:
  `rquickjs-sys 0.14.0` vendors QuickJS C sources (57 files, ~5 MB) and compiles
  `libquickjs.a` via `cc`; `rquickjs` 0.14 `parallel` feature makes contexts `Send + Sync`
  behind a runtime lock. In the crate's `src/`, `std::process` appears only as `exit` in the CLI
  binary and `process::id()` in the Firefox cookie helper; there is no `Command::new` in the
  library path. No Python, Node, Deno or yt-dlp needed.
- **Other C code compiled by `cc`:** `libsqlite3-sys 0.41.0` with `bundled` SQLite (pulled in
  unconditionally by `rusqlite 0.44` for the Firefox cookie reader, unused by us) and
  `ring 0.17.14` (rustls crypto; no OpenSSL). `ring`, SQLite and QuickJS all support Android
  targets and are built with the NDK clang when cross-compiling; `cc` respects
  `CC_<target>`/`AR_<target>` or cargo-ndk.
- **Build-time host tooling:** `prost-build 0.14` + `protoc-bin-vendored 3.3.0` run a vendored
  `protoc` on the build host (host Linux aarch64 package is present here). `rquickjs-sys`'s
  WASI-SDK download logic only applies to wasm targets; native/Android builds compile the
  bundled C directly.
- **TLS/HTTP:** `reqwest 0.12` + `rustls 0.23` + `ring`, `hyper` HTTP/2, `tokio` (crate enables
  `tokio` `full`). Nothing here requires an external runtime; `tokio`'s `process`/`signal`
  feature code compiles on Android even though we would not use it.
- **No `android` blockers found in code**, but also no CI job or documented Android support in
  the crate. Real Android compilation of the three C components, app size impact, and runtime
  behavior of QuickJS on a phone are unverified.

### 3.2 Host capability check (what this machine has)

- `rustup target list --installed` → only `aarch64-unknown-linux-gnu`; the Android std
  libraries (`aarch64-linux-android`, etc.) are **not installed**.
- `ANDROID_HOME`, `ANDROID_SDK_ROOT`, `ANDROID_NDK_HOME` are unset; no `adb`, `sdkmanager`,
  `ndk-build` or `aarch64-linux-android-clang` in `PATH`; no SDK/NDK directories in common
  locations. `clang` is present (host only).

### 3.3 What is untested and required before any Android parity claim

**Real Android build and run are untested.** Required for the Android gate:

1. Install Rust target `aarch64-linux-android` + Android NDK; cross-compile `innertube-rs`
   (QuickJS, SQLite, `ring` via `cc` with NDK clang/linker, e.g. via cargo-ndk or explicit
   `CC_*`/`AR_*`/linker env) into the Android app (Tauri/Android or the chosen mobile shell).
2. On a real arm64 Android device/emulator: run init, search, metadata, stream URL resolution,
   and download/play a track; measure init time, per-call latency, memory, CPU, binary size and
   app startup impact on a phone.
3. Verify YouTube Music/alternate endpoints if in scope, and verify behavior on mobile
   networks (IPv6, carrier DNS, TLS) and after network loss during init (init fails without
   network unless base.js is cached/patched).
4. Review store policy: embedding QuickJS to execute a player script downloaded at runtime is
   an embedded-interpreter/dynamic-code pattern. Google Play's dynamic-code/deceptive-behavior
   policies and, if iOS is ever un-deferred, App Store guideline 2.5.2 (apps should be
   self-contained; no downloaded code that changes features) are potential review risks. This
   is not legal advice; owner/legal sign-off is needed before store submission. iOS remains
   deferred in the current scope.

## 4. Comparison: `innertube-rs` vs `yt-dlp` vs Invidious

| Dimension | `innertube-rs` 0.15.0 | `yt-dlp` (managed toolchain) | Invidious (host-configured instance) |
|---|---|---|---|
| Integration | Rust library in-process (async `tokio`/`reqwest`) | External Python/PyInstaller binary spawned per call; needs Deno JS runtime for YouTube | HTTP API on a host-run instance; app is only a client |
| Platforms | Compiles for desktop targets; Android plausible (embedded C via NDK), **untested** | Desktop only; managed binaries **cannot execute on Android** | Any platform that can speak HTTP, including Android; standalone phone needs network to the instance |
| Sources | **YouTube + YouTube Music only** | YouTube, **SoundCloud**, and many other sites | YouTube only |
| Search | Native typed YouTube search (videos/channels/playlists, continuation, filters) | `ytsearch…` via subprocess and output parsing | `/api/v1/search` via instance |
| Metadata | Native `PlayerResponse`/`VideoDetails`/`SearchResults` (some string-typed fields) | Rich JSON (`-J`) via subprocess | JSON via instance |
| Audio stream resolution | In-process: selects highest-bitrate audio-only format, applies sig/n decipher in embedded QuickJS, returns googlevideo URL | Mature extractor + JS runtime; can mux/post-process with FFmpeg | Instance resolves and proxies/redirects audio (`itag=140/251` etc.) |
| PO token / BotGuard / JS churn | Executes fetched `base.js` in QuickJS; regex-derived `nsig`; supports optional cookies/`po_token`, but none by default; no challenge hit in our probe | Large community + frequent releases; Deno runtime + cookies/PO-token options; G1 partial evidence: 3 search results in 2.43 s, 251 download 4.97 MiB in 11.48 s (incl. 4 s server sleep) | Instance operator carries extraction/blocking burden; public instances are often blocked/rate-limited; ours would be host-configured only |
| Legality / ToS | Unofficial InnerTube API; same risk class as yt-dlp; vendor explicitly disclaims ToS responsibility | Unofficial site APIs; same risk class; widely used but not authorized by YouTube | Unofficial YouTube extraction on the instance; same class, plus instance operator's privacy/abuse exposure; AGPL obligations if we self-host |
| Reliability | One smoke test passed; regex-coupled to YouTube `base.js`; no track record | High: daily/nightly releases, massive user base, handles many edge cases; still breaks when YouTube changes | Depends entirely on instance maintenance and YouTube blocking; acceptable only as explicit host opt-in fallback |
| Maturity / maintenance | 4 months old, 0.x, 14 releases (7 in Dec 2026), 11 stars, 1 maintainer, 0 filed issues | Years old, huge contributor base, nightly + stable channels, managed by our toolchain (G5) | Mature project, but requires hosting/operating a server; public instance health varies |
| Size / CPU | Built into app: 185 package versions, release build ~12.6 min (loaded host), stripped probe ~9.0 MiB, RSS ~76–79 MiB, init ~1.0–1.1 s, user CPU 0.66 s/run; includes unused SQLite | External downloads: yt-dlp ~40.6 MB + Deno ~40.8 MB (toolchain root 123 MB after yt-dlp + Deno installs, before FFmpeg); per-call Python/Deno process startup | Near-zero local compute; all extraction on instance; network RTT to instance |
| Licences | Crate + YouTube.js port: MIT (keep both copyright notices); deps MIT/Apache-2.0/ISC/BSD; QuickJS MIT; SQLite public domain; `ring` Apache-2.0 AND ISC | yt-dlp Unlicense + bundled third-party notices; Deno MIT | Invidious AGPL-3.0 (matters if we host/modify an instance, not merely calling one) |

**SoundCloud:** none of `innertube-rs` or Invidious covers it. `yt-dlp` covers it only on
desktop, so it cannot be part of a desktop/Android parity path. For parity, SoundCloud must move
to the official SoundCloud API (both platforms; requires app registration/credentials and
ToS-compliant API use; likely a reduced feature set vs yt-dlp) or be removed from the MVP scope.

**Multi-site coverage:** `innertube-rs` is a YouTube-only replacement. If arbitrary other sites
are ever required, that is a separate provider decision; `yt-dlp` remains the only broad
extractor here and is desktop-only.

## 5. Recommendation and go/no-go criteria

### 5.1 Recommendation

**Conditional go** for adopting `innertube-rs` as the default shared **YouTube** provider on
desktop + Android, behind our `MediaProvider` trait, pinned to an exact version. It is the only
candidate that delivers standalone, in-process YouTube search + metadata + audio resolution on
both desktop and Android with no managed binary or host server, and it passed the Linux arm64
smoke probe cleanly.

**It is not yet proven** for production parity. Keep `yt-dlp` as an optional desktop legacy
provider/fallback during the gate period; if adopted, `yt-dlp` is removed from the MVP parity
path (it becomes an optional legacy desktop fallback or is dropped, with the toolchain/D5/
constitution updated accordingly).

### 5.2 Go/no-go criteria (all required before making it the default)

1. **Smoke probe on target Linux arm64 — PASSED (this spike).** Init, search, metadata, stream
   URL, and byte-range download succeeded without cookies; exact API/version recorded.
2. **YouTube corpus gate (desktop, real network).** Run ≥ 30 tracks (official audio/video,
   remixes, live, long-form, Shorts/Music if in scope, some older/VEVO/Vevo-like and non-English
   content; no cookies/accounts). Go if **≥ 90% resolve to playable audio on first attempt**,
   **p95 resolve latency ≤ 15 s** (including any init amortized as configured), and failures are
   classified. Repeat over a stability window (e.g. 14 days or ≥ 5 observed `base.js`/player
   changes) with ≥ 90% init+resolve success; a single regex-breaking YouTube change must not
   brick the provider without fallback.
3. **Android build + run spike.** Cross-compile with NDK for `aarch64-linux-android`, install and
   run on a real device or emulator, and pass search/metadata/resolve/download. Record binary
   size, RAM, CPU, init time and cold-start impact on the phone. Get owner/legal sign-off on
   embedded-QuickJS/dynamic-code store policy risk; no Android parity claim before this gate.
4. **Fallback + robustness gate.** `party-media` wraps the provider with per-call timeouts
   (the crate has none), circuit breaker, health check, error classification, signed-URL
   redaction in logs, URL expiry handling (`expires_in_seconds` ~6 h), and a working fallback:
   host-configured Invidious (off by default, validated, no public-instance rotation) on both
   platforms and optionally desktop `yt-dlp`. Android has no `yt-dlp` fallback, so the failure
   path there must be Invidious-if-configured or a clear per-track error with queue
   continuation. Fallback must be tested by fault injection (network failure, player-JS parse
   failure, expired URL, HTTP 403).
5. **Supply-chain and containment gate.** Pin `innertube-rs = "=x.y.z"` in workspace
   `Cargo.toml` + commit `Cargo.lock`; review each bump and dependency diff; add third-party
   notices (MIT for `innertube-rs` incl. YouTube.js copyright, QuickJS MIT, `ring`
   Apache-2.0/ISC, SQLite public domain, other MIT/Apache/BSD deps); document a patch/vendor
   contingency for the single-maintainer risk; contain or patch the `.env`/env-cookie side
   effects, the unused bundled-SQLite dependency and the missing timeouts.
6. **SoundCloud parity decision.** Choose either the official SoundCloud API on desktop +
   Android (preferred for parity) or drop SoundCloud from MVP. `yt-dlp` cannot be used for
   SoundCloud in the shared parity path; an Invidious-only fallback does not cover it either.

### 5.3 If the decision is go

- Introduce `innertube-rs` as `YoutubeInnertubeProvider` implementing `MediaProvider` in
  `party-media`; keep provider types private to the crate adapter.
- Make it the default YouTube provider on desktop and Android; `yt-dlp` becomes optional/legacy
  desktop fallback (not installed/needed on Android; if retained on desktop, keep its managed
  toolchain path and fallback ordering explicit). Deno is only needed if desktop `yt-dlp`
  fallback is retained.
- Ship host-configured Invidious as the opt-in fallback for YouTube on both platforms, never
  rotating over public instances.
- Amend ADR D5 and the constitution's "yt-dlp as primary media provider" clause through the
  documented governance process (owner approval) before merging implementation.
- Add a CI/manual smoke job against the pinned crate (live YouTube canary) so player-script
  breakage is detected quickly, plus a fast offline test suite for the wrapper.

### 5.4 If the gates fail (no-go)

Do not adopt `innertube-rs` as the shared default. Fall back to the documented alternatives:
host-configured **Invidious** for YouTube on desktop + Android (opt-in, health-checked, no
public rotation), official **SoundCloud API** for SoundCloud (or defer SoundCloud from MVP),
keep `yt-dlp` only as an optional desktop legacy provider if still wanted, and re-baseline the
G1 gate and scope with the owner. A no-go on Android cross-compilation or on the corpus/
stability gates specifically blocks any claim of desktop/Android YouTube parity.

## 6. Limitations of this spike

- One network, one day, two video IDs (`A2VpR8HahKc`, `FGBhQbmPwH8`) and one search query; no
  ≥ 30-track corpus, no SoundCloud, no YouTube Music, no OAuth/cookies/PO-token challenge, no
  age/region restrictions, no live streams or long-form endurance run.
- No Android build or device run (host lacks NDK/SDK and Rust Android target); Android
  feasibility is from static dependency/source inspection only.
- No playback integration (`party-audio`), caching, prefetch or expiry-refresh testing; signed
  URL lifetime (~6 h from `expires_in_seconds`) was observed but not exercised to expiry.
- Timings are wall-clock on a shared, heavily loaded host (load average ~25 during the build
  and parts of the probe runs); treat them as indicative. The build time is not a clean
  benchmark and vendor benchmark figures were not independently reproduced.
- Crate source audit was targeted (init, session, decipher, player, format selection, cookie
  helper), not a full security review of ~52.8k lines and its transitive dependencies.

## 7. Raw artifacts and reproduction (scratch, not committed)

- Scratch project: `/tmp/opencode/innertube-probe/` (`Cargo.toml`, `src/main.rs`,
  `target/release/innertube-probe`).
- Probe logs and curl captures: `/tmp/opencode/innertube-probe/run1` … `run4-video`
  (`run.log`, `time.txt`, `stream-url.txt`, `head.txt`, `range-headers.txt`,
  `first-256k.bin` / `first-128k.bin`), `run5-concurrent/run.log`.
- Metadata snapshots (crates.io/GitHub/docs): `/tmp/opencode/spike-meta/` (`crate.json`,
  `versions.json`, `gh.json`, `gh-issues.json`, `gh-only-issues.json`, `docsrs.html`,
  `site-guide.js`, `tree-licenses.txt`).
- Commands (abridged):
  - `cargo build --release` in `/tmp/opencode/innertube-probe`
  - `./target/release/innertube-probe` (default `A2VpR8HahKc`), `... FGBhQbmPwH8`,
    `... --concurrent`
  - `curl -sS -I "$URL"`, `curl -sS -r 0-262143 -D range-headers.txt -o first-256k.bin "$URL"`,
    `file first-256k.bin`, `ffprobe ... first-256k.bin`
- Nothing from `/tmp/opencode` is committed; the only committed file is this report.
