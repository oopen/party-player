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
//! - [`SoundCloudAnonProvider`] is the default no-auth SoundCloud provider backed by the
//!   `rsoundcloud` crate (search plus bounded HLS/progressive downloads with SHA-256). It needs
//!   no developer app or token, matching the zero-configuration YouTube path.
//! - [`SoundCloudProvider`] is an optional official SoundCloud API provider with OAuth 2.1 +
//!   PKCE, kept for hosts that have approved developer credentials.
//!
//! The offline test suite isolates pure parsing and download logic; live provider probes are
//! ignored and require outbound network access.

pub mod download;
pub mod innertube;
pub mod invidious;
pub mod lyrics;
pub mod provider;
pub mod soundcloud;
pub mod soundcloud_anon;
pub mod streaming;
pub mod thumbnail;
pub mod yt_dlp;

pub use download::{
    DownloadSummary, MAX_AUDIO_BYTES, audio_file_extension, cleanup_partial_downloads,
    download_to_file, validate_download_url,
};
pub use innertube::{
    DownloadedAudio, InnertubeAudioStream, InnertubeDownloadJob, InnertubeProvider,
    normalize_video_id, parse_duration_label,
};
pub use invidious::{
    DEFAULT_TIMEOUT_SECS, HttpGet, HttpResponse, InvidiousConfig, InvidiousHealth,
    InvidiousProvider, UreqHttpGet,
};
pub use lyrics::{
    LYRICS_SOURCE, LyricsClient, LyricsLine, LyricsResult, LyricsStatus,
    fetch_youtube_track_metadata, parse_lrc,
};
pub use provider::{
    MAX_QUERY_CHARS, MAX_SEARCH_LIMIT, MIN_SEARCH_LIMIT, MediaError, MediaProvider, SearchPage,
    SearchRequest, SearchResult, TrackMetadata, ValidatedSearch,
};
pub use soundcloud::{
    PkcePair, SoundCloudAuth, SoundCloudConfig, SoundCloudHttp, SoundCloudHttpRequest,
    SoundCloudHttpResponse, SoundCloudProvider, SoundCloudStream, SoundCloudTokens,
    UreqSoundCloudHttp,
};
pub use soundcloud_anon::{
    DownloadProgress, HlsPlaylist, SoundCloudAnonDownload, SoundCloudAnonProvider,
    SoundCloudAnonStream, SoundCloudDownloadJob, SoundCloudDownloadStart, TranscodingKind,
};
pub use streaming::{GrowingFile, GrowingFileReader, GrowingFileWriter, WaitOutcome};
pub use thumbnail::{
    MAX_THUMBNAIL_BYTES, download_thumbnail_to_file, thumbnail_content_type,
    validate_thumbnail_url, youtube_thumbnail_url, youtube_thumbnail_urls,
};
pub use yt_dlp::{CommandOutput, CommandRunner, ProcessRunner, YtDlpProvider};
