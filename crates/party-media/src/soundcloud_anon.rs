//! Default no-auth SoundCloud provider backed by the `rsoundcloud` crate.
//!
//! [`rsoundcloud`](https://github.com/barthofu/rsoundcloud) wraps SoundCloud's internal v2 read
//! API and discovers a public web client id automatically (no developer app, no OAuth token, no
//! embedded secret). This makes SoundCloud work out of the box like YouTube through
//! `innertube-rs`. The official OAuth provider in [`crate::soundcloud`] remains available as an
//! optional fallback when developer credentials exist.
//!
//! Playback downloads are performed in-process with bounded size and SHA-256 verification.
//! SoundCloud mostly serves HLS now: fMP4/AAC playlists (`init.mp4` + `.m4s`) are concatenated
//! into one fragmented MP4 file, and MP3 HLS segments are concatenated into one MP3 file, both
//! decodable by the existing `party-audio` pipeline. Encrypted HLS variants are skipped.
//!
//! Limitations: this uses an unofficial API and scraped client id that SoundCloud may change or
//! block at any time; only public, unencrypted, streamable tracks are supported. Failures are
//! reported as bounded provider errors without panicking.

use std::fmt;
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rsoundcloud::http::Query;
use rsoundcloud::models::track::{Track, Transcoding};
use rsoundcloud::{CollectionParams, ResourceId, SearchApi, SoundCloudClient, TracksApi};
use sha2::{Digest, Sha256};
use tokio::runtime::{Builder, Runtime};
use url::Url;

use crate::discovery::{QualityInfo, quality_from_transcoding};
use crate::download::DownloadSummary;
use crate::http::{CONTROL_TIMEOUT_SECS, HttpProfile, shared_http_agent};
use crate::provider::{
    MediaError, MediaProvider, SearchPage, SearchRequest, SearchResult, TrackMetadata, clamp_limit,
    normalize_query, trimmed_non_empty,
};
use crate::streaming::{GrowingFile, GrowingFileWriter};
use crate::urls::{
    MAX_SOUNDCLOUD_REDIRECTS, ParsedMusicUrl, ResolvedUrlTrack, UrlParseError, parse_music_url,
    resolve_soundcloud_redirect_target,
};

/// Provider identifier stored in party proposals and search results.
pub const PROVIDER_NAME: &str = "soundcloud";
/// SoundCloud internal API origin used by `rsoundcloud`.
pub const INTERNAL_API_ORIGIN: &str = "https://api-v2.soundcloud.com";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/131.0 Safari/537.36";
const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;
const COPY_BUFFER_BYTES: usize = 64 * 1024;
const MAX_ERROR_CHARS: usize = 240;

/// Resolved SoundCloud audio stream metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundCloudAnonStream {
    /// Numeric SoundCloud track id as a string.
    pub source_id: String,
    /// Direct media URL: an HLS playlist URL or a progressive file URL.
    pub url: String,
    /// `hls` or `progressive`.
    pub protocol: String,
    /// MIME type reported by SoundCloud.
    pub mime_type: String,
    /// Quality label (`hq`, `sq`, `lq`).
    pub quality: String,
    /// Full track duration in whole seconds when known.
    pub duration_secs: Option<u64>,
}

/// Result of a completed (or reused) SoundCloud audio download.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundCloudAnonDownload {
    /// Local file path (`.m4a` for AAC/fMP4 or `.mp3` for MP3).
    pub path: PathBuf,
    /// MIME type of the downloaded audio.
    pub mime_type: String,
    /// Byte count and SHA-256 of the file on disk.
    pub summary: DownloadSummary,
    /// Whether an already cached file was reused without network access.
    pub cached: bool,
    /// Track duration in seconds when known (from SoundCloud metadata or cache sidecar).
    pub duration_secs: Option<f64>,
}

/// Progress reported while downloading SoundCloud audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DownloadProgress {
    /// Total bytes written so far (including the HLS init segment when present).
    pub bytes: u64,
    /// Completed media segments (0 for progressive downloads).
    pub segments_completed: usize,
    /// Total media segments when known (0 for progressive downloads).
    pub segments_total: usize,
}

/// Parsed HLS media playlist with absolute HTTPS URLs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HlsPlaylist {
    /// Optional initialization segment (`#EXT-X-MAP`).
    pub init: Option<String>,
    /// Media segment URLs in playlist order.
    pub segments: Vec<String>,
}

/// Result of preparing a SoundCloud audio download for playback.
#[derive(Debug)]
pub enum SoundCloudDownloadStart {
    /// A complete file was already in the cache.
    Cached(SoundCloudAnonDownload),
    /// A temporary growing file was created; run the job to finish the download.
    Streaming(Box<SoundCloudDownloadJob>),
}

/// Prepared SoundCloud download whose growing file can be decoded while it is still running.
#[derive(Debug)]
pub struct SoundCloudDownloadJob {
    growing: GrowingFile,
    stream: SoundCloudAnonStream,
    playlist: Option<HlsPlaylist>,
    cache_dir: PathBuf,
    dest: PathBuf,
    temp_path: PathBuf,
    max_bytes: u64,
    track_id: u64,
}

impl SoundCloudDownloadJob {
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

    /// MIME type of the resolved stream (used as a decoder hint while streaming).
    #[must_use]
    pub fn mime_type(&self) -> &str {
        &self.stream.mime_type
    }

    /// Final cache path after a successful download.
    #[must_use]
    pub fn final_path(&self) -> &Path {
        &self.dest
    }

    /// Track duration in seconds when known from SoundCloud metadata.
    #[must_use]
    pub fn duration_secs(&self) -> Option<f64> {
        self.stream.duration_secs.map(|seconds| seconds as f64)
    }

    /// Runs the download, writing progressively to the growing file and then publishing it into
    /// the cache atomically.
    ///
    /// `on_progress` returning `false` cancels the download and removes the temporary file,
    /// returning [`MediaError::Cancelled`].
    pub fn run<F>(self, mut on_progress: F) -> Result<SoundCloudAnonDownload, MediaError>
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
        let result = if self.stream.protocol == "hls" {
            match self.playlist.as_ref() {
                Some(playlist) => {
                    download_hls_to_writer(playlist, &mut writer, self.max_bytes, &mut on_progress)
                }
                None => Err(MediaError::Upstream(
                    "SoundCloud HLS playlist is missing".to_owned(),
                )),
            }
        } else {
            download_progressive_to_writer(
                &self.stream.url,
                &mut writer,
                self.max_bytes,
                &mut on_progress,
            )
        };
        let summary = match result {
            Ok(summary) => summary,
            Err(error) => {
                writer.fail(error.to_string());
                let _ = fs::remove_file(&self.temp_path);
                return Err(error);
            }
        };
        if let Err(error) = validate_downloaded_stream_duration(&self.stream, &self.temp_path) {
            writer.fail(error.to_string());
            let _ = fs::remove_file(&self.temp_path);
            return Err(error);
        }
        if let Err(error) = fs::rename(&self.temp_path, &self.dest) {
            writer.fail(error.to_string());
            let _ = fs::remove_file(&self.temp_path);
            return Err(io_error(error));
        }
        if let Err(error) = writer.finish() {
            let _ = fs::remove_file(&self.dest);
            return Err(io_error(error));
        }
        let duration_secs = self.stream.duration_secs.map(|seconds| seconds as f64);
        if let Some(seconds) = duration_secs {
            let _ = fs::write(
                duration_sidecar(&self.cache_dir, self.track_id),
                seconds.to_string(),
            );
        }
        Ok(SoundCloudAnonDownload {
            path: self.dest,
            mime_type: self.stream.mime_type,
            summary,
            cached: false,
            duration_secs,
        })
    }
}

/// Kind of unencrypted SoundCloud transcoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscodingKind {
    /// HLS playlist.
    Hls,
    /// Single progressive media file.
    Progressive,
}

/// No-auth SoundCloud search and playback provider.
pub struct SoundCloudAnonProvider {
    runtime: Runtime,
    client: SoundCloudClient,
}

impl fmt::Debug for SoundCloudAnonProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SoundCloudAnonProvider")
            .field("provider", &PROVIDER_NAME)
            .finish_non_exhaustive()
    }
}

impl SoundCloudAnonProvider {
    /// Creates the provider and discovers a public web client id through `rsoundcloud`.
    pub fn new() -> Result<Self, MediaError> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| {
                MediaError::ProviderUnavailable(format!(
                    "soundcloud runtime initialization failed: {error}"
                ))
            })?;
        let client = runtime
            .block_on(SoundCloudClient::new(None, None))
            .map_err(|error| {
                MediaError::ProviderUnavailable(format!(
                    "SoundCloud client initialization failed: {}",
                    bounded_error(&error.to_string())
                ))
            })?;
        Ok(Self { runtime, client })
    }

    /// Searches public SoundCloud tracks and maps them to [`SearchResult`].
    pub fn search(&self, request: SearchRequest) -> Result<Vec<SearchResult>, MediaError> {
        self.search_page(request, None).map(|page| page.results)
    }

    /// Searches one page of SoundCloud tracks. The cursor is the numeric result offset.
    pub fn search_page(
        &self,
        request: SearchRequest,
        cursor: Option<&str>,
    ) -> Result<SearchPage, MediaError> {
        let query = normalize_query(&request.query)?;
        let limit = clamp_limit(request.limit);
        let offset = parse_search_offset(cursor)?;
        let tracks = self
            .runtime
            .block_on(self.client.search_tracks(
                query,
                CollectionParams::new(Some(limit as u32), Some(offset as u32)),
            ))
            .map_err(|error| {
                MediaError::Upstream(format!(
                    "SoundCloud search failed: {}",
                    bounded_error(&error.to_string())
                ))
            })?;
        let fetched = tracks.len();
        let results: Vec<SearchResult> = tracks
            .iter()
            .filter_map(track_to_search_result)
            .take(limit)
            .collect();
        let next_cursor = if fetched >= limit {
            Some((offset + limit).to_string())
        } else {
            None
        };
        Ok(SearchPage {
            results,
            next_cursor,
        })
    }

    /// Resolves a SoundCloud track permalink (or allowlisted `on.soundcloud.com` short link) to
    /// authoritative metadata and the numeric track id via the `rsoundcloud` resolve endpoint.
    pub fn url_track_metadata(&self, raw_url: &str) -> Result<ResolvedUrlTrack, MediaError> {
        let permalink = resolve_soundcloud_permalink_url(raw_url)?;
        let track = self
            .runtime
            .block_on(self.client.get_track(ResourceId::Url(permalink)))
            .map_err(|error| {
                MediaError::Upstream(format!(
                    "SoundCloud URL resolution failed: {}",
                    bounded_error(&error.to_string())
                ))
            })?;
        if track.track.id == 0 {
            return Err(MediaError::Upstream(
                "SoundCloud returned a track without an id".to_owned(),
            ));
        }
        if !track.track.streamable {
            return Err(MediaError::Upstream(
                "this SoundCloud track is not streamable".to_owned(),
            ));
        }
        Ok(resolved_track_from_soundcloud(&track))
    }

    /// Resolves the artwork thumbnail URL for a track id, if it has one.
    pub fn artwork_url(&self, source_id: &str) -> Result<Option<String>, MediaError> {
        let track_id = parse_source_id(source_id)?;
        let track = self
            .runtime
            .block_on(self.client.get_track(ResourceId::Id(track_id)))
            .map_err(|error| {
                MediaError::Upstream(format!(
                    "SoundCloud track lookup failed: {}",
                    bounded_error(&error.to_string())
                ))
            })?;
        Ok(soundcloud_thumbnail_url(track.track.artwork_url.as_deref()))
    }

    /// Resolves authoritative title/uploader metadata for a SoundCloud track id.
    pub fn track_metadata(&self, source_id: &str) -> Result<Option<TrackMetadata>, MediaError> {
        let track_id = parse_source_id(source_id)?;
        let track = self
            .runtime
            .block_on(self.client.get_track(ResourceId::Id(track_id)))
            .map_err(|error| {
                MediaError::Upstream(format!(
                    "SoundCloud track lookup failed: {}",
                    bounded_error(&error.to_string())
                ))
            })?;
        let title = trimmed_non_empty(&track.track.title).map(str::to_owned);
        let artist = trimmed_non_empty(&track.user.username).map(str::to_owned);
        if title.is_none() && artist.is_none() {
            return Ok(None);
        }
        Ok(Some(TrackMetadata { title, artist }))
    }

    /// Returns a metadata-only audio quality summary derived from the track's unencrypted
    /// transcodings. No stream URL is resolved, fetched, returned or logged.
    pub fn audio_quality_summary(&self, source_id: &str) -> Result<QualityInfo, MediaError> {
        let track_id = parse_source_id(source_id)?;
        let track = self
            .runtime
            .block_on(self.client.get_track(ResourceId::Id(track_id)))
            .map_err(|error| {
                MediaError::Upstream(format!(
                    "SoundCloud track lookup failed: {}",
                    bounded_error(&error.to_string())
                ))
            })?;
        if !track.track.streamable {
            return Err(MediaError::Upstream(
                "this SoundCloud track is not streamable".to_owned(),
            ));
        }
        let candidates = ordered_transcodings(&track.track.media.transcodings);
        let Some(transcoding) = candidates.first().copied() else {
            return Err(no_full_stream_error(&track.track.media.transcodings));
        };
        Ok(transcoding_quality(transcoding))
    }

    /// Resolves the best unencrypted stream URL for a SoundCloud track id.
    pub fn resolve_stream(&self, source_id: &str) -> Result<SoundCloudAnonStream, MediaError> {
        self.resolve_candidate(source_id).map(|(stream, _)| stream)
    }

    /// Downloads a track into `cache_dir`, reusing an existing non-empty cached file.
    ///
    /// The returned path extension matches the selected stream (`.m4a` for fMP4/AAC,
    /// `.mp3` for MP3). Downloads are atomic, size-bounded and hashed with SHA-256.
    pub fn download_audio(
        &self,
        source_id: &str,
        cache_dir: &Path,
        max_bytes: u64,
    ) -> Result<SoundCloudAnonDownload, MediaError> {
        self.download_audio_with_progress(source_id, cache_dir, max_bytes, |_| true)
    }

    /// Downloads a track with progress reporting and cooperative cancellation.
    ///
    /// `on_progress` is called with the bytes written and segment counters. Returning `false`
    /// cancels the download, removes the temporary file and returns [`MediaError::Cancelled`].
    pub fn download_audio_with_progress<F>(
        &self,
        source_id: &str,
        cache_dir: &Path,
        max_bytes: u64,
        on_progress: F,
    ) -> Result<SoundCloudAnonDownload, MediaError>
    where
        F: FnMut(DownloadProgress) -> bool,
    {
        match self.start_download_audio(source_id, cache_dir, max_bytes)? {
            SoundCloudDownloadStart::Cached(download) => Ok(download),
            SoundCloudDownloadStart::Streaming(job) => job.run(on_progress),
        }
    }

    /// Resolves a track and either returns a cached file or prepares a streaming download job.
    ///
    /// The streaming job exposes a [`GrowingFile`] whose bytes can be decoded while the job is
    /// still downloading in another thread. Calling [`SoundCloudDownloadJob::run`] finishes the
    /// download, renames the temporary file into the cache and writes the duration sidecar.
    pub fn start_download_audio(
        &self,
        source_id: &str,
        cache_dir: &Path,
        max_bytes: u64,
    ) -> Result<SoundCloudDownloadStart, MediaError> {
        if cache_dir.as_os_str().is_empty() {
            return Err(MediaError::InvalidConfig(
                "SoundCloud cache directory is empty".to_owned(),
            ));
        }
        if max_bytes == 0 {
            return Err(MediaError::InvalidConfig(
                "download size limit must be greater than zero".to_owned(),
            ));
        }
        let track_id = parse_source_id(source_id)?;
        fs::create_dir_all(cache_dir).map_err(io_error)?;
        if let Some(cached) = cached_file(cache_dir, track_id, max_bytes)? {
            return Ok(SoundCloudDownloadStart::Cached(cached));
        }

        let (stream, playlist) = self.resolve_candidate(source_id)?;
        let extension = audio_extension_for_stream(&stream);
        let dest = cache_dir.join(format!("soundcloud-{track_id}.{extension}"));
        if let Some(cached) = cached_file(cache_dir, track_id, max_bytes)? {
            return Ok(SoundCloudDownloadStart::Cached(cached));
        }
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let temp_path = cache_dir.join(format!(
            ".soundcloud-{track_id}-{}-{nonce}.part",
            std::process::id()
        ));
        let growing = GrowingFile::create(&temp_path).map_err(io_error)?;
        Ok(SoundCloudDownloadStart::Streaming(Box::new(
            SoundCloudDownloadJob {
                growing,
                stream,
                playlist,
                cache_dir: cache_dir.to_path_buf(),
                dest,
                temp_path,
                max_bytes,
                track_id,
            },
        )))
    }

    fn resolve_candidate(
        &self,
        source_id: &str,
    ) -> Result<(SoundCloudAnonStream, Option<HlsPlaylist>), MediaError> {
        let track_id = parse_source_id(source_id)?;
        let track = self
            .runtime
            .block_on(self.client.get_track(ResourceId::Id(track_id)))
            .map_err(|error| {
                MediaError::Upstream(format!(
                    "SoundCloud track lookup failed: {}",
                    bounded_error(&error.to_string())
                ))
            })?;
        if !track.track.streamable {
            return Err(MediaError::Upstream(
                "this SoundCloud track is not streamable".to_owned(),
            ));
        }
        let candidates = ordered_transcodings(&track.track.media.transcodings);
        if candidates.is_empty() {
            return Err(no_full_stream_error(&track.track.media.transcodings));
        }
        let mut last_error = String::from("no supported transcoding");
        for transcoding in candidates {
            let Some(kind) = transcoding_kind(transcoding) else {
                continue;
            };
            let relative_path = match relative_transcoding_path(&transcoding.url) {
                Ok(path) => path,
                Err(error) => {
                    last_error = error.to_string();
                    continue;
                }
            };
            let mut query = Query::new();
            let authorization = track.track.track_authorization.trim();
            if !authorization.is_empty() {
                query.insert("track_authorization".to_owned(), authorization.to_owned());
            }
            let body = match self
                .runtime
                .block_on(self.client.api_get(&relative_path, query))
            {
                Ok(body) => body,
                Err(error) => {
                    last_error = bounded_error(&error.to_string());
                    continue;
                }
            };
            let stream_url = match extract_stream_url(&body) {
                Ok(url) => url,
                Err(error) => {
                    last_error = error.to_string();
                    continue;
                }
            };
            let playlist = if kind == TranscodingKind::Hls {
                match fetch_manifest_and_parse(&stream_url) {
                    Ok(playlist) => Some(playlist),
                    Err(error) => {
                        last_error = error.to_string();
                        continue;
                    }
                }
            } else {
                None
            };
            let duration_secs = track_duration_secs(&track.track);
            return Ok((
                SoundCloudAnonStream {
                    source_id: track_id.to_string(),
                    url: stream_url,
                    protocol: protocol_name(kind).to_owned(),
                    mime_type: transcoding.format.mime_type.clone(),
                    quality: transcoding.quality.clone(),
                    duration_secs,
                },
                playlist,
            ));
        }
        Err(MediaError::Upstream(format!(
            "no playable SoundCloud stream available: {last_error}"
        )))
    }
}

impl MediaProvider for SoundCloudAnonProvider {
    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn search(&self, request: SearchRequest) -> Result<Vec<SearchResult>, MediaError> {
        self.search(request)
    }
}

/// Converts a supported transcoding into structured quality metadata without touching its URL.
#[must_use]
pub fn transcoding_quality(transcoding: &Transcoding) -> QualityInfo {
    quality_from_transcoding(
        &transcoding.format.protocol,
        &transcoding.format.mime_type,
        &transcoding.preset,
        &transcoding.quality,
    )
}

fn resolved_track_from_soundcloud(track: &Track) -> ResolvedUrlTrack {
    let title = trimmed_non_empty(&track.track.title)
        .unwrap_or("SoundCloud track")
        .to_owned();
    let artist = trimmed_non_empty(&track.user.username).map(str::to_owned);
    let thumbnail_url = soundcloud_thumbnail_url(track.track.artwork_url.as_deref())
        .or_else(|| soundcloud_thumbnail_url(trimmed_non_empty(&track.user.avatar_url)));
    let quality = ordered_transcodings(&track.track.media.transcodings)
        .first()
        .map(|transcoding| transcoding_quality(transcoding));
    ResolvedUrlTrack {
        provider: PROVIDER_NAME.to_owned(),
        source_id: track.track.id.to_string(),
        title,
        artist,
        duration_secs: track_duration_secs(&track.track),
        thumbnail_url,
        quality,
    }
}

/// Resolves a SoundCloud permalink or allowlisted `on.soundcloud.com` short link to a canonical
/// `https://soundcloud.com/<user>/<track>` permalink.
///
/// Short links are followed through at most [`MAX_SOUNDCLOUD_REDIRECTS`] redirects; every hop
/// must remain on an allowlisted SoundCloud host over HTTPS.
pub fn resolve_soundcloud_permalink_url(raw_url: &str) -> Result<String, MediaError> {
    match parse_music_url(raw_url).map_err(soundcloud_url_error)? {
        ParsedMusicUrl::SoundCloud {
            permalink,
            short: false,
        } => Ok(permalink),
        ParsedMusicUrl::SoundCloud {
            permalink,
            short: true,
        } => follow_soundcloud_short_link(&permalink, fetch_soundcloud_short_redirect),
        ParsedMusicUrl::YouTube { .. } => Err(MediaError::Parse(
            "expected a SoundCloud track URL".to_owned(),
        )),
    }
}

fn soundcloud_url_error(error: UrlParseError) -> MediaError {
    MediaError::Parse(format!("invalid music URL: {error}"))
}

fn follow_soundcloud_short_link<F>(
    initial_short_url: &str,
    mut fetch_redirect: F,
) -> Result<String, MediaError>
where
    F: FnMut(&str) -> Result<Option<String>, MediaError>,
{
    let mut current = match parse_music_url(initial_short_url).map_err(soundcloud_url_error)? {
        ParsedMusicUrl::SoundCloud {
            permalink,
            short: true,
        } => permalink,
        ParsedMusicUrl::SoundCloud {
            permalink,
            short: false,
        } => return Ok(permalink),
        ParsedMusicUrl::YouTube { .. } => {
            return Err(MediaError::Parse(
                "expected a SoundCloud track URL".to_owned(),
            ));
        }
    };
    for hop in 0..=MAX_SOUNDCLOUD_REDIRECTS {
        let Some(location) = fetch_redirect(&current)? else {
            return Err(MediaError::Upstream(
                "SoundCloud short link did not redirect to a track URL".to_owned(),
            ));
        };
        let target = resolve_soundcloud_redirect_target(&current, &location)
            .map_err(soundcloud_url_error)?;
        match target {
            ParsedMusicUrl::SoundCloud {
                permalink,
                short: false,
            } => return Ok(permalink),
            ParsedMusicUrl::SoundCloud {
                permalink,
                short: true,
            } => {
                if hop == MAX_SOUNDCLOUD_REDIRECTS {
                    break;
                }
                current = permalink;
            }
            ParsedMusicUrl::YouTube { .. } => {
                return Err(MediaError::Upstream(
                    "SoundCloud short link redirected outside SoundCloud".to_owned(),
                ));
            }
        }
    }
    Err(MediaError::Upstream(
        "SoundCloud short link exceeded the redirect limit".to_owned(),
    ))
}

fn short_redirect_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(CONTROL_TIMEOUT_SECS)))
            .http_status_as_error(false)
            .max_redirects(0)
            .build()
            .into()
    })
}

fn fetch_soundcloud_short_redirect(url: &str) -> Result<Option<String>, MediaError> {
    let response = short_redirect_agent()
        .get(url)
        .header("User-Agent", BROWSER_USER_AGENT)
        .header("Accept", "text/html,application/xhtml+xml")
        .call()
        .map_err(|error| {
            MediaError::Transport(format!(
                "SoundCloud short link resolution failed: {}",
                bounded_error(&error.to_string())
            ))
        })?;
    let status = response.status().as_u16();
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        return Ok(location);
    }
    if crate::http::status_is_success(status) {
        return Ok(None);
    }
    Err(MediaError::Transport(format!(
        "SoundCloud short link resolution failed: http status: {status}"
    )))
}

fn track_to_search_result(track: &Track) -> Option<SearchResult> {
    let source_id = track.track.id;
    if source_id == 0 || !track.track.streamable {
        return None;
    }
    let title = track.track.title.trim();
    if title.is_empty() {
        return None;
    }
    let candidates = ordered_transcodings(&track.track.media.transcodings);
    let best_transcoding = candidates.first().copied()?;
    let artist = trimmed_non_empty(&track.user.username).map(str::to_owned);
    Some(SearchResult {
        provider: PROVIDER_NAME.to_owned(),
        source_id: source_id.to_string(),
        title: title.to_owned(),
        author: artist.clone(),
        duration_secs: track_duration_secs(&track.track),
        url: trimmed_non_empty(&track.track.permalink_url).map(str::to_owned),
        thumbnail_url: soundcloud_thumbnail_url(track.track.artwork_url.as_deref()),
        artist,
        album: None,
        album_artist: None,
        track_number: None,
        year: None,
        quality_hint: Some(transcoding_quality(best_transcoding)),
    })
}

/// Converts a SoundCloud artwork URL to a reasonably sized square thumbnail URL.
#[must_use]
pub fn soundcloud_thumbnail_url(artwork_url: Option<&str>) -> Option<String> {
    let raw = artwork_url?.trim();
    let upscaled = raw.replace("-large.", "-t500x500.");
    validate_https_url(&upscaled).ok()?;
    Some(upscaled)
}

fn parse_search_offset(cursor: Option<&str>) -> Result<usize, MediaError> {
    let Some(cursor) = cursor.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(0);
    };
    if cursor.len() > 9 || !cursor.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(MediaError::InvalidQuery("invalid search cursor".to_owned()));
    }
    cursor
        .parse::<usize>()
        .map_err(|_| MediaError::InvalidQuery("invalid search cursor".to_owned()))
}

fn track_duration_secs(track: &rsoundcloud::models::track::BaseTrack) -> Option<u64> {
    let millis = if track.full_duration > 0 {
        track.full_duration
    } else {
        track.duration
    };
    u64::try_from(millis).ok().map(|value| value / 1_000)
}

/// Parses a SoundCloud track id (`123`, `soundcloud:tracks:123`) into its numeric id.
pub fn parse_source_id(raw: &str) -> Result<u64, MediaError> {
    let trimmed = raw.trim();
    let digits = trimmed
        .strip_prefix("soundcloud:tracks:")
        .unwrap_or(trimmed);
    if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(MediaError::InvalidSourceId(raw.to_owned()));
    }
    let id = digits
        .parse::<u64>()
        .map_err(|_| MediaError::InvalidSourceId(raw.to_owned()))?;
    if id == 0 {
        return Err(MediaError::InvalidSourceId(raw.to_owned()));
    }
    Ok(id)
}

fn preview_only_error() -> MediaError {
    MediaError::Upstream(
        "SoundCloud only provides a preview snippet for this track; full track playback is not supported"
            .to_owned(),
    )
}

fn no_full_stream_error(transcodings: &[Transcoding]) -> MediaError {
    if transcodings.iter().any(|transcoding| transcoding.snipped) {
        preview_only_error()
    } else {
        MediaError::Upstream("this SoundCloud track has no unencrypted stream".to_owned())
    }
}

/// Returns the unencrypted kind of a transcoding, or `None` for unsupported/encrypted/preview ones.
///
/// SoundCloud marks short preview snippets with `snipped: true`. They must never be selected or
/// cached as complete tracks, so they are rejected here alongside encrypted formats.
#[must_use]
pub fn transcoding_kind(transcoding: &Transcoding) -> Option<TranscodingKind> {
    if transcoding.snipped {
        return None;
    }
    let mime = transcoding.format.mime_type.to_ascii_lowercase();
    let supported_mime = mime.starts_with("audio/mp4")
        || mime.starts_with("audio/mpeg")
        || mime.starts_with("audio/mpegurl");
    if !supported_mime || transcoding.url.trim().is_empty() {
        return None;
    }
    match transcoding.format.protocol.to_ascii_lowercase().as_str() {
        "hls" => Some(TranscodingKind::Hls),
        "progressive" => Some(TranscodingKind::Progressive),
        _ => None,
    }
}

/// Filters out encrypted/unsupported transcodings and orders them best-first.
///
/// Quality (`hq` > `sq` > `lq`) dominates, then format preference (HLS fMP4/AAC, HLS MP3,
/// progressive, HLS `mpegurl`). Callers iterate the result and fall back on broken variants.
#[must_use]
pub fn ordered_transcodings(transcodings: &[Transcoding]) -> Vec<&Transcoding> {
    let mut candidates: Vec<&Transcoding> = transcodings
        .iter()
        .filter(|transcoding| transcoding_kind(transcoding).is_some())
        .collect();
    candidates.sort_by(|left, right| {
        quality_rank(&right.quality)
            .cmp(&quality_rank(&left.quality))
            .then_with(|| {
                format_rank(right)
                    .cmp(&format_rank(left))
                    .then_with(|| left.url.cmp(&right.url))
            })
    });
    candidates
}

fn quality_rank(quality: &str) -> u8 {
    match quality.trim().to_ascii_lowercase().as_str() {
        "hq" => 3,
        "sq" => 2,
        "lq" => 1,
        _ => 0,
    }
}

fn format_rank(transcoding: &Transcoding) -> u8 {
    let protocol = transcoding.format.protocol.to_ascii_lowercase();
    let mime = transcoding.format.mime_type.to_ascii_lowercase();
    match (protocol.as_str(), mime.as_str()) {
        ("hls", value) if value.starts_with("audio/mp4") => 5,
        ("hls", value) if value.starts_with("audio/mpegurl") => 4,
        ("hls", value) if value.starts_with("audio/mpeg") => 3,
        ("progressive", value) if value.starts_with("audio/mp4") => 2,
        ("progressive", value) if value.starts_with("audio/mpeg") => 1,
        _ => 0,
    }
}

fn protocol_name(kind: TranscodingKind) -> &'static str {
    match kind {
        TranscodingKind::Hls => "hls",
        TranscodingKind::Progressive => "progressive",
    }
}

fn relative_transcoding_path(url: &str) -> Result<String, MediaError> {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix(INTERNAL_API_ORIGIN)
        && rest.starts_with('/')
    {
        return Ok(rest.to_owned());
    }
    if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        return Ok(trimmed.to_owned());
    }
    Err(MediaError::Upstream(
        "SoundCloud returned an unexpected transcoding URL".to_owned(),
    ))
}

fn extract_stream_url(body: &str) -> Result<String, MediaError> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| MediaError::Parse("invalid SoundCloud stream response".to_owned()))?;
    let url = value
        .get("url")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| MediaError::Upstream("SoundCloud stream response has no URL".to_owned()))?;
    validate_https_url(url)?;
    Ok(url.to_owned())
}

/// Validates an absolute HTTPS media URL (no credentials, no whitespace/control characters).
pub fn validate_https_url(raw: &str) -> Result<Url, MediaError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(MediaError::Parse(
            "SoundCloud stream URL is empty or contains whitespace".to_owned(),
        ));
    }
    let url = Url::parse(trimmed)
        .map_err(|_| MediaError::Parse("invalid SoundCloud stream URL".to_owned()))?;
    if url.scheme() != "https" || url.host_str().is_none() {
        return Err(MediaError::Parse(
            "SoundCloud stream URL must use HTTPS with a host".to_owned(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(MediaError::Parse(
            "SoundCloud stream URL must not contain credentials".to_owned(),
        ));
    }
    Ok(url)
}

/// Parses an HLS media playlist, rejecting encrypted streams and unsupported features.
///
/// Relative segment/init URLs are resolved against `base_url`. Every resolved URL must be HTTPS.
pub fn parse_hls_playlist(manifest: &str, base_url: &str) -> Result<HlsPlaylist, MediaError> {
    let base = validate_https_url(base_url)?;
    let mut init = None;
    let mut segments = Vec::new();
    for raw_line in manifest.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXT-X-STREAM-INF") || line.starts_with("#EXT-X-I-FRAME-STREAM-INF") {
            return Err(MediaError::Upstream(
                "SoundCloud HLS master playlists are not supported".to_owned(),
            ));
        }
        if line.starts_with("#EXT-X-BYTERANGE") {
            return Err(MediaError::Upstream(
                "SoundCloud HLS byte-range playlists are not supported".to_owned(),
            ));
        }
        if line.starts_with("#EXT-X-SESSION-KEY") {
            return Err(MediaError::Upstream(
                "encrypted SoundCloud streams are not supported".to_owned(),
            ));
        }
        if let Some(attributes) = line.strip_prefix("#EXT-X-KEY:") {
            let method = attribute_value(attributes, "METHOD").unwrap_or_default();
            if !method.eq_ignore_ascii_case("NONE") {
                return Err(MediaError::Upstream(
                    "encrypted SoundCloud streams are not supported".to_owned(),
                ));
            }
            continue;
        }
        if let Some(attributes) = line.strip_prefix("#EXT-X-MAP:") {
            let uri = attribute_value(attributes, "URI")
                .ok_or_else(|| MediaError::Parse("SoundCloud HLS map has no URI".to_owned()))?;
            let resolved = resolve_https_reference(&base, &uri)?;
            init = Some(resolved);
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let resolved = resolve_https_reference(&base, line)?;
        segments.push(resolved);
    }
    if segments.is_empty() {
        return Err(MediaError::Parse(
            "SoundCloud HLS playlist contains no media segments".to_owned(),
        ));
    }
    Ok(HlsPlaylist { init, segments })
}

fn resolve_https_reference(base: &Url, reference: &str) -> Result<String, MediaError> {
    let joined = base
        .join(reference.trim())
        .map_err(|_| MediaError::Parse("invalid SoundCloud HLS segment URL".to_owned()))?;
    validate_https_url(joined.as_str())?;
    Ok(joined.to_string())
}

fn attribute_value(attributes: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let start = attributes.find(&needle)? + needle.len();
    let rest = &attributes[start..];
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        Some(quoted[..end].to_owned())
    } else {
        let end = rest.find(',').unwrap_or(rest.len());
        Some(rest[..end].trim().to_owned())
    }
}

fn audio_extension_for_stream(stream: &SoundCloudAnonStream) -> &'static str {
    let mime = stream.mime_type.to_ascii_lowercase();
    if mime.starts_with("audio/mp4") {
        "m4a"
    } else {
        "mp3"
    }
}

fn duration_sidecar(cache_dir: &Path, track_id: u64) -> PathBuf {
    cache_dir.join(format!("soundcloud-{track_id}.duration"))
}

fn cached_file(
    cache_dir: &Path,
    track_id: u64,
    max_bytes: u64,
) -> Result<Option<SoundCloudAnonDownload>, MediaError> {
    let metadata_duration_secs = fs::read_to_string(duration_sidecar(cache_dir, track_id))
        .ok()
        .and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
    let mut removed_invalid = false;
    for (extension, mime_type) in [("m4a", "audio/mp4"), ("mp3", "audio/mpeg")] {
        let path = cache_dir.join(format!("soundcloud-{track_id}.{extension}"));
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.len() == 0 || metadata.len() > max_bytes {
            continue;
        }
        let measured_duration_secs = measured_cached_duration(&path, metadata.len(), extension);
        if duration_is_preview_mismatch(measured_duration_secs, metadata_duration_secs) {
            remove_cached_file_artifacts(&path);
            removed_invalid = true;
            continue;
        }
        let summary = hash_file(&path)?;
        return Ok(Some(SoundCloudAnonDownload {
            path,
            mime_type: mime_type.to_owned(),
            summary,
            cached: true,
            duration_secs: measured_duration_secs.or(metadata_duration_secs),
        }));
    }
    if removed_invalid {
        let _ = fs::remove_file(duration_sidecar(cache_dir, track_id));
    }
    Ok(None)
}

fn append_path_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn read_sidecar_duration(path: &Path, file_size: u64) -> Option<f64> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > 4 * 1024 * 1024 {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    if value.get("file_size").and_then(serde_json::Value::as_u64) != Some(file_size) {
        return None;
    }
    value
        .get("duration_secs")
        .and_then(serde_json::Value::as_f64)
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
}

fn measured_cached_duration(path: &Path, file_size: u64, extension: &str) -> Option<f64> {
    let sidecar = [
        append_path_suffix(path, ".analysis.v1"),
        append_path_suffix(path, ".waveform.v3"),
    ]
    .iter()
    .filter_map(|sidecar| read_sidecar_duration(sidecar, file_size))
    .min_by(f64::total_cmp);
    let probe = if extension.eq_ignore_ascii_case("mp3") {
        probe_mp3_duration_secs(path)
    } else {
        None
    };
    match (sidecar, probe) {
        (Some(sidecar), Some(probe)) => Some(sidecar.min(probe)),
        (Some(sidecar), None) => Some(sidecar),
        (None, Some(probe)) => Some(probe),
        (None, None) => None,
    }
}

fn duration_is_preview_mismatch(measured: Option<f64>, expected: Option<f64>) -> bool {
    let Some(measured) = measured.filter(|seconds| seconds.is_finite() && *seconds > 0.0) else {
        return false;
    };
    let Some(expected) = expected.filter(|seconds| seconds.is_finite() && *seconds > 0.0) else {
        return false;
    };
    let tolerance = (expected * 0.2).max(10.0);
    expected - measured > tolerance
}

fn remove_cached_file_artifacts(path: &Path) {
    let _ = fs::remove_file(path);
    for suffix in [".analysis.v1", ".waveform.v3", ".waveform.v2", ".waveform"] {
        let sidecar = append_path_suffix(path, suffix);
        if sidecar.exists() {
            let _ = fs::remove_file(sidecar);
        }
    }
}

fn validate_downloaded_stream_duration(
    stream: &SoundCloudAnonStream,
    temp_path: &Path,
) -> Result<(), MediaError> {
    if audio_extension_for_stream(stream) != "mp3" {
        return Ok(());
    }
    let Some(expected) = stream.duration_secs.map(|seconds| seconds as f64) else {
        return Ok(());
    };
    let actual = probe_mp3_duration_secs(temp_path);
    if duration_is_preview_mismatch(actual, Some(expected)) {
        return Err(preview_only_error());
    }
    Ok(())
}

const MPEG1_LAYER1_BITRATES: [u32; 15] = [
    0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
];
const MPEG1_LAYER2_BITRATES: [u32; 15] = [
    0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
];
const MPEG1_LAYER3_BITRATES: [u32; 15] = [
    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];
const MPEG2_LAYER1_BITRATES: [u32; 15] = [
    0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
];
const MPEG2_LAYER23_BITRATES: [u32; 15] =
    [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
const MP3_SAMPLE_RATES: [u32; 3] = [44_100, 48_000, 32_000];

fn parse_mp3_frame_header(header: [u8; 4]) -> Option<(usize, f64)> {
    if header[0] != 0xFF || (header[1] & 0xE0) != 0xE0 {
        return None;
    }
    let version_bits = (header[1] >> 3) & 0b11;
    let layer_bits = (header[1] >> 1) & 0b11;
    let bitrate_index = usize::from((header[2] >> 4) & 0b1111);
    let sample_rate_index = usize::from((header[2] >> 2) & 0b11);
    let padding = usize::from((header[2] >> 1) & 0b1);
    if bitrate_index == 0 || bitrate_index >= 15 || sample_rate_index >= 3 {
        return None;
    }
    let (mpeg1, sample_rate_divisor) = match version_bits {
        0 => (false, 4_u32),
        2 => (false, 2_u32),
        3 => (true, 1_u32),
        _ => return None,
    };
    let layer = match layer_bits {
        1 => 3_u8,
        2 => 2_u8,
        3 => 1_u8,
        _ => return None,
    };
    let bitrate = match (mpeg1, layer) {
        (true, 1) => MPEG1_LAYER1_BITRATES[bitrate_index],
        (true, 2) => MPEG1_LAYER2_BITRATES[bitrate_index],
        (true, 3) => MPEG1_LAYER3_BITRATES[bitrate_index],
        (false, 1) => MPEG2_LAYER1_BITRATES[bitrate_index],
        (false, _) => MPEG2_LAYER23_BITRATES[bitrate_index],
        _ => return None,
    };
    if bitrate == 0 {
        return None;
    }
    let sample_rate = MP3_SAMPLE_RATES[sample_rate_index] / sample_rate_divisor;
    if sample_rate == 0 {
        return None;
    }
    let bitrate_bps = u64::from(bitrate) * 1_000;
    let frame_len = match layer {
        1 => ((12 * bitrate_bps / u64::from(sample_rate)) as usize + padding) * 4,
        2 => (144 * bitrate_bps / u64::from(sample_rate)) as usize + padding,
        _ => {
            let coefficient = if mpeg1 { 144 } else { 72 };
            (coefficient * bitrate_bps / u64::from(sample_rate)) as usize + padding
        }
    };
    if frame_len < 4 {
        return None;
    }
    let samples_per_frame = match layer {
        1 => 384.0,
        2 => 1_152.0,
        _ if mpeg1 => 1_152.0,
        _ => 576.0,
    };
    let frame_duration = samples_per_frame / f64::from(sample_rate);
    Some((frame_len, frame_duration))
}

/// Probes the real decoded duration of an MP3 by scanning its MPEG audio frames.
///
/// Unlike container/Xing/Info headers (which can still describe the full track after a file was
/// truncated to a preview), summing audible frame headers yields the duration actually present
/// in the file.
fn probe_mp3_duration_secs(path: &Path) -> Option<f64> {
    let file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let mut reader = BufReader::new(file);
    let mut offset = 0_u64;
    let mut frames = 0_u64;
    let mut duration_secs = 0.0_f64;
    let mut leading_scan_bytes = 0_u64;
    let mut header = [0_u8; 4];
    loop {
        let remaining = file_len.saturating_sub(offset);
        if remaining < 4 {
            break;
        }
        if reader.read_exact(&mut header).is_err() {
            break;
        }
        if let Some((frame_len, frame_duration)) = parse_mp3_frame_header(header) {
            if frame_len as u64 > remaining {
                if frames > 0 {
                    break;
                }
                return None;
            }
            frames += 1;
            duration_secs += frame_duration;
            let skip = frame_len as u64 - 4;
            if skip > 0 && (skip > i64::MAX as u64 || reader.seek_relative(skip as i64).is_err()) {
                return None;
            }
            offset += frame_len as u64;
            continue;
        }
        if header.starts_with(b"ID3") {
            if remaining < 10 {
                return None;
            }
            let mut rest = [0_u8; 6];
            reader.read_exact(&mut rest).ok()?;
            if rest[2..].iter().any(|byte| byte & 0x80 != 0) {
                return None;
            }
            let size = (u64::from(rest[2]) << 21)
                | (u64::from(rest[3]) << 14)
                | (u64::from(rest[4]) << 7)
                | u64::from(rest[5]);
            let footer = if rest[1] & 0x10 != 0 { 10 } else { 0 };
            let tag_body = size + footer;
            if tag_body > remaining.saturating_sub(10)
                || tag_body > i64::MAX as u64
                || reader.seek_relative(tag_body as i64).is_err()
            {
                return None;
            }
            offset += 10 + tag_body;
            continue;
        }
        if frames > 0 {
            if header.starts_with(b"TAG") || header == *b"APET" {
                break;
            }
            return None;
        }
        leading_scan_bytes += 1;
        if leading_scan_bytes > 64 * 1024 || reader.seek_relative(-3).is_err() {
            return None;
        }
        offset += 1;
    }
    if frames < 2 || !duration_secs.is_finite() || duration_secs <= 0.0 {
        return None;
    }
    Some(duration_secs)
}

fn hash_file(path: &Path) -> Result<DownloadSummary, MediaError> {
    let mut file = File::open(path).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; COPY_BUFFER_BYTES];
    let mut total: u64 = 0;
    loop {
        let read = file.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        hasher.update(&buffer[..read]);
    }
    Ok(DownloadSummary {
        bytes: total,
        sha256: hex::encode(hasher.finalize()),
    })
}

fn fetch_manifest_and_parse(url: &str) -> Result<HlsPlaylist, MediaError> {
    fetch_manifest_and_parse_with_agent(url, shared_http_agent(HttpProfile::Manifest))
}

fn fetch_manifest_and_parse_with_agent(
    url: &str,
    agent: &ureq::Agent,
) -> Result<HlsPlaylist, MediaError> {
    validate_https_url(url)?;
    let mut response = agent
        .get(url)
        .header("User-Agent", BROWSER_USER_AGENT)
        .call()
        .map_err(|error| {
            MediaError::Transport(format!(
                "SoundCloud playlist download failed: {}",
                bounded_error(&error.to_string())
            ))
        })?;
    let status = response.status().as_u16();
    if !crate::http::status_is_success(status) {
        return Err(MediaError::Transport(format!(
            "SoundCloud playlist download failed: http status: {status}"
        )));
    }
    let mut text = String::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|error| {
            MediaError::Transport(format!("SoundCloud playlist read failed: {error}"))
        })?;
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(MediaError::Upstream(
            "SoundCloud playlist exceeds the maximum size".to_owned(),
        ));
    }
    parse_hls_playlist(&text, url)
}

fn download_hls_to_writer<F>(
    playlist: &HlsPlaylist,
    writer: &mut GrowingFileWriter,
    max_bytes: u64,
    on_progress: &mut F,
) -> Result<DownloadSummary, MediaError>
where
    F: FnMut(DownloadProgress) -> bool,
{
    download_hls_to_writer_with_agent(
        playlist,
        writer,
        max_bytes,
        on_progress,
        shared_http_agent(HttpProfile::Download),
    )
}

fn download_hls_to_writer_with_agent<F>(
    playlist: &HlsPlaylist,
    writer: &mut GrowingFileWriter,
    max_bytes: u64,
    on_progress: &mut F,
    agent: &ureq::Agent,
) -> Result<DownloadSummary, MediaError>
where
    F: FnMut(DownloadProgress) -> bool,
{
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let segments_total = playlist.segments.len();
    if !on_progress(DownloadProgress {
        bytes: 0,
        segments_completed: 0,
        segments_total,
    }) {
        return Err(MediaError::Cancelled);
    }
    if let Some(init) = playlist.init.as_deref() {
        let mut progress = |bytes: u64| {
            on_progress(DownloadProgress {
                bytes,
                segments_completed: 0,
                segments_total,
            })
        };
        stream_https_to_file(
            agent,
            init,
            writer,
            &mut hasher,
            &mut total,
            max_bytes,
            &mut progress,
        )?;
    }
    for (index, segment) in playlist.segments.iter().enumerate() {
        let mut progress = |bytes: u64| {
            on_progress(DownloadProgress {
                bytes,
                segments_completed: index,
                segments_total,
            })
        };
        stream_https_to_file(
            agent,
            segment,
            writer,
            &mut hasher,
            &mut total,
            max_bytes,
            &mut progress,
        )?;
        if !on_progress(DownloadProgress {
            bytes: total,
            segments_completed: index + 1,
            segments_total,
        }) {
            return Err(MediaError::Cancelled);
        }
    }
    if total == 0 {
        return Err(MediaError::Upstream(
            "SoundCloud download returned empty audio".to_owned(),
        ));
    }
    writer.flush().map_err(io_error)?;
    Ok(DownloadSummary {
        bytes: total,
        sha256: hex::encode(hasher.finalize()),
    })
}

fn download_progressive_to_writer<F>(
    url: &str,
    writer: &mut GrowingFileWriter,
    max_bytes: u64,
    on_progress: &mut F,
) -> Result<DownloadSummary, MediaError>
where
    F: FnMut(DownloadProgress) -> bool,
{
    download_progressive_to_writer_with_agent(
        url,
        writer,
        max_bytes,
        on_progress,
        shared_http_agent(HttpProfile::Download),
    )
}

fn download_progressive_to_writer_with_agent<F>(
    url: &str,
    writer: &mut GrowingFileWriter,
    max_bytes: u64,
    on_progress: &mut F,
    agent: &ureq::Agent,
) -> Result<DownloadSummary, MediaError>
where
    F: FnMut(DownloadProgress) -> bool,
{
    validate_https_url(url)?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut progress = |bytes: u64| {
        on_progress(DownloadProgress {
            bytes,
            segments_completed: 0,
            segments_total: 0,
        })
    };
    stream_https_to_file(
        agent,
        url,
        writer,
        &mut hasher,
        &mut total,
        max_bytes,
        &mut progress,
    )?;
    if total == 0 {
        return Err(MediaError::Upstream(
            "SoundCloud download returned empty audio".to_owned(),
        ));
    }
    writer.flush().map_err(io_error)?;
    Ok(DownloadSummary {
        bytes: total,
        sha256: hex::encode(hasher.finalize()),
    })
}

fn stream_https_to_file<W: Write>(
    agent: &ureq::Agent,
    url: &str,
    writer: &mut W,
    hasher: &mut Sha256,
    total: &mut u64,
    max_bytes: u64,
    on_progress: &mut dyn FnMut(u64) -> bool,
) -> Result<(), MediaError> {
    validate_https_url(url)?;
    let mut response = agent
        .get(url)
        .header("User-Agent", BROWSER_USER_AGENT)
        .call()
        .map_err(|error| {
            MediaError::Transport(format!(
                "SoundCloud media download failed: {}",
                bounded_error(&error.to_string())
            ))
        })?;
    let status = response.status().as_u16();
    if !crate::http::status_is_success(status) {
        return Err(MediaError::Transport(format!(
            "SoundCloud media download failed: http status: {status}"
        )));
    }
    let mut reader = response.body_mut().as_reader();
    copy_bounded(&mut reader, writer, hasher, total, max_bytes, on_progress)
}

fn copy_bounded<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    hasher: &mut Sha256,
    total: &mut u64,
    max_bytes: u64,
    on_progress: &mut dyn FnMut(u64) -> bool,
) -> Result<(), MediaError> {
    let mut buffer = [0_u8; COPY_BUFFER_BYTES];
    loop {
        if !on_progress(*total) {
            return Err(MediaError::Cancelled);
        }
        let read = reader.read(&mut buffer).map_err(|error| {
            MediaError::Transport(format!("SoundCloud media read failed: {error}"))
        })?;
        if read == 0 {
            break;
        }
        *total = total.saturating_add(read as u64);
        if *total > max_bytes {
            return Err(MediaError::Upstream(format!(
                "download exceeds the maximum size of {max_bytes} bytes"
            )));
        }
        hasher.update(&buffer[..read]);
        writer.write_all(&buffer[..read]).map_err(io_error)?;
    }
    Ok(())
}

fn bounded_error(message: &str) -> String {
    let sanitized: String = message
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let trimmed = sanitized.trim();
    if trimmed.chars().count() <= MAX_ERROR_CHARS {
        return trimmed.to_owned();
    }
    let mut bounded: String = trimmed.chars().take(MAX_ERROR_CHARS - 3).collect();
    bounded.push_str("...");
    bounded
}

fn io_error(error: std::io::Error) -> MediaError {
    MediaError::Transport(format!("SoundCloud download I/O error: {error}"))
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use rsoundcloud::models::track::{BaseTrack, Media, TranscodingFormat};
    use rsoundcloud::models::user::BasicUser;

    use super::*;

    fn transcoding_with_snipped(
        protocol: &str,
        mime: &str,
        quality: &str,
        url: &str,
        snipped: bool,
    ) -> Transcoding {
        Transcoding {
            url: url.to_owned(),
            preset: "test".to_owned(),
            duration: 1_000,
            snipped,
            format: TranscodingFormat {
                protocol: protocol.to_owned(),
                mime_type: mime.to_owned(),
            },
            quality: quality.to_owned(),
            is_legacy_transcoding: false,
        }
    }

    fn transcoding(protocol: &str, mime: &str, quality: &str, url: &str) -> Transcoding {
        transcoding_with_snipped(protocol, mime, quality, url, false)
    }

    fn transcoding_snipped(protocol: &str, mime: &str, quality: &str, url: &str) -> Transcoding {
        transcoding_with_snipped(protocol, mime, quality, url, true)
    }

    fn track(id: u64, title: &str, author: &str, streamable: bool) -> Track {
        let now = Utc.timestamp_opt(0, 0).single().expect("epoch");
        Track {
            user: BasicUser {
                avatar_url: String::new(),
                first_name: String::new(),
                followers_count: 0,
                full_name: String::new(),
                id: 1,
                kind: "user".to_owned(),
                last_modified: now,
                last_name: String::new(),
                permalink: "artist".to_owned(),
                permalink_url: "https://soundcloud.com/artist".to_owned(),
                uri: String::new(),
                urn: String::new(),
                username: author.to_owned(),
                verified: false,
                city: None,
                country_code: None,
                badges: rsoundcloud::models::user::Badges {
                    pro: false,
                    pro_unlimited: false,
                    verified: false,
                },
                station_urn: None,
                station_permalink: None,
            },
            track: BaseTrack {
                artwork_url: None,
                created_at: now,
                description: None,
                duration: 120_000,
                embeddable_by: "all".to_owned(),
                genre: None,
                id,
                kind: "track".to_owned(),
                label_name: None,
                last_modified: now,
                license: None,
                likes_count: None,
                permalink: "track".to_owned(),
                permalink_url: format!("https://soundcloud.com/artist/{id}"),
                public: true,
                purchase_title: None,
                purchase_url: None,
                release_date: None,
                reposts_count: None,
                secret_token: None,
                sharing: "public".to_owned(),
                tag_list: String::new(),
                title: title.to_owned(),
                uri: format!("https://api.soundcloud.com/tracks/{id}"),
                user_id: 1,
                display_date: String::new(),
                caption: None,
                commentable: false,
                comment_count: None,
                downloadable: false,
                download_count: None,
                full_duration: 180_500,
                has_downloads_left: false,
                playback_count: None,
                state: "finished".to_owned(),
                streamable,
                urn: format!("soundcloud:tracks:{id}"),
                visuals: None,
                waveform_url: String::new(),
                media: Media {
                    transcodings: vec![transcoding(
                        "hls",
                        "audio/mp4; codecs=\"mp4a.40.2\"",
                        "sq",
                        "https://api-v2.soundcloud.com/media/x/hls",
                    )],
                },
                station_urn: None,
                station_permalink: None,
                track_authorization: "token".to_owned(),
                monetization_model: "NOT_APPLICABLE".to_owned(),
                policy: "ALLOW".to_owned(),
                publisher_metadata: None,
            },
        }
    }

    #[test]
    fn parses_numeric_and_urn_source_ids() {
        assert_eq!(parse_source_id("123456").unwrap(), 123_456);
        assert_eq!(
            parse_source_id(" soundcloud:tracks:987654321 ").unwrap(),
            987_654_321
        );
        for bad in [
            "",
            "0",
            "-1",
            "abc",
            "12x",
            "soundcloud:tracks:",
            &"9".repeat(21),
        ] {
            assert!(matches!(
                parse_source_id(bad),
                Err(MediaError::InvalidSourceId(_))
            ));
        }
    }

    #[test]
    fn maps_track_to_search_result_and_skips_unplayable() {
        let mapped = track_to_search_result(&track(42, "  My Track  ", "Artist", true)).unwrap();
        assert_eq!(mapped.provider, "soundcloud");
        assert_eq!(mapped.source_id, "42");
        assert_eq!(mapped.title, "My Track");
        assert_eq!(mapped.author.as_deref(), Some("Artist"));
        assert_eq!(mapped.artist.as_deref(), Some("Artist"));
        let hint = mapped.quality_hint.as_ref().expect("quality hint");
        assert_eq!(hint.codec.as_deref(), Some("aac"));
        assert_eq!(hint.container.as_deref(), Some("m4a"));
        assert_eq!(hint.protocol.as_deref(), Some("hls"));
        assert_eq!(mapped.duration_secs, Some(180));
        assert_eq!(
            mapped.url.as_deref(),
            Some("https://soundcloud.com/artist/42")
        );
        assert!(mapped.thumbnail_url.is_none());
        assert_eq!(
            soundcloud_thumbnail_url(Some("https://i1.sndcdn.com/artworks-abc-large.jpg")),
            Some("https://i1.sndcdn.com/artworks-abc-t500x500.jpg".to_owned())
        );
        assert!(soundcloud_thumbnail_url(Some("http://i1.sndcdn.com/a.jpg")).is_none());
        assert_eq!(parse_search_offset(None).unwrap(), 0);
        assert_eq!(parse_search_offset(Some(" 24 ")).unwrap(), 24);
        assert!(parse_search_offset(Some("abc")).is_err());
        assert!(parse_search_offset(Some("-1")).is_err());

        assert!(track_to_search_result(&track(42, "x", "Artist", false)).is_none());
        assert!(track_to_search_result(&track(0, "x", "Artist", true)).is_none());
        assert!(track_to_search_result(&track(42, "   ", "Artist", true)).is_none());
        let mut encrypted = track(42, "x", "Artist", true);
        encrypted.track.media.transcodings[0].format.protocol = "cbc-encrypted-hls".to_owned();
        assert!(track_to_search_result(&encrypted).is_none());
        let mut preview = track(42, "x", "Artist", true);
        preview.track.media.transcodings = vec![transcoding_snipped(
            "progressive",
            "audio/mpeg",
            "sq",
            "https://api-v2.soundcloud.com/p",
        )];
        assert!(track_to_search_result(&preview).is_none());
    }

    #[test]
    fn resolves_soundcloud_track_model_to_url_track_metadata() {
        let mut source = track(42, "  Resolved Title  ", "Artist Name", true);
        source.track.artwork_url = Some("https://i1.sndcdn.com/artworks-abc-large.jpg".to_owned());
        source.track.media.transcodings = vec![transcoding(
            "hls",
            "audio/mp4; codecs=\"mp4a.40.2\"",
            "hq",
            "https://api-v2.soundcloud.com/media/x/hls",
        )];
        let resolved = resolved_track_from_soundcloud(&source);
        assert_eq!(resolved.provider, "soundcloud");
        assert_eq!(resolved.source_id, "42");
        assert_eq!(resolved.title, "Resolved Title");
        assert_eq!(resolved.artist.as_deref(), Some("Artist Name"));
        assert_eq!(resolved.duration_secs, Some(180));
        assert_eq!(
            resolved.thumbnail_url.as_deref(),
            Some("https://i1.sndcdn.com/artworks-abc-t500x500.jpg")
        );
        let quality = resolved.quality.expect("quality");
        assert_eq!(quality.codec.as_deref(), Some("aac"));
        assert_eq!(quality.protocol.as_deref(), Some("hls"));
        assert_eq!(quality.sample_rate_hz, None);
        assert_eq!(quality.bit_depth, None);
        assert_eq!(quality.channels, None);
    }

    #[test]
    fn resolves_soundcloud_permalinks_and_bounded_short_redirects() {
        assert_eq!(
            resolve_soundcloud_permalink_url(
                "https://soundcloud.com/artist/track?utm_source=x#frag"
            )
            .expect("permalink"),
            "https://soundcloud.com/artist/track"
        );
        assert!(
            resolve_soundcloud_permalink_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
                .is_err()
        );
        assert!(resolve_soundcloud_permalink_url("https://evil.example/a/b").is_err());

        let direct = follow_soundcloud_short_link("https://on.soundcloud.com/abc", |url| {
            assert_eq!(url, "https://on.soundcloud.com/abc");
            Ok(Some("https://soundcloud.com/artist/track".to_owned()))
        })
        .expect("direct redirect");
        assert_eq!(direct, "https://soundcloud.com/artist/track");

        let chained = follow_soundcloud_short_link("https://on.soundcloud.com/one", |url| {
            if url.ends_with("/one") {
                Ok(Some("/two".to_owned()))
            } else {
                assert_eq!(url, "https://on.soundcloud.com/two");
                Ok(Some("https://m.soundcloud.com/artist/track".to_owned()))
            }
        })
        .expect("chained redirect");
        assert_eq!(chained, "https://soundcloud.com/artist/track");

        let evil = follow_soundcloud_short_link("https://on.soundcloud.com/abc", |_| {
            Ok(Some("https://evil.example/artist/track".to_owned()))
        });
        assert!(evil.is_err());

        let outside = follow_soundcloud_short_link("https://on.soundcloud.com/abc", |_| {
            Ok(Some(
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_owned(),
            ))
        });
        assert!(outside.is_err());

        let looped = follow_soundcloud_short_link("https://on.soundcloud.com/abc", |_| {
            Ok(Some("https://on.soundcloud.com/abc".to_owned()))
        });
        assert!(looped.is_err());

        let missing_location =
            follow_soundcloud_short_link("https://on.soundcloud.com/abc", |_| Ok(None));
        assert!(missing_location.is_err());
    }

    #[test]
    fn transcoding_quality_maps_presets_codecs_bitrates_and_protocols() {
        let mut aac = transcoding(
            "hls",
            "audio/mp4; codecs=\"mp4a.40.2\"",
            "hq",
            "https://api-v2.soundcloud.com/secret/signed?token=abc",
        );
        aac.preset = "hls_aac_160".to_owned();
        let quality = transcoding_quality(&aac);
        assert_eq!(quality.tier, crate::discovery::QualityTier::High);
        assert_eq!(quality.codec.as_deref(), Some("aac"));
        assert_eq!(quality.container.as_deref(), Some("m4a"));
        assert_eq!(quality.bitrate_kbps, Some(160));
        assert_eq!(quality.protocol.as_deref(), Some("hls"));
        let serialized = serde_json::to_string(&quality).expect("quality json");
        assert!(!serialized.contains("https://"));
        assert!(!serialized.contains("token"));

        let mut mp3 = transcoding(
            "hls",
            "audio/mpeg",
            "sq",
            "https://api-v2.soundcloud.com/secret/signed",
        );
        mp3.preset = "hls_mp3_128".to_owned();
        let quality = transcoding_quality(&mp3);
        assert_eq!(quality.tier, crate::discovery::QualityTier::Medium);
        assert_eq!(quality.codec.as_deref(), Some("mp3"));
        assert_eq!(quality.bitrate_kbps, Some(128));

        let progressive = transcoding(
            "progressive",
            "audio/mpeg",
            "lq",
            "https://api-v2.soundcloud.com/progressive",
        );
        let quality = transcoding_quality(&progressive);
        assert_eq!(quality.tier, crate::discovery::QualityTier::Low);
        assert_eq!(quality.protocol.as_deref(), Some("progressive"));
    }

    #[test]
    fn orders_transcodings_by_quality_then_format_and_skips_encrypted() {
        let candidates = [
            transcoding(
                "hls",
                "audio/mp4; codecs=\"mp4a.40.2\"",
                "lq",
                "https://api-v2.soundcloud.com/a",
            ),
            transcoding("hls", "audio/mpeg", "sq", "https://api-v2.soundcloud.com/b"),
            transcoding(
                "progressive",
                "audio/mpeg",
                "sq",
                "https://api-v2.soundcloud.com/c",
            ),
            transcoding(
                "hls",
                "audio/mp4; codecs=\"mp4a.40.2\"",
                "hq",
                "https://api-v2.soundcloud.com/d",
            ),
            transcoding(
                "ctr-encrypted-hls",
                "audio/mp4",
                "hq",
                "https://api-v2.soundcloud.com/e",
            ),
            transcoding_snipped(
                "progressive",
                "audio/mpeg",
                "hq",
                "https://api-v2.soundcloud.com/preview",
            ),
        ];
        let ordered: Vec<&str> = ordered_transcodings(&candidates)
            .into_iter()
            .map(|item| item.url.as_str())
            .collect();
        assert_eq!(
            ordered,
            vec![
                "https://api-v2.soundcloud.com/d",
                "https://api-v2.soundcloud.com/b",
                "https://api-v2.soundcloud.com/c",
                "https://api-v2.soundcloud.com/a",
            ]
        );
    }

    #[test]
    fn recognizes_protocols_and_rejects_encrypted_or_unsupported() {
        assert_eq!(
            transcoding_kind(&transcoding("hls", "audio/mp4", "sq", "https://x/a")),
            Some(TranscodingKind::Hls)
        );
        assert_eq!(
            transcoding_kind(&transcoding(
                "progressive",
                "audio/mpeg",
                "sq",
                "https://x/a"
            )),
            Some(TranscodingKind::Progressive)
        );
        assert!(
            transcoding_kind(&transcoding(
                "cbc-encrypted-hls",
                "audio/mp4",
                "sq",
                "https://x/a"
            ))
            .is_none()
        );
        assert!(transcoding_kind(&transcoding("hls", "video/mp4", "sq", "https://x/a")).is_none());
        assert!(transcoding_kind(&transcoding("hls", "audio/mp4", "sq", "  ")).is_none());
        assert!(
            transcoding_kind(&transcoding_snipped(
                "progressive",
                "audio/mpeg",
                "sq",
                "https://x/a"
            ))
            .is_none()
        );
        assert!(
            ordered_transcodings(&[transcoding_snipped(
                "progressive",
                "audio/mpeg",
                "sq",
                "https://x/a"
            )])
            .is_empty()
        );
        let error = no_full_stream_error(&[transcoding_snipped(
            "progressive",
            "audio/mpeg",
            "sq",
            "https://x/a",
        )]);
        match error {
            MediaError::Upstream(message) => {
                assert!(message.contains("preview"), "{message}");
                assert!(message.contains("full track"), "{message}");
            }
            other => panic!("expected upstream preview error, got {other:?}"),
        }
        assert!(matches!(
            no_full_stream_error(&[]),
            MediaError::Upstream(message) if message.contains("no unencrypted stream")
        ));
    }

    #[test]
    fn resolves_only_internal_transcoding_paths_and_https_stream_urls() {
        assert_eq!(
            relative_transcoding_path("https://api-v2.soundcloud.com/media/abc/hls").unwrap(),
            "/media/abc/hls"
        );
        assert_eq!(
            relative_transcoding_path("/media/abc/hls").unwrap(),
            "/media/abc/hls"
        );
        assert!(relative_transcoding_path("https://evil.example/hls").is_err());
        assert!(relative_transcoding_path("//evil.example/hls").is_err());

        assert_eq!(
            extract_stream_url("{\"url\":\"https://playback.example/playlist.m3u8\"}").unwrap(),
            "https://playback.example/playlist.m3u8"
        );
        assert!(extract_stream_url("{\"url\":\"http://playback.example/a\"}").is_err());
        assert!(extract_stream_url("{\"url\":\"https://user:pass@playback.example/a\"}").is_err());
        assert!(extract_stream_url("{\"url\":\"https://playback.example/a\\nb\"}").is_err());
        assert!(extract_stream_url("{}").is_err());
        assert!(extract_stream_url("not json").is_err());
    }

    #[test]
    fn parses_fmp4_hls_playlist_with_init_and_relative_urls() {
        let manifest = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:10.0,\nseg0.m4s\n#EXTINF:10.0,\nhttps://cdn.example/seg1.m4s\n#EXT-X-ENDLIST\n";
        let playlist =
            parse_hls_playlist(manifest, "https://cdn.example/path/playlist.m3u8").unwrap();
        assert_eq!(
            playlist.init.as_deref(),
            Some("https://cdn.example/path/init.mp4")
        );
        assert_eq!(
            playlist.segments,
            vec![
                "https://cdn.example/path/seg0.m4s",
                "https://cdn.example/seg1.m4s"
            ]
        );
    }

    #[test]
    fn parses_mp3_hls_playlist_without_init() {
        let manifest = "#EXTM3U\n#EXT-X-VERSION:6\n#EXTINF:1.9,\nhttps://cdn.example/a.mp3\n#EXTINF:2.9,\nhttps://cdn.example/b.mp3\n";
        let playlist = parse_hls_playlist(manifest, "https://cdn.example/playlist.m3u8").unwrap();
        assert!(playlist.init.is_none());
        assert_eq!(playlist.segments.len(), 2);
    }

    #[test]
    fn hls_parser_rejects_encryption_master_playlists_byteranges_and_insecure_urls() {
        let base = "https://cdn.example/playlist.m3u8";
        for manifest in [
            "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key\"\nhttps://cdn.example/a.m4s\n",
            "#EXTM3U\n#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES\nhttps://cdn.example/a.m4s\n",
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=128000\nhttps://cdn.example/v.m3u8\n",
            "#EXTM3U\n#EXT-X-BYTERANGE:100@0\nhttps://cdn.example/a.m4s\n",
            "#EXTM3U\nhttp://cdn.example/a.m4s\n",
            "#EXTM3U\n#EXT-X-ENDLIST\n",
        ] {
            assert!(
                parse_hls_playlist(manifest, base).is_err(),
                "manifest should be rejected: {manifest}"
            );
        }
        let method_none = parse_hls_playlist(
            "#EXTM3U\n#EXT-X-KEY:METHOD=NONE\nhttps://cdn.example/a.mp3\n",
            base,
        )
        .unwrap();
        assert_eq!(method_none.segments.len(), 1);
    }

    #[test]
    fn copy_bounded_enforces_cap_and_writes_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("out.part");

        let mut file = File::create(&path).expect("create");
        let mut hasher = Sha256::new();
        let mut total = 0;
        let mut body = std::io::Cursor::new(b"0123456789".to_vec());
        copy_bounded(
            &mut body,
            &mut file,
            &mut hasher,
            &mut total,
            100,
            &mut |_| true,
        )
        .expect("copy");
        assert_eq!(total, 10);
        assert_eq!(
            hex::encode(hasher.finalize()),
            "84d89877f0d4041efb6bf91a16f0248f2fd573e6af05c19f96bedb9f882f7882"
        );

        let mut file = File::create(&path).expect("create");
        let mut hasher = Sha256::new();
        let mut total = 0;
        let mut body = std::io::Cursor::new(b"0123456789".to_vec());
        let error = copy_bounded(
            &mut body,
            &mut file,
            &mut hasher,
            &mut total,
            4,
            &mut |_| true,
        )
        .unwrap_err();
        assert!(matches!(error, MediaError::Upstream(_)));
        assert!(total > 4);

        // Returning false from the progress callback cancels the copy.
        let mut file = File::create(&path).expect("create");
        let mut hasher = Sha256::new();
        let mut total = 0;
        let mut body = std::io::Cursor::new(b"0123456789".to_vec());
        let error = copy_bounded(
            &mut body,
            &mut file,
            &mut hasher,
            &mut total,
            100,
            &mut |_| false,
        )
        .unwrap_err();
        assert!(matches!(error, MediaError::Cancelled));
        assert_eq!(total, 0);
    }

    #[test]
    fn cached_file_reads_duration_sidecar_and_ignores_invalid_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(cached_file(dir.path(), 42, 1_000).unwrap().is_none());

        let audio_path = dir.path().join("soundcloud-42.m4a");
        fs::write(&audio_path, b"audio-bytes").expect("write audio");
        fs::write(duration_sidecar(dir.path(), 42), " 123.5 \n").expect("write sidecar");
        let cached = cached_file(dir.path(), 42, 1_000)
            .expect("cached lookup")
            .expect("cached download");
        assert!(cached.cached);
        assert_eq!(cached.path, audio_path);
        assert_eq!(cached.mime_type, "audio/mp4");
        assert_eq!(cached.summary.bytes, 11);
        assert_eq!(cached.duration_secs, Some(123.5));

        // Oversized cached files are ignored.
        assert!(cached_file(dir.path(), 42, 5).unwrap().is_none());

        // Invalid sidecar values are ignored without failing the lookup.
        fs::write(duration_sidecar(dir.path(), 42), "not-a-number").expect("write sidecar");
        let cached = cached_file(dir.path(), 42, 1_000)
            .expect("cached lookup")
            .expect("cached download");
        assert_eq!(cached.duration_secs, None);
    }

    fn synthetic_mp3_frames(frames: usize) -> Vec<u8> {
        // MPEG1 Layer III, 128 kbps, 44.1 kHz, no padding: 417-byte frames (~26.12 ms each).
        let mut bytes = Vec::with_capacity(frames * 417);
        for _ in 0..frames {
            let mut frame = vec![0_u8; 417];
            frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            bytes.extend_from_slice(&frame);
        }
        bytes
    }

    #[test]
    fn probe_mp3_duration_counts_real_frames_instead_of_xing_header() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("preview.mp3");
        fs::write(&path, synthetic_mp3_frames(100)).expect("write mp3");

        let duration = probe_mp3_duration_secs(&path).expect("probe duration");
        let expected = 100.0 * 1_152.0 / 44_100.0;
        assert!(
            (duration - expected).abs() < 0.01,
            "expected ~{expected}s, got {duration}s"
        );

        let junk = dir.path().join("junk.mp3");
        fs::write(&junk, b"not an mp3 file at all").expect("write junk");
        assert!(probe_mp3_duration_secs(&junk).is_none());
    }

    #[test]
    fn cached_file_rejects_and_removes_preview_files_shorter_than_metadata() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio_path = dir.path().join("soundcloud-42.mp3");
        // Synthetic frames are ~2.6s; full-track metadata claims 172s like a SoundCloud preview.
        fs::write(&audio_path, synthetic_mp3_frames(100)).expect("write audio");
        fs::write(duration_sidecar(dir.path(), 42), "172").expect("write duration sidecar");
        let file_size = fs::metadata(&audio_path).expect("metadata").len();
        let analysis_sidecar = append_path_suffix(&audio_path, ".analysis.v1");
        fs::write(
            &analysis_sidecar,
            serde_json::json!({"version": 2, "file_size": file_size, "duration_secs": 29.7})
                .to_string(),
        )
        .expect("write analysis sidecar");
        let waveform_sidecar = append_path_suffix(&audio_path, ".waveform.v3");
        fs::write(
            &waveform_sidecar,
            serde_json::json!({"version": 4, "file_size": file_size, "duration_secs": 29.7})
                .to_string(),
        )
        .expect("write waveform sidecar");

        assert!(
            cached_file(dir.path(), 42, 1_000_000)
                .expect("cached lookup")
                .is_none(),
            "preview cache must not be treated as a complete track"
        );
        assert!(!audio_path.exists(), "preview audio should be healed away");
        assert!(!analysis_sidecar.exists());
        assert!(!waveform_sidecar.exists());
        assert!(!duration_sidecar(dir.path(), 42).exists());
    }

    #[test]
    fn cached_file_rejects_preview_mp3_from_frame_probe_without_sidecars() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio_path = dir.path().join("soundcloud-44.mp3");
        fs::write(&audio_path, synthetic_mp3_frames(100)).expect("write audio");
        fs::write(duration_sidecar(dir.path(), 44), "172").expect("write duration sidecar");

        assert!(
            cached_file(dir.path(), 44, 1_000_000)
                .expect("cached lookup")
                .is_none()
        );
        assert!(!audio_path.exists());
        assert!(!duration_sidecar(dir.path(), 44).exists());
    }

    #[test]
    fn cached_file_keeps_valid_entries_with_matching_measurements() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio_path = dir.path().join("soundcloud-43.mp3");
        fs::write(&audio_path, synthetic_mp3_frames(100)).expect("write audio");
        let actual = probe_mp3_duration_secs(&audio_path).expect("probe");
        fs::write(
            duration_sidecar(dir.path(), 43),
            format!("{}", actual + 1.0),
        )
        .expect("write sidecar");

        let cached = cached_file(dir.path(), 43, 1_000_000)
            .expect("cached lookup")
            .expect("cached download");
        assert!(cached.cached);
        assert_eq!(cached.duration_secs, Some(actual));
        assert!(audio_path.exists());
    }

    #[test]
    fn downloaded_truncated_mp3_is_rejected_before_caching() {
        let dir = tempfile::tempdir().expect("tempdir");
        let temp_path = dir.path().join(".soundcloud-42.part");
        fs::write(&temp_path, synthetic_mp3_frames(100)).expect("write temp audio");
        let stream = SoundCloudAnonStream {
            source_id: "42".to_owned(),
            url: "https://cdn.example/a".to_owned(),
            protocol: "progressive".to_owned(),
            mime_type: "audio/mpeg".to_owned(),
            quality: "sq".to_owned(),
            duration_secs: Some(172),
        };
        let error = validate_downloaded_stream_duration(&stream, &temp_path)
            .expect_err("preview download must fail validation");
        match error {
            MediaError::Upstream(message) => assert!(message.contains("preview"), "{message}"),
            other => panic!("expected upstream preview error, got {other:?}"),
        }

        let complete = SoundCloudAnonStream {
            duration_secs: Some(3),
            ..stream
        };
        validate_downloaded_stream_duration(&complete, &temp_path).expect("complete mp3 passes");
    }

    #[test]
    fn validates_https_urls_and_error_bounds() {
        assert!(validate_https_url("https://cdn.example/a.m4s").is_ok());
        assert!(validate_https_url("http://cdn.example/a.m4s").is_err());
        assert!(validate_https_url("https://").is_err());
        assert!(validate_https_url("https://cdn.example/a b").is_err());
        assert!(validate_https_url("not a url").is_err());
        assert_eq!(bounded_error("  hello\nworld  "), "hello world");
        let long = bounded_error(&"x".repeat(500));
        assert_eq!(long.chars().count(), MAX_ERROR_CHARS);
        assert!(long.ends_with("..."));
    }

    #[test]
    fn audio_extension_prefers_mp4_then_mp3() {
        let mut stream = SoundCloudAnonStream {
            source_id: "1".to_owned(),
            url: "https://cdn.example/a".to_owned(),
            protocol: "hls".to_owned(),
            mime_type: "audio/mp4; codecs=\"mp4a.40.2\"".to_owned(),
            quality: "sq".to_owned(),
            duration_secs: Some(1),
        };
        assert_eq!(audio_extension_for_stream(&stream), "m4a");
        stream.mime_type = "audio/mpeg".to_owned();
        assert_eq!(audio_extension_for_stream(&stream), "mp3");
        stream.mime_type = "audio/mpegurl".to_owned();
        assert_eq!(audio_extension_for_stream(&stream), "mp3");
    }
}
