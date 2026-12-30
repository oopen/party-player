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

pub mod discovery;
pub mod download;
pub mod http;
pub mod innertube;
pub mod invidious;
pub mod lyrics;
pub mod provider;
pub mod soundcloud;
pub mod soundcloud_anon;
pub mod streaming;
pub mod thumbnail;
pub mod urls;
pub mod yt_dlp;

pub use discovery::{
    ARTIST_SIMILARITY_MIN, AlbumGroup, AlbumGroupEntry, DURATION_MAX_DIFF_SECS,
    DURATION_RELAXED_DIFF_SECS, DURATION_RELAXED_RATIO, HIGH_QUALITY_BITRATE_KBPS,
    MEDIUM_QUALITY_BITRATE_KBPS, MergeCandidate, MergedResult, MergedSource, NormalizedTrack,
    PROVIDER_LOOKUP_CONCURRENCY, QUALITY_BATCH_MAX, QualityInfo, QualityTier,
    SHORT_TITLE_SIMILARITY_MIN_CHARS, TITLE_SIMILARITY_MIN, album_group_key, artist_matches,
    best_quality, bitrate_tier, build_merged_result, durations_compatible, group_albums,
    jaro_winkler, merge_candidate, merge_key_for, mime_to_codec_container, normalize_artist_key,
    normalize_track, normalize_words, quality_from_extension, quality_from_local_properties,
    quality_from_mime, quality_from_transcoding, quality_score, split_artists, tracks_match,
    variant_keys_from_phrase,
};
pub use http::{
    CONTROL_TIMEOUT_SECS, DOWNLOAD_TIMEOUT_SECS, HttpProfile, MANIFEST_TIMEOUT_SECS,
    SharedHttpClients, THUMBNAIL_TIMEOUT_SECS, shared_http_agent, shared_http_clients,
    status_is_success,
};

pub use download::{
    DownloadSummary, MAX_AUDIO_BYTES, audio_file_extension, cleanup_partial_downloads,
    download_to_file, download_to_file_with_agent, validate_download_url,
};
pub use innertube::{
    DownloadedAudio, InnertubeAudioStream, InnertubeDownloadJob, InnertubeProvider,
    ProviderSuggestionItem, normalize_video_id, parse_duration_label,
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
    resolve_soundcloud_permalink_url, transcoding_quality,
};
pub use streaming::{GrowingFile, GrowingFileReader, GrowingFileWriter, WaitOutcome};
pub use thumbnail::{
    MAX_THUMBNAIL_BYTES, download_thumbnail_to_file, download_thumbnail_to_file_with_agent,
    thumbnail_content_type, validate_thumbnail_url, youtube_thumbnail_url, youtube_thumbnail_urls,
};
pub use urls::{
    MAX_MUSIC_URL_CHARS, MAX_SOUNDCLOUD_REDIRECTS, ParsedMusicUrl, ResolvedUrlTrack,
    SOUNDCLOUD_CANONICAL_HOST, SOUNDCLOUD_PROVIDER, SOUNDCLOUD_SHORT_HOST, UrlParseError,
    YOUTUBE_CANONICAL_HOST, YOUTUBE_PROVIDER, canonical_youtube_url, is_supported_music_url,
    parse_music_url, resolve_soundcloud_redirect_target,
};
pub use yt_dlp::{CommandOutput, CommandRunner, ProcessRunner, YtDlpProvider};
