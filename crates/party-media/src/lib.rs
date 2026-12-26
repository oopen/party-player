//! `party-media` — media search and metadata providers for party-player.
//!
//! This crate covers provider-agnostic search and metadata, with three provider backends:
//!
//! - [`InnertubeProvider`] runs the pure-Rust `innertube-rs` InnerTube client in-process
//!   (shared desktop + Android path; search and audio-only stream resolution).
//! - [`YtDlpProvider`] runs a managed `yt-dlp` binary without a shell and parses
//!   `ytsearch<limit>:<query>` JSON-lines output into [`SearchResult`] values (desktop/legacy).
//! - [`InvidiousProvider`] is an optional provider, disabled by default and constructed only when
//!   the Host explicitly configures an instance URL. It never rotates instances or consumes
//!   public instance lists.
//! - [`SoundCloudProvider`] uses the official SoundCloud API with OAuth 2.1 + PKCE, backed by an
//!   injectable HTTP transport; downloads from resolved stream URLs need authenticated fetches
//!   and are outside this module.
//!
//! Audio download, caching, loudness analysis and rhythm analysis are not part of this crate yet.
//! The test suite is fully offline: provider network paths are isolated behind injectable
//! transports or exercised through pure parsing helpers.

pub mod download;
pub mod innertube;
pub mod invidious;
pub mod provider;
pub mod soundcloud;
pub mod yt_dlp;

pub use download::{
    DownloadSummary, MAX_AUDIO_BYTES, audio_file_extension, download_to_file, validate_download_url,
};
pub use innertube::{
    DownloadedAudio, InnertubeAudioStream, InnertubeProvider, normalize_video_id,
    parse_duration_label,
};
pub use invidious::{
    DEFAULT_TIMEOUT_SECS, HttpGet, HttpResponse, InvidiousConfig, InvidiousHealth,
    InvidiousProvider, UreqHttpGet,
};
pub use provider::{
    MAX_QUERY_CHARS, MAX_SEARCH_LIMIT, MIN_SEARCH_LIMIT, MediaError, MediaProvider, SearchRequest,
    SearchResult, ValidatedSearch,
};
pub use soundcloud::{
    PkcePair, SoundCloudAuth, SoundCloudConfig, SoundCloudHttp, SoundCloudHttpRequest,
    SoundCloudHttpResponse, SoundCloudProvider, SoundCloudStream, SoundCloudTokens,
    UreqSoundCloudHttp,
};
pub use yt_dlp::{CommandOutput, CommandRunner, ProcessRunner, YtDlpProvider};
