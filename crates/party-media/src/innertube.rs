//! YouTube provider backed by `innertube-rs` (pure-Rust InnerTube client).
//!
//! This provider runs fully in-process on desktop and Android (no yt-dlp binary, no Python or
//! Node.js subprocess). Search and audio stream resolution are exposed through the synchronous
//! [`MediaProvider`] contract; a small Tokio runtime owned by the provider drives the async
//! `innertube-rs` client.
//!
//! Search, highest-quality audio-only stream resolution and authenticated media downloads are
//! performed with the same in-process `innertube-rs` session/HTTP client. YouTube signed stream
//! URLs reject separate generic HTTP clients (403), so downloads always travel through the
//! session client that obtained the URL. On 403 the downloader retries the default client once
//! with a fresh URL, then falls back across alternate InnerTube clients (VISIONOS, ANDROID_VR,
//! ANDROID, ANDROID_MUSIC, MWEB, iOS, TVHTML5, WEB_EMBEDDED_PLAYER) and the audio formats they
//! expose.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use innertube_rs::endpoints::player::resolve_stream_url_full;
use innertube_rs::models::search::SearchVideoItem;
use innertube_rs::{
    FormatFilter, FormatType, GetVideoInfoOptions, Innertube, QualityPreference, SearchResultItem,
    SessionOptions, StreamingData, StreamingFormat, VideoInfo, constants::clients,
};
use sha2::{Digest, Sha256};
use tokio::runtime::{Builder, Runtime};

use crate::discovery::{
    QualityInfo, QualityTier, best_quality, bitrate_tier, mime_to_codec_container,
};
use crate::download::DownloadSummary;
use crate::provider::{
    MediaError, MediaProvider, SearchPage, SearchRequest, SearchResult, clamp_limit,
    normalize_query, trimmed_non_empty,
};
use crate::soundcloud_anon::DownloadProgress;
use crate::streaming::{GrowingFile, GrowingFileWriter};
use crate::urls::{ResolvedUrlTrack, YOUTUBE_PROVIDER};

const PROVIDER_NAME: &str = "innertube";
const STREAM_ACCEPT: &str = "*/*";
const MAX_DIAGNOSTIC_CHARS: usize = 320;
const MAX_FORMATS_PER_CLIENT: usize = 2;
const PROBE_VIDEO_ID: &str = "jNQXAC9IVRw";
const PROBE_RANGE_END: u64 = 1023;
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Alternate clients tried when the default session can resolve formats but the media URL is
/// refused (403). Explicit clients use `innertube-rs`' own client context adjustment and media
/// headers. Some constants use legacy names; [`resolve_client_alias`] maps them to the aliases
/// accepted by `innertube-rs` (`ANDROID_MUSIC` -> `YTMUSIC_ANDROID`, `TVHTML5` -> `TV`,
/// `WEB_EMBEDDED_PLAYER` -> `WEB_EMBEDDED`).
const FALLBACK_CLIENTS: &[&str] = &[
    clients::VISIONOS_NAME,
    clients::ANDROID_VR_NAME,
    clients::ANDROID_NAME,
    clients::ANDROID_MUSIC_NAME,
    clients::MWEB_NAME,
    clients::IOS_NAME,
    clients::TV_NAME,
    clients::WEB_EMBEDDED_NAME,
];

/// A resolved audio-only stream for a YouTube video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InnertubeAudioStream {
    /// Direct HTTPS media URL (signed, expiring, IP-bound) resolved by `innertube-rs`.
    pub url: String,
    /// YouTube format identifier (itag).
    pub itag: u32,
    /// MIME type reported by YouTube (for example `audio/webm; codecs="opus"`).
    pub mime_type: String,
    /// Average bitrate in bits per second.
    pub bitrate: u64,
    /// Content length in bytes when reported by YouTube.
    pub content_length: Option<u64>,
    /// Audio quality label when reported (`AUDIO_QUALITY_MEDIUM`, `HIGH`, ...).
    pub audio_quality: Option<String>,
}

/// One structured provider suggestion item with artist/channel classification when available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderSuggestionItem {
    /// Suggestion text.
    pub text: String,
    /// Whether the provider marked this as an artist/channel entity.
    pub is_artist: bool,
}

/// A completed audio download tied to the resolved stream metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedAudio {
    /// Stream metadata (format, MIME type, length) used for the download.
    pub stream: InnertubeAudioStream,
    /// Byte count and SHA-256 of the downloaded file.
    pub summary: DownloadSummary,
}

/// Prepared YouTube download whose growing file can be decoded while it is still running.
pub struct InnertubeDownloadJob {
    provider: Arc<InnertubeProvider>,
    stream: InnertubeAudioStream,
    video_id: String,
    container: Option<String>,
    growing: GrowingFile,
    temp_path: PathBuf,
    dest: PathBuf,
    max_bytes: u64,
}

impl std::fmt::Debug for InnertubeDownloadJob {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("InnertubeDownloadJob")
            .field("stream", &self.stream)
            .field("temp_path", &self.temp_path)
            .field("dest", &self.dest)
            .finish_non_exhaustive()
    }
}

impl InnertubeDownloadJob {
    /// Growing temporary file that receives bytes as the job downloads them.
    #[must_use]
    pub fn growing_file(&self) -> &GrowingFile {
        &self.growing
    }

    /// Temporary path of the growing file (renamed into the cache on success).
    #[must_use]
    pub fn temp_path(&self) -> &Path {
        &self.temp_path
    }

    /// Resolved stream metadata used for this download.
    #[must_use]
    pub fn stream(&self) -> &InnertubeAudioStream {
        &self.stream
    }

    /// Runs the streaming download and publishes the completed file atomically at `dest`.
    ///
    /// `on_progress` receives cumulative byte counts. Returning `false` cancels the transfer,
    /// removes the temporary file and returns [`MediaError::Cancelled`].
    pub fn run<F>(mut self, mut on_progress: F) -> Result<DownloadedAudio, MediaError>
    where
        F: FnMut(DownloadProgress) -> bool,
    {
        let mut writer = match self.growing.writer() {
            Ok(writer) => writer,
            Err(error) => {
                let _ = fs::remove_file(&self.temp_path);
                return Err(io_error(error));
            }
        };
        let provider = Arc::clone(&self.provider);
        let mut diagnostics: Vec<String> = Vec::new();
        let mut outcome: Option<Result<DownloadSummary, MediaError>> = None;

        // Default client: retry with a fresh URL on 403, with a short backoff.
        for refresh in 0..3_u8 {
            if refresh > 0 {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            let format = match provider.resolve_format(&self.video_id, self.container.as_deref()) {
                Ok(format) => format,
                Err(error) => {
                    diagnostics.push(format!("web:resolve_failed({})", short_error(&error)));
                    break;
                }
            };
            let stream = match stream_from_format(format) {
                Ok(stream) => stream,
                Err(error) => {
                    diagnostics.push(format!("web:bad_stream({})", short_error(&error)));
                    break;
                }
            };
            let user_agent = provider.client_user_agent(None);
            if let Some(length) = stream.content_length {
                self.growing.set_total(length);
            }
            match provider.runtime.block_on(fetch_stream_to_growing(
                &provider,
                &stream,
                &user_agent,
                &mut writer,
                self.max_bytes,
                &mut on_progress,
            )) {
                Ok(summary) => {
                    self.stream = stream;
                    outcome = Some(Ok(summary));
                    break;
                }
                Err(StreamFetchError::Forbidden(detail)) => {
                    diagnostics.push(format!(
                        "web/itag{}=403{}{}",
                        stream.itag,
                        if refresh == 0 { "" } else { "-retry" },
                        detail_suffix(&detail)
                    ));
                }
                Err(StreamFetchError::Fatal(error)) => {
                    outcome = Some(Err(error));
                    break;
                }
            }
        }

        // Fallback InnerTube clients with their matching media User-Agent and audio formats.
        if outcome.is_none() {
            'clients: for client in FALLBACK_CLIENTS {
                let user_agent = provider.client_user_agent(Some(client));
                for refresh in 0..2_u8 {
                    let streams = match provider.resolve_streams_with_client(
                        &self.video_id,
                        client,
                        self.container.as_deref(),
                    ) {
                        Ok(streams) if !streams.is_empty() => streams,
                        Ok(_) => {
                            if refresh == 0 {
                                diagnostics.push(format!("{client}:no_audio_format"));
                            }
                            break;
                        }
                        Err(error) => {
                            if refresh == 0 {
                                diagnostics.push(format!(
                                    "{client}:resolve_failed({})",
                                    short_error(&error)
                                ));
                            }
                            break;
                        }
                    };
                    let mut tried_any = false;
                    for stream in streams.into_iter().take(MAX_FORMATS_PER_CLIENT) {
                        tried_any = true;
                        if let Some(length) = stream.content_length {
                            self.growing.set_total(length);
                        }
                        match provider.runtime.block_on(fetch_stream_to_growing(
                            &provider,
                            &stream,
                            &user_agent,
                            &mut writer,
                            self.max_bytes,
                            &mut on_progress,
                        )) {
                            Ok(summary) => {
                                self.stream = stream;
                                outcome = Some(Ok(summary));
                                break 'clients;
                            }
                            Err(StreamFetchError::Forbidden(detail)) => {
                                diagnostics.push(format!(
                                    "{client}/itag{}=403{}{}",
                                    stream.itag,
                                    if refresh == 0 { "" } else { "-retry" },
                                    detail_suffix(&detail)
                                ));
                            }
                            Err(StreamFetchError::Fatal(error)) => {
                                outcome = Some(Err(error));
                                break 'clients;
                            }
                        }
                    }
                    if !tried_any {
                        break;
                    }
                }
            }
        }

        let summary = match outcome {
            Some(Ok(summary)) => summary,
            Some(Err(error)) => {
                writer.fail(error.to_string());
                let _ = fs::remove_file(&self.temp_path);
                return Err(error);
            }
            None => {
                let summary = bounded_diagnostics(&diagnostics);
                let error = if summary.contains("403") {
                    MediaError::Transport(format!(
                        "download failed: http status: 403 across all candidates ({summary})"
                    ))
                } else {
                    MediaError::Upstream(format!("no playable YouTube audio stream ({summary})"))
                };
                writer.fail(error.to_string());
                let _ = fs::remove_file(&self.temp_path);
                return Err(error);
            }
        };
        if let Err(error) = fs::rename(&self.temp_path, &self.dest) {
            writer.fail(error.to_string());
            let _ = fs::remove_file(&self.temp_path);
            return Err(io_error(error));
        }
        if let Err(error) = writer.finish() {
            let _ = fs::remove_file(&self.dest);
            return Err(io_error(error));
        }
        Ok(DownloadedAudio {
            stream: self.stream,
            summary,
        })
    }
}

/// Pure-Rust YouTube search and audio-stream provider backed by `innertube-rs`.
pub struct InnertubeProvider {
    runtime: Runtime,
    client: Innertube,
}

impl std::fmt::Debug for InnertubeProvider {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("InnertubeProvider")
            .field("provider", &PROVIDER_NAME)
            .finish_non_exhaustive()
    }
}

impl InnertubeProvider {
    /// Initializes the InnerTube session (fetches session data and the player decipher script).
    ///
    /// Network access is required: failures are reported as [`MediaError::ProviderUnavailable`].
    pub fn new() -> Result<Self, MediaError> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|error| {
                MediaError::ProviderUnavailable(format!("innertube runtime: {error}"))
            })?;
        let client = runtime
            .block_on(Innertube::with_options(session_options_from_env()))
            .map_err(|error| MediaError::ProviderUnavailable(format!("innertube init: {error}")))?;
        Ok(Self { runtime, client })
    }

    /// Searches YouTube and maps video results into the provider-agnostic [`SearchResult`] shape.
    pub fn search_videos(&self, request: SearchRequest) -> Result<Vec<SearchResult>, MediaError> {
        self.search_page(request, None).map(|page| page.results)
    }

    /// Searches one page of YouTube video results using an opaque continuation cursor.
    ///
    /// The cursor encodes the offset within the current InnerTube page and its continuation token
    /// so pages are lossless even when the caller requests fewer items than InnerTube returns.
    pub fn search_page(
        &self,
        request: SearchRequest,
        cursor: Option<&str>,
    ) -> Result<SearchPage, MediaError> {
        let query = normalize_query(&request.query)?;
        let limit = clamp_limit(request.limit);
        let (offset, continuation) = parse_search_cursor(cursor)?;

        let results = self
            .runtime
            .block_on(self.client.search(&query, continuation.as_deref()))
            .map_err(|error| MediaError::Upstream(format!("innertube search failed: {error}")))?;

        let all: Vec<SearchResult> = results
            .items
            .iter()
            .filter_map(|item| match item {
                SearchResultItem::Video(video) => video_item_to_result(video),
                _ => None,
            })
            .collect();
        let start = offset.min(all.len());
        let end = start.saturating_add(limit).min(all.len());
        let page_items = all[start..end].to_vec();
        let next_cursor = if end < all.len() {
            Some(format!(
                "{end}|{}",
                results.continuation_token.as_deref().unwrap_or("")
            ))
        } else {
            results
                .continuation_token
                .as_deref()
                .map(|token| format!("0|{token}"))
        };
        Ok(SearchPage {
            results: page_items,
            next_cursor,
        })
    }

    /// Returns up to 8 YouTube Music search suggestions for a partially typed query.
    pub fn search_suggestions(&self, raw_query: &str) -> Result<Vec<String>, MediaError> {
        let query = normalize_query(raw_query)?;
        let result = self
            .runtime
            .block_on(self.client.get_search_suggestions(&query, true))
            .map_err(|error| {
                MediaError::Upstream(format!("innertube suggestions failed: {error}"))
            })?;
        let mut suggestions = Vec::new();
        for suggestion in result.suggestions {
            let trimmed = suggestion.trim();
            if trimmed.is_empty() || suggestions.iter().any(|item| item == trimmed) {
                continue;
            }
            suggestions.push(trimmed.to_owned());
            if suggestions.len() >= 8 {
                break;
            }
        }
        if suggestions.is_empty() {
            for item in result.items {
                let trimmed = item.text.trim();
                if trimmed.is_empty() || suggestions.iter().any(|existing| existing == trimmed) {
                    continue;
                }
                suggestions.push(trimmed.to_owned());
                if suggestions.len() >= 8 {
                    break;
                }
            }
        }
        Ok(suggestions)
    }

    /// Returns up to 8 structured YouTube suggestions, marking channel/artist entities when the
    /// upstream payload provides a channel id or artist handle.
    pub fn search_suggestion_items(
        &self,
        raw_query: &str,
    ) -> Result<Vec<ProviderSuggestionItem>, MediaError> {
        let query = normalize_query(raw_query)?;
        let result = self
            .runtime
            .block_on(self.client.get_search_suggestions(&query, false))
            .map_err(|error| {
                MediaError::Upstream(format!("innertube suggestions failed: {error}"))
            })?;
        let mut items: Vec<ProviderSuggestionItem> = Vec::new();
        for item in &result.items {
            let text = item.text.trim();
            if text.is_empty()
                || text.chars().count() > 200
                || text.chars().any(char::is_control)
                || items
                    .iter()
                    .any(|existing| existing.text.eq_ignore_ascii_case(text))
            {
                continue;
            }
            let is_artist = item.channel_id.is_some()
                || item
                    .subtitle
                    .as_deref()
                    .is_some_and(|subtitle| subtitle.trim_start().starts_with('@'))
                || item.canonical_name.is_some();
            items.push(ProviderSuggestionItem {
                text: text.to_owned(),
                is_artist,
            });
            if items.len() >= 8 {
                break;
            }
        }
        if items.is_empty() {
            for suggestion in result.suggestions {
                let text = suggestion.trim();
                if text.is_empty()
                    || text.chars().count() > 200
                    || text.chars().any(char::is_control)
                    || items
                        .iter()
                        .any(|existing| existing.text.eq_ignore_ascii_case(text))
                {
                    continue;
                }
                items.push(ProviderSuggestionItem {
                    text: text.to_owned(),
                    is_artist: false,
                });
                if items.len() >= 8 {
                    break;
                }
            }
        }
        Ok(items)
    }

    /// Returns a metadata-only audio quality summary for a video id.
    ///
    /// No signed media URL is returned, stored or logged. Resolution failures map to
    /// [`MediaError`] and callers convert them to an unavailable quality status.
    pub fn audio_quality_summary(&self, video_id: &str) -> Result<QualityInfo, MediaError> {
        let video_id = normalize_video_id(video_id)?;
        let format = self.resolve_format(&video_id, None)?;
        Ok(quality_from_streaming_format(&format))
    }

    /// Resolves title, author, duration, thumbnail and quality metadata for a YouTube video id.
    ///
    /// Uses the existing `innertube-rs` player/basic-info path and falls back to the public oEmbed
    /// metadata and canonical thumbnail URL when upstream metadata is unavailable, so pasted URLs
    /// still resolve to a playable provider reference.
    pub fn url_track_metadata(&self, video_id: &str) -> Result<ResolvedUrlTrack, MediaError> {
        let video_id = normalize_video_id(video_id)?;
        let fallback_thumbnail = self.thumbnail_url(&video_id).ok();
        let info = self
            .runtime
            .block_on(self.client.get_basic_info(&video_id, None))
            .ok();
        let mut resolved = info
            .as_ref()
            .map(|info| resolved_youtube_track_from_info(&video_id, info));
        let needs_oembed = resolved
            .as_ref()
            .is_none_or(|track| track.title == video_id || track.artist.is_none());
        if needs_oembed
            && let Some(metadata) = crate::lyrics::fetch_youtube_track_metadata(&video_id)
        {
            let track = resolved.get_or_insert_with(|| ResolvedUrlTrack {
                provider: YOUTUBE_PROVIDER.to_owned(),
                source_id: video_id.clone(),
                title: video_id.clone(),
                artist: None,
                duration_secs: None,
                thumbnail_url: None,
                quality: None,
            });
            if let Some(title) = metadata.title {
                track.title = title;
            }
            if track.artist.is_none() {
                track.artist = metadata.artist;
            }
        }
        let mut track = resolved.unwrap_or_else(|| ResolvedUrlTrack {
            provider: YOUTUBE_PROVIDER.to_owned(),
            source_id: video_id.clone(),
            title: video_id.clone(),
            artist: None,
            duration_secs: None,
            thumbnail_url: None,
            quality: None,
        });
        if track.thumbnail_url.is_none() {
            track.thumbnail_url = fallback_thumbnail;
        }
        Ok(track)
    }

    /// Returns the upstream MP4/WebM thumbnail URL for a video id.
    pub fn thumbnail_url(&self, video_id: &str) -> Result<String, MediaError> {
        let video_id = normalize_video_id(video_id)?;
        Ok(format!("https://i.ytimg.com/vi/{video_id}/mqdefault.jpg"))
    }

    /// Resolves the highest-quality audio-only stream URL for a YouTube video id.
    ///
    /// The returned URL is signed and expires; callers should download it promptly and must
    /// validate that it is HTTPS before fetching. With no container preference YouTube usually
    /// returns Opus/WebM; use [`Self::resolve_audio_stream_in_container`] with `Some("mp4")` to
    /// request an AAC/M4A stream for decoders that do not support Opus yet.
    pub fn resolve_audio_stream(&self, video_id: &str) -> Result<InnertubeAudioStream, MediaError> {
        self.resolve_audio_stream_in_container(video_id, None)
    }

    /// Resolves the highest-quality audio-only stream, optionally restricted to a container
    /// (for example `Some("mp4")` for AAC/M4A or `Some("webm")` for Opus/WebM).
    pub fn resolve_audio_stream_in_container(
        &self,
        video_id: &str,
        container: Option<&str>,
    ) -> Result<InnertubeAudioStream, MediaError> {
        let video_id = normalize_video_id(video_id)?;
        let format = self.resolve_format(&video_id, container)?;
        stream_from_format(format)
    }

    /// Resolves an audio-only stream and downloads it atomically into `dest` through the
    /// `innertube-rs` session HTTP client.
    ///
    /// The body is streamed to a temporary sibling file, capped at `max_bytes`, hashed with
    /// SHA-256 and renamed into place only after a complete transfer. If the signed stream URL
    /// is rejected with HTTP 403, a fresh URL is resolved once on the default client, then
    /// alternate InnerTube clients and audio formats are tried before giving up with a bounded
    /// diagnostic of every attempt.
    pub fn download_audio_to_file(
        &self,
        video_id: &str,
        container: Option<&str>,
        dest: &Path,
        max_bytes: u64,
    ) -> Result<DownloadedAudio, MediaError> {
        let video_id = normalize_video_id(video_id)?;
        validate_download_destination(dest, max_bytes)?;
        let parent = dest.parent().ok_or_else(|| {
            MediaError::InvalidConfig(format!(
                "download destination has no parent: {}",
                dest.display()
            ))
        })?;
        fs::create_dir_all(parent).map_err(io_error)?;

        let mut diagnostics = Vec::new();
        let mut temp_seq = 0_u32;

        // 1. Default session client: try once, then refresh the URL on 403 with a short backoff.
        for refresh in 0..3_u8 {
            if refresh > 0 {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            let format = match self.resolve_format(&video_id, container) {
                Ok(format) => format,
                Err(error) => {
                    diagnostics.push(format!("web:resolve_failed({})", short_error(&error)));
                    break;
                }
            };
            let stream = match stream_from_format(format) {
                Ok(stream) => stream,
                Err(error) => {
                    diagnostics.push(format!("web:bad_stream({})", short_error(&error)));
                    break;
                }
            };
            let user_agent = self.client_user_agent(None);
            match self.attempt_download(
                &stream,
                &user_agent,
                dest,
                parent,
                max_bytes,
                &mut temp_seq,
            ) {
                AttemptOutcome::Success(downloaded) => return Ok(downloaded),
                AttemptOutcome::Forbidden(detail) => {
                    diagnostics.push(format!(
                        "web/itag{}=403{}{}",
                        stream.itag,
                        if refresh == 0 { "" } else { "-retry" },
                        detail_suffix(&detail)
                    ));
                }
                AttemptOutcome::Fatal(error) => return Err(error),
            }
        }

        // 2. Alternate clients with their matching media User-Agent and all matching audio
        // formats sorted by bitrate (best first). Each client gets one fresh-URL retry if its
        // formats were all refused with 403.
        for client in FALLBACK_CLIENTS {
            let user_agent = self.client_user_agent(Some(client));
            for refresh in 0..2_u8 {
                let streams = match self.resolve_streams_with_client(&video_id, client, container) {
                    Ok(streams) if !streams.is_empty() => streams,
                    Ok(_) => {
                        if refresh == 0 {
                            diagnostics.push(format!("{client}:no_audio_format"));
                        }
                        break;
                    }
                    Err(error) => {
                        if refresh == 0 {
                            diagnostics
                                .push(format!("{client}:resolve_failed({})", short_error(&error)));
                        }
                        break;
                    }
                };
                let mut tried_any = false;
                for stream in streams.into_iter().take(MAX_FORMATS_PER_CLIENT) {
                    tried_any = true;
                    match self.attempt_download(
                        &stream,
                        &user_agent,
                        dest,
                        parent,
                        max_bytes,
                        &mut temp_seq,
                    ) {
                        AttemptOutcome::Success(downloaded) => return Ok(downloaded),
                        AttemptOutcome::Forbidden(detail) => {
                            diagnostics.push(format!(
                                "{client}/itag{}=403{}{}",
                                stream.itag,
                                if refresh == 0 { "-retry" } else { "" },
                                detail_suffix(&detail)
                            ));
                        }
                        AttemptOutcome::Fatal(error) => return Err(error),
                    }
                }
                if !tried_any {
                    break;
                }
            }
        }

        let summary = bounded_diagnostics(&diagnostics);
        if summary.contains("403") {
            Err(MediaError::Transport(format!(
                "download failed: http status: 403 across all candidates ({summary})"
            )))
        } else {
            Err(MediaError::Upstream(format!(
                "no playable YouTube audio stream ({summary})"
            )))
        }
    }

    /// Probes whether the current session can fetch a tiny audio range from YouTube.
    ///
    /// Resolves a fixed public test video through the same stream resolution path as downloads,
    /// then requests only the first 1 KiB of the audio stream with the same User-Agent, PO token,
    /// Cookie and Range handling. Returns `Ok(true)` when the media endpoint serves bytes,
    /// `Ok(false)` when it responds with HTTP 403 (provider blocked), and an error for resolve
    /// or network/transport failures.
    pub fn probe_youtube_access(&self) -> Result<bool, MediaError> {
        let video_id = normalize_video_id(PROBE_VIDEO_ID)?;
        let stream = self.resolve_audio_stream(&video_id)?;
        let user_agent = self.client_user_agent(None);
        let (header_url, query_url) = self.stream_download_urls(&stream.url, PROBE_RANGE_END);
        let header_range = format!("bytes=0-{PROBE_RANGE_END}");
        self.runtime.block_on(async {
            let cookie = self.cookie_header();
            for style in 0..2_u8 {
                let request = if style == 0 {
                    self.client
                        .session
                        .http_client
                        .get(&header_url)
                        .header("User-Agent", &user_agent)
                        .header("Accept", STREAM_ACCEPT)
                        .header("Range", &header_range)
                } else {
                    self.client
                        .session
                        .http_client
                        .get(&query_url)
                        .header("Accept", STREAM_ACCEPT)
                        .header("Origin", "https://www.youtube.com")
                        .header("Referer", "https://www.youtube.com")
                        .header("DNT", "?1")
                };
                let request = if let Some(cookie) = cookie {
                    request.header("Cookie", cookie)
                } else {
                    request
                };
                let mut response =
                    request
                        .timeout(PROBE_TIMEOUT)
                        .send()
                        .await
                        .map_err(|error| {
                            MediaError::Transport(format!(
                                "youtube probe failed: {}",
                                error.without_url()
                            ))
                        })?;
                let status = response.status();
                if status.as_u16() == 403 {
                    if style == 0 {
                        continue;
                    }
                    return Ok(false);
                }
                if !status.is_success() {
                    return Err(MediaError::Transport(format!(
                        "youtube probe failed: http status: {}",
                        status.as_u16()
                    )));
                }
                match response.chunk().await {
                    Ok(Some(chunk)) if !chunk.is_empty() => return Ok(true),
                    Ok(_) => {
                        return Err(MediaError::Upstream(
                            "youtube probe returned an empty audio stream".to_owned(),
                        ));
                    }
                    Err(error) => {
                        return Err(MediaError::Transport(format!(
                            "youtube probe read failed: {}",
                            error.without_url()
                        )));
                    }
                }
            }
            Ok(false)
        })
    }

    /// Resolves a primary audio stream and prepares a progressive download job.
    ///
    /// The returned [`InnertubeDownloadJob`] owns a [`GrowingFile`] whose bytes can be decoded
    /// while [`InnertubeDownloadJob::run`] downloads in another thread. The caller must keep the
    /// provider alive (the job holds an `Arc` to it) and fall back to
    /// [`Self::download_audio_to_file`] if progressive startup fails.
    pub fn start_streaming_download(
        self: &Arc<Self>,
        video_id: &str,
        container: Option<&str>,
        dest: &Path,
        max_bytes: u64,
    ) -> Result<InnertubeDownloadJob, MediaError> {
        let video_id = normalize_video_id(video_id)?;
        validate_download_destination(dest, max_bytes)?;
        let parent = dest.parent().ok_or_else(|| {
            MediaError::InvalidConfig(format!(
                "download destination has no parent: {}",
                dest.display()
            ))
        })?;
        fs::create_dir_all(parent).map_err(io_error)?;
        let format = self.resolve_format(&video_id, container)?;
        let stream = stream_from_format(format)?;
        let temp_path = temp_download_path(parent, 0);
        let growing = GrowingFile::create(&temp_path).map_err(io_error)?;
        if let Some(length) = stream.content_length {
            growing.set_total(length);
        }
        Ok(InnertubeDownloadJob {
            provider: Arc::clone(self),
            stream,
            video_id,
            container: container.map(str::to_owned),
            growing,
            temp_path,
            dest: dest.to_path_buf(),
            max_bytes,
        })
    }

    fn resolve_format(
        &self,
        video_id: &str,
        container: Option<&str>,
    ) -> Result<StreamingFormat, MediaError> {
        let filter = FormatFilter {
            format_type: FormatType::AudioOnly,
            quality: QualityPreference::Highest,
            container: container.map(str::to_owned),
        };
        self.runtime
            .block_on(self.client.get_streaming_data(video_id, &filter))
            .map_err(|error| {
                MediaError::Upstream(format!("innertube stream resolution failed: {error}"))
            })
    }

    fn resolve_streams_with_client(
        &self,
        video_id: &str,
        client_name: &str,
        container: Option<&str>,
    ) -> Result<Vec<InnertubeAudioStream>, MediaError> {
        let options = GetVideoInfoOptions {
            client: Some(resolve_client_alias(client_name).to_owned()),
            ..Default::default()
        };
        let info = self
            .runtime
            .block_on(self.client.get_basic_info(video_id, Some(&options)))
            .map_err(|error| {
                MediaError::Upstream(format!(
                    "innertube {client_name} resolution failed: {}",
                    short_error(&error.to_string())
                ))
            })?;
        let Some(streaming_data) = info.player_response.streaming_data.as_ref() else {
            return Ok(Vec::new());
        };
        let mut formats: Vec<&StreamingFormat> = streaming_data
            .adaptive_formats
            .iter()
            .chain(streaming_data.formats.iter())
            .filter(|format| {
                format.has_audio()
                    && !format.has_video()
                    && format_matches_container(format, container)
            })
            .collect();
        formats.sort_by_key(|format| std::cmp::Reverse(format.bitrate));

        let mut streams = Vec::new();
        for format in formats {
            if streams
                .iter()
                .any(|stream: &InnertubeAudioStream| stream.itag == format.itag)
            {
                continue;
            }
            let mut format = format.clone();
            let url = match resolve_stream_url_full(
                &format,
                &self.client.player.decipherer,
                self.client.session.po_token.as_deref(),
                None,
            ) {
                Ok(url) => url,
                Err(_) => continue,
            };
            format.url = Some(url);
            format.signature_cipher = None;
            format.cipher = None;
            let Ok(stream) = stream_from_format(format) else {
                continue;
            };
            streams.push(stream);
            if streams.len() >= MAX_FORMATS_PER_CLIENT {
                break;
            }
        }
        Ok(streams)
    }

    fn client_user_agent(&self, client: Option<&str>) -> String {
        client
            .and_then(client_user_agent_constant)
            .map(str::to_owned)
            .unwrap_or_else(|| self.client.session.context.client.user_agent.clone())
    }

    fn po_token(&self) -> Option<&str> {
        self.client
            .session
            .po_token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty())
    }

    fn cookie_header(&self) -> Option<&str> {
        cookie_header_value(self.client.session.cookie.as_deref())
    }

    fn stream_download_urls(&self, url: &str, range_end: u64) -> (String, String) {
        build_stream_urls(url, self.po_token(), range_end)
    }

    fn attempt_download(
        &self,
        stream: &InnertubeAudioStream,
        user_agent: &str,
        dest: &Path,
        parent: &Path,
        max_bytes: u64,
        temp_seq: &mut u32,
    ) -> AttemptOutcome {
        let attempt = *temp_seq;
        *temp_seq = temp_seq.wrapping_add(1);
        let temp_path = temp_download_path(parent, attempt);
        match self.fetch_stream_to_file(stream, user_agent, &temp_path, max_bytes) {
            Ok(summary) => {
                if let Err(error) = fs::rename(&temp_path, dest) {
                    let _ = fs::remove_file(&temp_path);
                    AttemptOutcome::Fatal(io_error(error))
                } else {
                    AttemptOutcome::Success(DownloadedAudio {
                        stream: stream.clone(),
                        summary,
                    })
                }
            }
            Err(StreamFetchError::Forbidden(detail)) => {
                let _ = fs::remove_file(&temp_path);
                AttemptOutcome::Forbidden(detail)
            }
            Err(StreamFetchError::Fatal(error)) => {
                let _ = fs::remove_file(&temp_path);
                AttemptOutcome::Fatal(error)
            }
        }
    }

    fn fetch_stream_to_file(
        &self,
        stream: &InnertubeAudioStream,
        user_agent: &str,
        temp_path: &Path,
        max_bytes: u64,
    ) -> Result<DownloadSummary, StreamFetchError> {
        if stream
            .content_length
            .is_some_and(|length| length > max_bytes)
        {
            return Err(StreamFetchError::Fatal(MediaError::Upstream(format!(
                "download exceeds the maximum size of {max_bytes} bytes"
            ))));
        }
        let range_end = match stream.content_length {
            Some(length) if length > 0 => length - 1,
            _ => max_bytes.saturating_sub(1),
        };
        let header_range = format!("bytes=0-{range_end}");
        let (stream_url, query_range_url) = self.stream_download_urls(&stream.url, range_end);
        let cookie = self.cookie_header();
        self.runtime.block_on(async {
            let mut last_detail = String::new();
            for style in 0..2_u8 {
                let request = if style == 0 {
                    self.client
                        .session
                        .http_client
                        .get(&stream_url)
                        .header("User-Agent", user_agent)
                        .header("Accept", STREAM_ACCEPT)
                        .header("Range", &header_range)
                } else {
                    // Legacy YouTube.js stream style: range as a query parameter with
                    // Accept/Origin/Referer/DNT headers and no explicit User-Agent.
                    self.client
                        .session
                        .http_client
                        .get(&query_range_url)
                        .header("Accept", STREAM_ACCEPT)
                        .header("Origin", "https://www.youtube.com")
                        .header("Referer", "https://www.youtube.com")
                        .header("DNT", "?1")
                };
                let request = if let Some(cookie) = cookie {
                    request.header("Cookie", cookie)
                } else {
                    request
                };
                let mut response = request.send().await.map_err(|error| {
                    StreamFetchError::Fatal(MediaError::Transport(format!(
                        "download failed: {}",
                        error.without_url()
                    )))
                })?;
                let status = response.status();
                if status.as_u16() == 403 {
                    let body = response.text().await.unwrap_or_default();
                    last_detail = snippet(&body);
                    if style == 0 {
                        continue;
                    }
                    return Err(StreamFetchError::Forbidden(last_detail));
                }
                if !status.is_success() {
                    return Err(StreamFetchError::Fatal(MediaError::Transport(format!(
                        "download failed: http status: {}",
                        status.as_u16()
                    ))));
                }
                if response
                    .content_length()
                    .is_some_and(|length| length > max_bytes)
                {
                    return Err(StreamFetchError::Fatal(MediaError::Upstream(format!(
                        "download exceeds the maximum size of {max_bytes} bytes"
                    ))));
                }

                let mut file = File::create(temp_path)
                    .map_err(|error| StreamFetchError::Fatal(io_error(error)))?;
                let mut hasher = Sha256::new();
                let mut total: u64 = 0;
                while let Some(chunk) = response.chunk().await.map_err(|error| {
                    StreamFetchError::Fatal(MediaError::Transport(format!(
                        "download read failed: {}",
                        error.without_url()
                    )))
                })? {
                    total = total.saturating_add(chunk.len() as u64);
                    if total > max_bytes {
                        return Err(StreamFetchError::Fatal(MediaError::Upstream(format!(
                            "download exceeds the maximum size of {max_bytes} bytes"
                        ))));
                    }
                    hasher.update(&chunk);
                    file.write_all(&chunk)
                        .map_err(|error| StreamFetchError::Fatal(io_error(error)))?;
                }
                if total == 0 {
                    return Err(StreamFetchError::Fatal(MediaError::Upstream(
                        "download returned an empty audio stream".to_owned(),
                    )));
                }
                file.sync_all()
                    .map_err(|error| StreamFetchError::Fatal(io_error(error)))?;
                return Ok(DownloadSummary {
                    bytes: total,
                    sha256: hex::encode(hasher.finalize()),
                });
            }
            Err(StreamFetchError::Forbidden(last_detail))
        })
    }
}

async fn fetch_stream_to_growing(
    provider: &InnertubeProvider,
    stream: &InnertubeAudioStream,
    user_agent: &str,
    writer: &mut GrowingFileWriter,
    max_bytes: u64,
    on_progress: &mut dyn FnMut(DownloadProgress) -> bool,
) -> Result<DownloadSummary, StreamFetchError> {
    if stream
        .content_length
        .is_some_and(|length| length > max_bytes)
    {
        return Err(StreamFetchError::Fatal(MediaError::Upstream(format!(
            "download exceeds the maximum size of {max_bytes} bytes"
        ))));
    }
    let range_end = match stream.content_length {
        Some(length) if length > 0 => length - 1,
        _ => max_bytes.saturating_sub(1),
    };
    let header_range = format!("bytes=0-{range_end}");
    let (stream_url, query_range_url) = provider.stream_download_urls(&stream.url, range_end);
    let cookie = provider.cookie_header();
    let mut last_detail = String::new();
    for style in 0..2_u8 {
        let request = if style == 0 {
            provider
                .client
                .session
                .http_client
                .get(&stream_url)
                .header("User-Agent", user_agent)
                .header("Accept", STREAM_ACCEPT)
                .header("Range", &header_range)
        } else {
            provider
                .client
                .session
                .http_client
                .get(&query_range_url)
                .header("Accept", STREAM_ACCEPT)
                .header("Origin", "https://www.youtube.com")
                .header("Referer", "https://www.youtube.com")
                .header("DNT", "?1")
        };
        let request = if let Some(cookie) = cookie {
            request.header("Cookie", cookie)
        } else {
            request
        };
        let mut response = request.send().await.map_err(|error| {
            StreamFetchError::Fatal(MediaError::Transport(format!(
                "download failed: {}",
                error.without_url()
            )))
        })?;
        let status = response.status();
        if status.as_u16() == 403 {
            let body = response.text().await.unwrap_or_default();
            last_detail = snippet(&body);
            if style == 0 {
                continue;
            }
            return Err(StreamFetchError::Forbidden(last_detail));
        }
        if !status.is_success() {
            return Err(StreamFetchError::Fatal(MediaError::Transport(format!(
                "download failed: http status: {}",
                status.as_u16()
            ))));
        }
        if response
            .content_length()
            .is_some_and(|length| length > max_bytes)
        {
            return Err(StreamFetchError::Fatal(MediaError::Upstream(format!(
                "download exceeds the maximum size of {max_bytes} bytes"
            ))));
        }
        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        if !on_progress(DownloadProgress {
            bytes: 0,
            segments_completed: 0,
            segments_total: 0,
        }) {
            return Err(StreamFetchError::Fatal(MediaError::Cancelled));
        }
        while let Some(chunk) = response.chunk().await.map_err(|error| {
            StreamFetchError::Fatal(MediaError::Transport(format!(
                "download read failed: {}",
                error.without_url()
            )))
        })? {
            total = total.saturating_add(chunk.len() as u64);
            if total > max_bytes {
                return Err(StreamFetchError::Fatal(MediaError::Upstream(format!(
                    "download exceeds the maximum size of {max_bytes} bytes"
                ))));
            }
            hasher.update(&chunk);
            writer
                .write_all(&chunk)
                .map_err(|error| StreamFetchError::Fatal(io_error(error)))?;
            if !on_progress(DownloadProgress {
                bytes: total,
                segments_completed: 0,
                segments_total: 0,
            }) {
                return Err(StreamFetchError::Fatal(MediaError::Cancelled));
            }
        }
        if total == 0 {
            return Err(StreamFetchError::Fatal(MediaError::Upstream(
                "download returned an empty audio stream".to_owned(),
            )));
        }
        writer
            .flush()
            .map_err(|error| StreamFetchError::Fatal(io_error(error)))?;
        return Ok(DownloadSummary {
            bytes: total,
            sha256: hex::encode(hasher.finalize()),
        });
    }
    Err(StreamFetchError::Forbidden(last_detail))
}

enum StreamFetchError {
    Forbidden(String),
    Fatal(MediaError),
}

enum AttemptOutcome {
    Success(DownloadedAudio),
    Forbidden(String),
    Fatal(MediaError),
}

fn first_env_value(names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    })
}

fn session_options_from_env() -> SessionOptions {
    let cookie_present = std::env::var_os("INNERTUBE_COOKIE").is_some()
        || std::env::var_os("INNERTUBE_COOKIES").is_some();
    let cookie = first_env_value(&["INNERTUBE_COOKIE", "INNERTUBE_COOKIES"])
        .or_else(|| cookie_present.then(String::new));
    SessionOptions {
        cookie,
        po_token: first_env_value(&["INNERTUBE_PO_TOKEN", "POT"]),
        ..Default::default()
    }
}

fn resolve_client_alias(client_name: &str) -> &str {
    if client_name.eq_ignore_ascii_case("ANDROID_MUSIC") {
        "YTMUSIC_ANDROID"
    } else if client_name.eq_ignore_ascii_case("ANDROID_CREATOR") {
        "YTSTUDIO_ANDROID"
    } else if client_name.eq_ignore_ascii_case("TVHTML5") {
        "TV"
    } else if client_name.eq_ignore_ascii_case("TVHTML5_SIMPLY_EMBEDDED_PLAYER") {
        "TV_EMBEDDED"
    } else if client_name.eq_ignore_ascii_case("WEB_EMBEDDED_PLAYER") {
        "WEB_EMBEDDED"
    } else if client_name.eq_ignore_ascii_case("WEB_REMIX") {
        "YTMUSIC"
    } else {
        client_name
    }
}

fn client_user_agent_constant(client: &str) -> Option<&'static str> {
    match client.to_ascii_uppercase().as_str() {
        "VISIONOS" => Some(clients::VISIONOS_USER_AGENT),
        "ANDROID_VR" => Some(clients::ANDROID_VR_USER_AGENT),
        "IOS" => Some(clients::IOS_USER_AGENT),
        "ANDROID" | "ANDROID_MUSIC" | "YTMUSIC_ANDROID" | "ANDROID_CREATOR"
        | "YTSTUDIO_ANDROID" => Some(clients::ANDROID_USER_AGENT),
        "MWEB" => Some(clients::MWEB_USER_AGENT),
        "TVHTML5" | "TV" => Some(clients::TV_USER_AGENT),
        "WEB" | "WEB_EMBEDDED_PLAYER" | "WEB_EMBEDDED" => Some(clients::WEB_USER_AGENT),
        _ => None,
    }
}

fn query_part(url: &str) -> Option<&str> {
    let before_fragment = url.split_once('#').map_or(url, |(before, _)| before);
    before_fragment.split_once('?').map(|(_, query)| query)
}

fn has_query_param(url: &str, key: &str) -> bool {
    query_part(url).is_some_and(|query| {
        url::form_urlencoded::parse(query.as_bytes()).any(|(name, _)| name == key)
    })
}

fn append_query_param(url: &str, key: &str, value: &str) -> String {
    let encoded_value: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
    let (base, fragment) = match url.split_once('#') {
        Some((base, fragment)) => (base, Some(fragment)),
        None => (url, None),
    };
    let separator = if !base.contains('?') {
        "?"
    } else if base.ends_with('?') || base.ends_with('&') {
        ""
    } else {
        "&"
    };
    let mut result = String::with_capacity(base.len() + key.len() + encoded_value.len() + 2);
    result.push_str(base);
    result.push_str(separator);
    result.push_str(key);
    result.push('=');
    result.push_str(&encoded_value);
    if let Some(fragment) = fragment {
        result.push('#');
        result.push_str(fragment);
    }
    result
}

fn inject_pot_into_url(url: &str, po_token: Option<&str>) -> String {
    let Some(po_token) = po_token.map(str::trim).filter(|token| !token.is_empty()) else {
        return url.to_owned();
    };
    if has_query_param(url, "pot") {
        return url.to_owned();
    }
    append_query_param(url, "pot", po_token)
}

fn build_stream_urls(url: &str, po_token: Option<&str>, range_end: u64) -> (String, String) {
    let stream_url = inject_pot_into_url(url, po_token);
    let range_url = append_query_param(&stream_url, "range", &format!("0-{range_end}"));
    (stream_url, range_url)
}

fn cookie_header_value(cookie: Option<&str>) -> Option<&str> {
    let cookie = cookie?.trim();
    if cookie.is_empty()
        || cookie
            .bytes()
            .any(|byte| byte == b'\r' || byte == b'\n' || byte == 0)
    {
        None
    } else {
        Some(cookie)
    }
}

fn format_matches_container(format: &StreamingFormat, container: Option<&str>) -> bool {
    match container.map(str::to_ascii_lowercase).as_deref() {
        Some("webm") => format.mime_type.to_ascii_lowercase().contains("webm"),
        Some("mp4") | Some("m4a") => format.mime_type.to_ascii_lowercase().contains("mp4"),
        _ => true,
    }
}

fn snippet(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let trimmed = cleaned
        .split_whitespace()
        .filter(|word| !word.contains("://"))
        .collect::<Vec<_>>()
        .join(" ");
    trimmed.chars().take(80).collect()
}

fn detail_suffix(detail: &str) -> String {
    if detail.is_empty() {
        String::new()
    } else {
        format!("[{}]", detail.replace(['(', ')', '[', ']', ','], " "))
    }
}

fn short_error(error: &(impl std::fmt::Display + ?Sized)) -> String {
    let text = error.to_string();
    let trimmed: String = text.chars().take(60).collect();
    trimmed.replace(['(', ')', ',', '[', ']'], " ")
}

fn bounded_diagnostics(diagnostics: &[String]) -> String {
    if diagnostics.is_empty() {
        return "no candidates".to_owned();
    }
    let mut joined = String::new();
    for diagnostic in diagnostics {
        if !joined.is_empty() {
            joined.push_str(", ");
        }
        joined.push_str(diagnostic);
        if joined.chars().count() >= MAX_DIAGNOSTIC_CHARS {
            break;
        }
    }
    if joined.chars().count() > MAX_DIAGNOSTIC_CHARS {
        let mut bounded: String = joined
            .chars()
            .take(MAX_DIAGNOSTIC_CHARS.saturating_sub(3))
            .collect();
        bounded.push_str("...");
        bounded
    } else {
        joined
    }
}

fn stream_from_format(format: StreamingFormat) -> Result<InnertubeAudioStream, MediaError> {
    let url = format.url.ok_or_else(|| {
        MediaError::Upstream("innertube returned no playable stream URL".to_owned())
    })?;
    if !url.starts_with("https://") {
        return Err(MediaError::Parse(
            "innertube returned a non-HTTPS stream URL".to_owned(),
        ));
    }
    Ok(InnertubeAudioStream {
        url,
        itag: format.itag,
        mime_type: format.mime_type,
        bitrate: format.bitrate,
        content_length: format
            .content_length
            .as_deref()
            .and_then(|value| value.parse::<u64>().ok()),
        audio_quality: format.audio_quality,
    })
}

fn validate_download_destination(dest: &Path, max_bytes: u64) -> Result<(), MediaError> {
    if dest.as_os_str().is_empty() {
        return Err(MediaError::InvalidConfig(
            "download destination path is empty".to_owned(),
        ));
    }
    if max_bytes == 0 {
        return Err(MediaError::InvalidConfig(
            "download size limit must be greater than zero".to_owned(),
        ));
    }
    Ok(())
}

fn temp_download_path(parent: &Path, attempt: u32) -> std::path::PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    parent.join(format!(
        ".audio-{}-{nonce}-{attempt}.part",
        std::process::id()
    ))
}

fn io_error(error: std::io::Error) -> MediaError {
    MediaError::Transport(format!("download I/O error: {error}"))
}

impl MediaProvider for InnertubeProvider {
    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn search(&self, request: SearchRequest) -> Result<Vec<SearchResult>, MediaError> {
        self.search_videos(request)
    }
}

fn quality_from_format_metadata(mime_type: &str, bitrate_bps: u64) -> QualityInfo {
    let bitrate_kbps = if bitrate_bps == 0 {
        None
    } else {
        Some(u32::try_from(bitrate_bps.div_ceil(1000)).unwrap_or(u32::MAX))
    };
    let (codec, container) = mime_to_codec_container(mime_type, None);
    let tier = if mime_type.to_ascii_lowercase().contains("flac") {
        QualityTier::Lossless
    } else {
        bitrate_kbps.map_or(QualityTier::Unknown, bitrate_tier)
    };
    QualityInfo {
        tier,
        codec,
        container,
        bitrate_kbps,
        protocol: None,
        ..QualityInfo::default()
    }
}

fn parse_sample_rate_hz(raw: Option<&str>) -> Option<u32> {
    let value = raw?.trim().parse::<u32>().ok()?;
    (1..=768_000).contains(&value).then_some(value)
}

fn channel_count(raw: Option<u32>) -> Option<u8> {
    let value = raw?;
    let channels = u8::try_from(value).ok()?;
    (1..=32).contains(&channels).then_some(channels)
}

fn quality_from_format_metadata_with_details(
    mime_type: &str,
    bitrate_bps: u64,
    sample_rate_hz: Option<u32>,
    channels: Option<u8>,
) -> QualityInfo {
    let mut quality = quality_from_format_metadata(mime_type, bitrate_bps);
    quality.sample_rate_hz = sample_rate_hz.filter(|value| *value > 0);
    quality.channels = channels.filter(|value| *value > 0);
    quality
}

fn quality_from_streaming_format(format: &StreamingFormat) -> QualityInfo {
    let raw_bps = format
        .audio_bitrate
        .map(u64::from)
        .filter(|value| *value > 0)
        .unwrap_or(format.bitrate);
    quality_from_format_metadata_with_details(
        &format.mime_type,
        raw_bps,
        parse_sample_rate_hz(format.audio_sample_rate.as_deref()),
        channel_count(format.audio_channels),
    )
}

fn quality_from_streaming_data(streaming: &StreamingData) -> Option<QualityInfo> {
    let candidates = streaming
        .adaptive_formats
        .iter()
        .chain(streaming.formats.iter())
        .filter(|format| format.has_audio() && !format.has_video())
        .map(quality_from_streaming_format);
    best_quality(candidates)
}

fn resolved_youtube_track_from_info(video_id: &str, info: &VideoInfo) -> ResolvedUrlTrack {
    let details = info.player_response.video_details.as_ref();
    let title = details
        .map(|details| details.title.trim())
        .filter(|title| !title.is_empty())
        .unwrap_or(video_id)
        .to_owned();
    let artist = details
        .map(|details| details.author.trim())
        .filter(|artist| !artist.is_empty())
        .map(str::to_owned);
    let thumbnail_url = details
        .and_then(|details| details.thumbnail.as_ref())
        .and_then(|container| {
            container
                .thumbnails
                .iter()
                .filter(|thumbnail| !thumbnail.url.trim().is_empty())
                .max_by_key(|thumbnail| (thumbnail.width, thumbnail.height))
        })
        .map(|thumbnail| thumbnail.url.trim().to_owned());
    let quality = info
        .player_response
        .streaming_data
        .as_ref()
        .and_then(quality_from_streaming_data);
    ResolvedUrlTrack {
        provider: YOUTUBE_PROVIDER.to_owned(),
        source_id: video_id.to_owned(),
        title,
        artist,
        duration_secs: info.duration_seconds(),
        thumbnail_url,
        quality,
    }
}

fn video_item_to_result(video: &SearchVideoItem) -> Option<SearchResult> {
    let source_id = video.video_id.trim();
    let title = video.title.trim();
    if source_id.is_empty() || title.is_empty() {
        return None;
    }
    let thumbnail_url = video
        .thumbnails
        .iter()
        .filter(|thumbnail| !thumbnail.url.trim().is_empty())
        .max_by_key(|thumbnail| thumbnail.width)
        .map(|thumbnail| thumbnail.url.trim().to_owned());
    let artist = trimmed_non_empty(&video.author).map(str::to_owned);
    Some(SearchResult {
        provider: PROVIDER_NAME.to_owned(),
        source_id: source_id.to_owned(),
        title: title.to_owned(),
        author: artist.clone(),
        duration_secs: video.duration.as_deref().and_then(parse_duration_label),
        url: Some(format!("https://www.youtube.com/watch?v={source_id}")),
        thumbnail_url,
        artist,
        album: None,
        album_artist: None,
        track_number: None,
        year: None,
        quality_hint: None,
    })
}

fn parse_search_cursor(cursor: Option<&str>) -> Result<(usize, Option<String>), MediaError> {
    let Some(cursor) = cursor.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok((0, None));
    };
    let Some((offset, token)) = cursor.split_once('|') else {
        return Err(MediaError::InvalidQuery("invalid search cursor".to_owned()));
    };
    let offset = offset
        .parse::<usize>()
        .map_err(|_| MediaError::InvalidQuery("invalid search cursor".to_owned()))?;
    let continuation = if token.is_empty() {
        None
    } else {
        Some(token.to_owned())
    };
    Ok((offset, continuation))
}

/// Validates a YouTube video id for direct lookup: non-empty, bounded and URL-safe.
pub fn normalize_video_id(raw: &str) -> Result<String, MediaError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(MediaError::InvalidSourceId(raw.to_owned()));
    }
    Ok(trimmed.to_owned())
}

/// Parses a YouTube duration label (`3:22`, `1:02:03`) into whole seconds.
#[must_use]
pub fn parse_duration_label(label: &str) -> Option<u64> {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut total: u64 = 0;
    let mut parts = 0_u32;
    for part in trimmed.split(':') {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let value: u64 = part.parse().ok()?;
        total = total.checked_mul(60)?.checked_add(value)?;
        parts += 1;
        if parts > 3 {
            return None;
        }
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(video_id: &str, title: &str, author: &str, duration: Option<&str>) -> SearchVideoItem {
        SearchVideoItem {
            video_id: video_id.to_owned(),
            title: title.to_owned(),
            author: author.to_owned(),
            channel_id: "UC-test".to_owned(),
            duration: duration.map(str::to_owned),
            view_count: None,
            published_time: None,
            thumbnails: Vec::new(),
            progress_percent: None,
        }
    }

    #[test]
    fn maps_video_item_to_search_result() {
        let item = video(
            "A2VpR8HahKc",
            "  Daft Punk - One More Time (Official Audio) ",
            " Daft Punk ",
            Some("5:21"),
        );
        let result = video_item_to_result(&item).expect("mapped");
        assert_eq!(result.provider, "innertube");
        assert_eq!(result.source_id, "A2VpR8HahKc");
        assert_eq!(result.title, "Daft Punk - One More Time (Official Audio)");
        assert_eq!(result.author.as_deref(), Some("Daft Punk"));
        assert_eq!(result.artist.as_deref(), Some("Daft Punk"));
        assert_eq!(result.album, None);
        assert_eq!(result.quality_hint, None);
        assert_eq!(result.duration_secs, Some(321));
        assert_eq!(
            result.url.as_deref(),
            Some("https://www.youtube.com/watch?v=A2VpR8HahKc")
        );
    }

    #[test]
    fn skips_empty_ids_or_titles() {
        assert!(video_item_to_result(&video("", "Title", "Author", None)).is_none());
        assert!(video_item_to_result(&video("id", "   ", "Author", None)).is_none());
    }

    #[test]
    fn maps_format_metadata_to_structured_quality_without_urls() {
        let opus = quality_from_format_metadata("audio/webm; codecs=\"opus\"", 160_000);
        assert_eq!(opus.tier, crate::discovery::QualityTier::High);
        assert_eq!(opus.codec.as_deref(), Some("opus"));
        assert_eq!(opus.container.as_deref(), Some("webm"));
        assert_eq!(opus.bitrate_kbps, Some(160));
        assert_eq!(opus.protocol, None);
        let aac = quality_from_format_metadata("audio/mp4; codecs=\"mp4a.40.2\"", 128_000);
        assert_eq!(aac.tier, crate::discovery::QualityTier::Medium);
        assert_eq!(aac.codec.as_deref(), Some("aac"));
        assert_eq!(aac.bitrate_kbps, Some(128));
        let serialized = serde_json::to_string(&aac).expect("quality json");
        assert!(!serialized.contains("http"));
        assert!(!serialized.contains("url"));
    }

    #[test]
    fn maps_format_details_to_quality_with_sample_rate_and_channels() {
        let format = StreamingFormat {
            itag: 251,
            mime_type: "audio/webm; codecs=\"opus\"".to_owned(),
            bitrate: 160_000,
            audio_bitrate: Some(160_000),
            audio_sample_rate: Some("48000".to_owned()),
            audio_channels: Some(2),
            ..StreamingFormat::default()
        };
        let quality = quality_from_streaming_format(&format);
        assert_eq!(quality.tier, crate::discovery::QualityTier::High);
        assert_eq!(quality.codec.as_deref(), Some("opus"));
        assert_eq!(quality.container.as_deref(), Some("webm"));
        assert_eq!(quality.bitrate_kbps, Some(160));
        assert_eq!(quality.sample_rate_hz, Some(48_000));
        assert_eq!(quality.channels, Some(2));
        assert_eq!(quality.bit_depth, None);

        assert_eq!(parse_sample_rate_hz(Some(" 44100 ")), Some(44_100));
        assert_eq!(parse_sample_rate_hz(Some("0")), None);
        assert_eq!(parse_sample_rate_hz(Some("not-a-rate")), None);
        assert_eq!(parse_sample_rate_hz(None), None);
        assert_eq!(channel_count(Some(1)), Some(1));
        assert_eq!(channel_count(Some(0)), None);
        assert_eq!(channel_count(Some(1000)), None);
        assert_eq!(channel_count(None), None);

        let detailed = quality_from_format_metadata_with_details(
            "audio/mp4; codecs=\"mp4a.40.2\"",
            128_000,
            Some(44_100),
            Some(2),
        );
        assert_eq!(detailed.bitrate_kbps, Some(128));
        assert_eq!(detailed.sample_rate_hz, Some(44_100));
        assert_eq!(detailed.channels, Some(2));
    }

    #[test]
    fn builds_resolved_url_track_from_video_info() {
        let video_info = VideoInfo {
            player_response: innertube_rs::PlayerResponse {
                playability_status: innertube_rs::PlayabilityStatus {
                    status: "OK".to_owned(),
                    reason: None,
                    playable_in_embed: None,
                    live_streamability: None,
                },
                video_details: Some(innertube_rs::models::video::VideoDetails {
                    video_id: "dQw4w9WgXcQ".to_owned(),
                    title: "  Track Title  ".to_owned(),
                    length_seconds: "213".to_owned(),
                    channel_id: "UC-test".to_owned(),
                    is_owner_viewing: None,
                    short_description: None,
                    is_crawlable: None,
                    thumbnail: Some(innertube_rs::models::video::ThumbnailContainer {
                        thumbnails: vec![innertube_rs::Thumbnail {
                            url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg".to_owned(),
                            width: 480,
                            height: 360,
                        }],
                    }),
                    allow_ratings: None,
                    view_count: None,
                    author: " Artist ".to_owned(),
                    is_private: None,
                    is_unplugged_corpus: None,
                    is_live_content: None,
                    is_live: None,
                }),
                streaming_data: Some(StreamingData {
                    expires_in_seconds: None,
                    formats: Vec::new(),
                    adaptive_formats: vec![StreamingFormat {
                        itag: 251,
                        mime_type: "audio/webm; codecs=\"opus\"".to_owned(),
                        bitrate: 160_000,
                        audio_bitrate: Some(160_000),
                        audio_sample_rate: Some("48000".to_owned()),
                        audio_channels: Some(2),
                        ..StreamingFormat::default()
                    }],
                    dash_manifest_url: None,
                    hls_manifest_url: None,
                }),
                captions: None,
                playback_tracking: None,
                microformat: None,
            },
            watch_next: None,
            cpn: "cpn".to_owned(),
            po_token: None,
        };
        let track = resolved_youtube_track_from_info("dQw4w9WgXcQ", &video_info);
        assert_eq!(track.provider, "youtube");
        assert_eq!(track.source_id, "dQw4w9WgXcQ");
        assert_eq!(track.title, "Track Title");
        assert_eq!(track.artist.as_deref(), Some("Artist"));
        assert_eq!(track.duration_secs, Some(213));
        assert_eq!(
            track.thumbnail_url.as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
        );
        let quality = track.quality.expect("quality");
        assert_eq!(quality.bitrate_kbps, Some(160));
        assert_eq!(quality.sample_rate_hz, Some(48_000));
        assert_eq!(quality.channels, Some(2));
    }

    #[test]
    fn maps_largest_thumbnail_and_parses_search_cursor() {
        let mut item = video("id", "Title", "Author", None);
        item.thumbnails = vec![
            innertube_rs::Thumbnail {
                url: "https://i.ytimg.com/vi/id/default.jpg".to_owned(),
                width: 120,
                height: 90,
            },
            innertube_rs::Thumbnail {
                url: "https://i.ytimg.com/vi/id/hqdefault.jpg".to_owned(),
                width: 480,
                height: 360,
            },
        ];
        let result = video_item_to_result(&item).unwrap();
        assert_eq!(
            result.thumbnail_url.as_deref(),
            Some("https://i.ytimg.com/vi/id/hqdefault.jpg")
        );
        assert_eq!(parse_search_cursor(None).unwrap(), (0, None));
        assert_eq!(
            parse_search_cursor(Some(" 8|abc ")).unwrap(),
            (8, Some("abc".to_owned()))
        );
        assert_eq!(parse_search_cursor(Some("3|")).unwrap(), (3, None));
        assert!(parse_search_cursor(Some("bad")).is_err());
        assert!(parse_search_cursor(Some("x|abc")).is_err());
    }

    #[test]
    fn trims_and_drops_empty_author() {
        let result = video_item_to_result(&video("id", "Title", "   ", None)).unwrap();
        assert!(result.author.is_none());
        assert!(result.duration_secs.is_none());
    }

    #[test]
    fn parses_youtube_duration_labels() {
        assert_eq!(parse_duration_label("3:22"), Some(202));
        assert_eq!(parse_duration_label("1:02:03"), Some(3723));
        assert_eq!(parse_duration_label("59"), Some(59));
        assert_eq!(parse_duration_label(" 4:00 "), Some(240));
        assert_eq!(parse_duration_label(""), None);
        assert_eq!(parse_duration_label("1:2:3:4"), None);
        assert_eq!(parse_duration_label("12:aa"), None);
        assert_eq!(parse_duration_label("-1:00"), None);
        assert_eq!(parse_duration_label("1::00"), None);
    }

    #[test]
    fn validates_video_ids() {
        assert_eq!(normalize_video_id(" A2VpR8HahKc ").unwrap(), "A2VpR8HahKc");
        for bad in [
            "",
            "   ",
            "../etc",
            "abc/def",
            "id with space",
            &"a".repeat(65),
        ] {
            assert!(matches!(
                normalize_video_id(bad),
                Err(MediaError::InvalidSourceId(_))
            ));
        }
    }

    #[test]
    fn provider_name_is_stable() {
        assert_eq!(PROVIDER_NAME, "innertube");
    }

    #[test]
    fn audio_stream_struct_keeps_metadata() {
        let stream = InnertubeAudioStream {
            url: "https://example.invalid/audio".to_owned(),
            itag: 251,
            mime_type: "audio/webm; codecs=\"opus\"".to_owned(),
            bitrate: 160_000,
            content_length: Some(5_212_000),
            audio_quality: Some("AUDIO_QUALITY_HIGH".to_owned()),
        };
        assert_eq!(stream.itag, 251);
        assert_eq!(stream.content_length, Some(5_212_000));
    }

    #[test]
    #[ignore = "requires outbound network access to YouTube"]
    fn live_alternate_clients_resolve_and_download() {
        let provider = InnertubeProvider::new().expect("innertube init");
        let dir = tempfile::tempdir().expect("tempdir");
        let streams = provider
            .resolve_streams_with_client("FGBhQbmPwH8", clients::VISIONOS_NAME, Some("webm"))
            .expect("visionos streams");
        assert!(!streams.is_empty(), "VISIONOS should expose audio formats");
        let user_agent = provider.client_user_agent(Some(clients::VISIONOS_NAME));
        let dest = dir.path().join("visionos.webm");
        let mut seq = 0_u32;
        match provider.attempt_download(
            &streams[0],
            &user_agent,
            &dest,
            dir.path(),
            256 * 1024 * 1024,
            &mut seq,
        ) {
            AttemptOutcome::Success(download) => {
                println!(
                    "VISIONOS: OK itag={} bytes={}",
                    download.stream.itag, download.summary.bytes
                );
                assert!(download.summary.bytes > 100_000);
            }
            AttemptOutcome::Forbidden(detail) => panic!("VISIONOS 403: {detail}"),
            AttemptOutcome::Fatal(error) => panic!("VISIONOS failed: {error}"),
        }
    }

    #[test]
    fn download_destination_and_size_limits_are_validated() {
        assert!(matches!(
            validate_download_destination(Path::new(""), 1024),
            Err(MediaError::InvalidConfig(_))
        ));
        assert!(matches!(
            validate_download_destination(Path::new("track.webm"), 0),
            Err(MediaError::InvalidConfig(_))
        ));
        assert!(validate_download_destination(Path::new("track.webm"), 1024).is_ok());
    }

    #[test]
    fn temp_download_paths_are_hidden_part_files_in_the_parent() {
        let parent = Path::new("/tmp/cache");
        let first = temp_download_path(parent, 0);
        let second = temp_download_path(parent, 1);
        assert_eq!(first.parent(), Some(parent));
        assert_eq!(second.parent(), Some(parent));
        let name = first.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with(".audio-"));
        assert!(name.ends_with(".part"));
        assert_ne!(first, second);
    }

    #[test]
    fn injects_pot_query_param_preserving_existing_url_parts() {
        assert_eq!(
            inject_pot_into_url("https://media.example/videoplayback", Some("token")),
            "https://media.example/videoplayback?pot=token"
        );
        assert_eq!(
            inject_pot_into_url(
                "https://media.example/videoplayback?expire=1&sig=abc",
                Some("token")
            ),
            "https://media.example/videoplayback?expire=1&sig=abc&pot=token"
        );
        assert_eq!(
            inject_pot_into_url("https://media.example/videoplayback?", Some("token")),
            "https://media.example/videoplayback?pot=token"
        );
        assert_eq!(
            inject_pot_into_url("https://media.example/videoplayback?a=1&", Some("token")),
            "https://media.example/videoplayback?a=1&pot=token"
        );
        assert_eq!(
            inject_pot_into_url(
                "https://media.example/videoplayback?a=1#fragment",
                Some("token")
            ),
            "https://media.example/videoplayback?a=1&pot=token#fragment"
        );
        assert_eq!(
            inject_pot_into_url(
                "https://media.example/videoplayback#fragment",
                Some("token")
            ),
            "https://media.example/videoplayback?pot=token#fragment"
        );
        assert_eq!(
            inject_pot_into_url("https://media.example/videoplayback", Some("  ")),
            "https://media.example/videoplayback"
        );
        assert_eq!(
            inject_pot_into_url("https://media.example/videoplayback", None),
            "https://media.example/videoplayback"
        );
    }

    #[test]
    fn pot_injection_encodes_and_does_not_duplicate_existing_token() {
        let url = inject_pot_into_url(
            "https://media.example/videoplayback?expire=1",
            Some("tok+en/with=chars"),
        );
        let parsed = url::Url::parse(&url).expect("valid URL");
        let pot = parsed
            .query_pairs()
            .find(|(key, _)| key == "pot")
            .map(|(_, value)| value.into_owned());
        assert_eq!(pot.as_deref(), Some("tok+en/with=chars"));
        assert!(url.contains("pot=tok%2Ben%2Fwith%3Dchars"), "{url}");

        let existing = "https://media.example/videoplayback?expire=1&pot=existing#frag";
        assert_eq!(inject_pot_into_url(existing, Some("new")), existing);
        let fragment_only = "https://media.example/videoplayback?expire=1#pot=fragment";
        assert_eq!(
            inject_pot_into_url(fragment_only, Some("new")),
            "https://media.example/videoplayback?expire=1&pot=new#pot=fragment"
        );
    }

    #[test]
    fn stream_urls_apply_pot_and_range_without_malformed_query() {
        assert_eq!(
            build_stream_urls("https://media.example/videoplayback", Some("tok"), 1023),
            (
                "https://media.example/videoplayback?pot=tok".to_owned(),
                "https://media.example/videoplayback?pot=tok&range=0-1023".to_owned()
            )
        );
        assert_eq!(
            build_stream_urls(
                "https://media.example/videoplayback?expire=1#frag",
                Some("tok"),
                1023
            ),
            (
                "https://media.example/videoplayback?expire=1&pot=tok#frag".to_owned(),
                "https://media.example/videoplayback?expire=1&pot=tok&range=0-1023#frag".to_owned()
            )
        );
        assert_eq!(
            build_stream_urls(
                "https://media.example/videoplayback?pot=already&expire=1",
                Some("new"),
                1023
            ),
            (
                "https://media.example/videoplayback?pot=already&expire=1".to_owned(),
                "https://media.example/videoplayback?pot=already&expire=1&range=0-1023".to_owned()
            )
        );
    }

    #[test]
    fn cookie_header_is_trimmed_and_rejects_blank_or_invalid_values() {
        assert_eq!(
            cookie_header_value(Some("  SID=abc; HSID=def  ")),
            Some("SID=abc; HSID=def")
        );
        assert_eq!(cookie_header_value(Some("   ")), None);
        assert_eq!(cookie_header_value(None), None);
        assert_eq!(cookie_header_value(Some("SID=abc\r\nX-Evil: 1")), None);
    }

    #[test]
    fn fallback_clients_have_aliases_and_user_agents() {
        for client in FALLBACK_CLIENTS {
            let alias = resolve_client_alias(client).to_ascii_uppercase();
            assert!(
                innertube_rs::constants::SUPPORTED_CLIENTS.contains(&alias.as_str()),
                "{client} maps to unsupported client {alias}"
            );
            assert!(
                client_user_agent_constant(client).is_some(),
                "{client} has no user-agent mapping"
            );
        }
        assert_eq!(
            client_user_agent_constant(clients::TV_NAME),
            Some(clients::TV_USER_AGENT)
        );
        assert_eq!(
            client_user_agent_constant(clients::ANDROID_MUSIC_NAME),
            Some(clients::ANDROID_USER_AGENT)
        );
        assert_eq!(client_user_agent_constant("UNKNOWN_CLIENT"), None);
    }
}
