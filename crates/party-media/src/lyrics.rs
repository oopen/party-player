//! Keyless LRCLIB lyrics lookup, LRC parsing and best-match selection.
//!
//! LRCLIB is a free, open lyrics database (<https://lrclib.net>). Requests identify the app
//! with a `User-Agent`, are serialized with a small spacing delay, and honor `Retry-After` on
//! rate-limit responses. Failures degrade to a clear unavailable/not-found state.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use url::form_urlencoded;

use crate::provider::{MediaError, TrackMetadata};

/// Public LRCLIB API base URL.
pub const LRCLIB_BASE_URL: &str = "https://lrclib.net";
/// Attribution string returned with lyrics results.
pub const LYRICS_SOURCE: &str = "LRCLIB";
const LYRICS_USER_AGENT: &str = concat!(
    "Party Player/",
    env!("CARGO_PKG_VERSION"),
    " (https://oopen.github.io/apps/party-player/)"
);

const MAX_TITLE_CHARS: usize = 300;
const MAX_ARTIST_CHARS: usize = 200;
const MAX_LYRICS_CHARS: usize = 80_000;
const MAX_LYRICS_LINES: usize = 1_200;
const MAX_LINE_CHARS: usize = 500;
const REQUEST_TIMEOUT_SECS: u64 = 8;
const REQUEST_SPACING: Duration = Duration::from_millis(350);
const MIN_MATCH_SCORE: f64 = 0.50;
const GOOD_MATCH_SCORE: f64 = 0.75;
const SYNCED_MATCH_BONUS: f64 = 0.12;
const SYNCED_MAX_DURATION_DIFF_SECS: f64 = 15.0;
const UNKNOWN_ARTIST_MAX_DURATION_DIFF_SECS: f64 = 5.0;
const UNKNOWN_ARTIST_MIN_TITLE_SIMILARITY: f64 = 0.95;
const ARTIST_MATCH_MIN: f64 = 0.65;
const TITLE_OVERLAP_RATIO_MIN: f64 = 0.75;

/// Availability state of lyrics for a track.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricsStatus {
    /// Time-stamped (LRC) lyrics.
    Synced,
    /// Plain unsynchronized lyrics.
    Plain,
    /// LRCLIB explicitly marked the track as instrumental.
    Instrumental,
    /// No matching lyrics record was found.
    NotFound,
}

/// One lyrics line; `time_secs` is present for synced lyrics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LyricsLine {
    /// Line start offset in seconds for synced lyrics.
    pub time_secs: Option<f64>,
    /// Line text.
    pub text: String,
}

/// Lyrics lookup result suitable for JSON serialization and disk caching.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LyricsResult {
    /// Result kind.
    pub status: LyricsStatus,
    /// Attribution label (always `LRCLIB`).
    pub source: String,
    /// Matched LRCLIB track title.
    pub track_name: Option<String>,
    /// Matched LRCLIB artist name.
    pub artist_name: Option<String>,
    /// Ordered lyrics lines (empty for instrumental/not-found results).
    pub lines: Vec<LyricsLine>,
}

impl LyricsResult {
    fn not_found() -> Self {
        Self {
            status: LyricsStatus::NotFound,
            source: LYRICS_SOURCE.to_owned(),
            track_name: None,
            artist_name: None,
            lines: Vec::new(),
        }
    }
}

/// Stateful LRCLIB client enforcing polite request pacing and rate-limit backoff.
pub struct LyricsClient {
    agent: ureq::Agent,
    base_url: String,
    last_request: Option<Instant>,
    blocked_until: Option<Instant>,
}

impl Default for LyricsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricsClient {
    /// Creates a client targeting the public LRCLIB API.
    #[must_use]
    pub fn new() -> Self {
        Self::with_base_url(LRCLIB_BASE_URL)
    }

    fn with_base_url(base_url: &str) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(REQUEST_TIMEOUT_SECS)))
            .http_status_as_error(false)
            .build();
        Self {
            agent: config.into(),
            base_url: base_url.trim_end_matches('/').to_owned(),
            last_request: None,
            blocked_until: None,
        }
    }

    /// Looks up lyrics for a title/optional artist/duration.
    ///
    /// The title may contain an `Artist - Title` prefix and bracketed video noise; both are
    /// stripped heuristically and a fallback full-title search is attempted when needed.
    pub fn lookup(
        &mut self,
        raw_title: &str,
        artist: Option<&str>,
        duration_secs: Option<f64>,
    ) -> Result<LyricsResult, MediaError> {
        let title = raw_title.trim();
        if title.is_empty()
            || title.chars().any(char::is_control)
            || title.chars().count() > MAX_TITLE_CHARS
        {
            return Err(MediaError::InvalidQuery(
                "lyrics title must be non-empty, bounded and free of control characters".to_owned(),
            ));
        }
        let artist = artist.map(str::trim).filter(|value| !value.is_empty());
        if let Some(artist) = artist
            && (artist.chars().count() > MAX_ARTIST_CHARS || artist.chars().any(char::is_control))
        {
            return Err(MediaError::InvalidQuery(
                "lyrics artist must be bounded and free of control characters".to_owned(),
            ));
        }
        let duration =
            duration_secs.filter(|value| value.is_finite() && *value > 0.0 && *value <= 3600.0);

        let (clean_title, parsed_artist) = split_title_artist(title);
        let mut artist_aliases: Vec<String> = Vec::new();
        for candidate in [parsed_artist.as_deref(), artist] {
            if let Some(cleaned) = candidate.and_then(clean_artist_alias)
                && !artist_aliases
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&cleaned))
            {
                artist_aliases.push(cleaned);
            }
        }
        let mut queries: Vec<SearchQuery> = Vec::new();
        for alias in &artist_aliases {
            queries.push(SearchQuery {
                track_name: Some(clean_title.clone()),
                artist_name: Some(alias.clone()),
                q: None,
            });
        }
        queries.push(SearchQuery {
            track_name: Some(clean_title.clone()),
            artist_name: None,
            q: None,
        });
        if clean_title.trim() != title.trim() {
            queries.push(SearchQuery {
                track_name: None,
                artist_name: None,
                q: Some(title.to_owned()),
            });
        }

        let mut best: Option<(f64, LrclibRecord)> = None;
        for query in &queries {
            let url = self.search_url(query);
            let records = self.search(&url)?;
            for record in records {
                let result = record.to_result();
                if result.status == LyricsStatus::NotFound {
                    continue;
                }
                let score = record_score(&record, &clean_title, &artist_aliases, duration);
                if score > best.as_ref().map_or(0.0, |(current, _)| *current) {
                    best = Some((score, record));
                }
            }
            if best
                .as_ref()
                .is_some_and(|(score, _)| *score >= GOOD_MATCH_SCORE)
            {
                break;
            }
        }

        match best {
            Some((score, record)) if score >= MIN_MATCH_SCORE => Ok(record.to_result()),
            _ => Ok(LyricsResult::not_found()),
        }
    }

    fn search_url(&self, query: &SearchQuery) -> String {
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        if let Some(track_name) = query.track_name.as_deref() {
            serializer.append_pair("track_name", track_name);
        }
        if let Some(artist_name) = query.artist_name.as_deref() {
            serializer.append_pair("artist_name", artist_name);
        }
        if let Some(q) = query.q.as_deref() {
            serializer.append_pair("q", q);
        }
        format!("{}/api/search?{}", self.base_url, serializer.finish())
    }

    fn search(&mut self, url: &str) -> Result<Vec<LrclibRecord>, MediaError> {
        let Some(body) = self.fetch_body(url)? else {
            return Ok(Vec::new());
        };
        serde_json::from_str::<Vec<LrclibRecord>>(&body)
            .map_err(|error| MediaError::Parse(format!("LRCLIB response parse failed: {error}")))
    }

    fn fetch_body(&mut self, url: &str) -> Result<Option<String>, MediaError> {
        let now = Instant::now();
        if let Some(until) = self.blocked_until {
            if now < until {
                let wait = until.duration_since(now).as_secs().max(1);
                return Err(MediaError::Transport(format!(
                    "LRCLIB rate limit active; retry in {wait}s"
                )));
            }
            self.blocked_until = None;
        }
        if let Some(last) = self.last_request {
            let elapsed = now.saturating_duration_since(last);
            if elapsed < REQUEST_SPACING {
                std::thread::sleep(REQUEST_SPACING - elapsed);
            }
        }
        self.last_request = Some(Instant::now());

        let mut response = self
            .agent
            .get(url)
            .header("User-Agent", LYRICS_USER_AGENT)
            .header("Accept", "application/json")
            .call()
            .map_err(|error| MediaError::Transport(format!("LRCLIB request failed: {error}")))?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok());
        let body = response.body_mut().read_to_string().map_err(|error| {
            MediaError::Transport(format!("LRCLIB response read failed: {error}"))
        })?;

        if status == 429 || status == 503 {
            let base = retry_after.unwrap_or(2).clamp(1, 300);
            let jitter = {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |duration| duration.subsec_nanos());
                u64::from(nanos % 1000) * base / 3333
            };
            let wait = base.saturating_add(jitter).max(1);
            self.blocked_until = Some(Instant::now() + Duration::from_secs(wait));
            return Err(MediaError::Transport(format!(
                "LRCLIB rate limit reached; retry in {wait}s"
            )));
        }
        if status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&status) {
            return Err(MediaError::Upstream(format!(
                "LRCLIB returned HTTP {status}"
            )));
        }
        Ok(Some(body))
    }
}

struct SearchQuery {
    track_name: Option<String>,
    artist_name: Option<String>,
    q: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct LrclibRecord {
    #[serde(default)]
    id: Option<u64>,
    #[serde(rename = "trackName", default)]
    track_name: Option<String>,
    #[serde(rename = "artistName", default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    #[serde(rename = "plainLyrics", default)]
    plain_lyrics: Option<String>,
    #[serde(rename = "syncedLyrics", default)]
    synced_lyrics: Option<String>,
}

impl LrclibRecord {
    fn has_synced_lyrics(&self) -> bool {
        !self.instrumental
            && self
                .synced_lyrics
                .as_deref()
                .is_some_and(|raw| !parse_lrc(raw).is_empty())
    }

    fn to_result(&self) -> LyricsResult {
        let track_name = self
            .track_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| truncate_chars(value, 200));
        let artist_name = self
            .artist_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| truncate_chars(value, 200));
        if self.instrumental {
            return LyricsResult {
                status: LyricsStatus::Instrumental,
                source: LYRICS_SOURCE.to_owned(),
                track_name,
                artist_name,
                lines: Vec::new(),
            };
        }
        if let Some(synced) = self.synced_lyrics.as_deref() {
            let lines = parse_lrc(synced);
            if !lines.is_empty() {
                return LyricsResult {
                    status: LyricsStatus::Synced,
                    source: LYRICS_SOURCE.to_owned(),
                    track_name,
                    artist_name,
                    lines,
                };
            }
        }
        if let Some(plain) = self.plain_lyrics.as_deref() {
            let lines = parse_plain(plain);
            if !lines.is_empty() {
                return LyricsResult {
                    status: LyricsStatus::Plain,
                    source: LYRICS_SOURCE.to_owned(),
                    track_name,
                    artist_name,
                    lines,
                };
            }
        }
        let _ = self.id;
        LyricsResult::not_found()
    }
}

fn record_score(
    record: &LrclibRecord,
    clean_title: &str,
    artists: &[String],
    duration_secs: Option<f64>,
) -> f64 {
    let record_title = record.track_name.as_deref().unwrap_or_default();
    let title_similarity = title_similarity(clean_title, record_title);
    if title_similarity <= 0.0 {
        return 0.0;
    }
    let has_artist = !artists.is_empty();
    let record_artist = record.artist_name.as_deref().unwrap_or_default();
    let best_artist = artists
        .iter()
        .map(|artist| artist_similarity(artist, record_artist))
        .fold(0.0_f64, f64::max);
    if has_artist && best_artist < ARTIST_MATCH_MIN {
        return 0.0;
    }
    if !has_artist && title_similarity < UNKNOWN_ARTIST_MIN_TITLE_SIMILARITY {
        return 0.0;
    }
    let text_score = if has_artist {
        0.72 * title_similarity + 0.28 * best_artist
    } else {
        title_similarity
    };
    let mut score = text_score;
    let mut duration_compatible = true;
    if let (Some(query_duration), Some(record_duration)) = (
        duration_secs,
        record
            .duration
            .filter(|value| value.is_finite() && *value > 0.0),
    ) {
        let difference = (query_duration - record_duration).abs();
        if difference > SYNCED_MAX_DURATION_DIFF_SECS {
            return 0.0;
        }
        if !has_artist && difference > UNKNOWN_ARTIST_MAX_DURATION_DIFF_SECS {
            return 0.0;
        }
        duration_compatible = difference <= SYNCED_MAX_DURATION_DIFF_SECS;
        let duration_factor = if difference <= 2.0 {
            1.0
        } else if difference <= 5.0 {
            0.88
        } else if difference <= 10.0 {
            0.70
        } else {
            0.50
        };
        score = 0.86 * score + 0.14 * duration_factor;
    } else if !has_artist {
        // Without an artist we can only verify an exact title + duration pair.
        return 0.0;
    }
    if record.has_synced_lyrics() && text_score >= GOOD_MATCH_SCORE && duration_compatible {
        score += SYNCED_MATCH_BONUS;
    }
    score.clamp(0.0, 1.0 + SYNCED_MATCH_BONUS)
}

fn title_similarity(left: &str, right: &str) -> f64 {
    let left_tokens = normalized_tokens(&strip_bracketed_noise(left));
    let right_tokens = normalized_tokens(&strip_bracketed_noise(right));
    if left_tokens.is_empty() || right_tokens.is_empty() {
        return 0.0;
    }
    let left_joined = left_tokens.join(" ");
    let right_joined = right_tokens.join(" ");
    if left_joined == right_joined {
        return 1.0;
    }
    let left_set: HashSet<&str> = left_tokens.iter().map(String::as_str).collect();
    let right_set: HashSet<&str> = right_tokens.iter().map(String::as_str).collect();
    if left_set == right_set {
        return 0.96;
    }
    let intersection = left_set.intersection(&right_set).count() as f64;
    if intersection == 0.0 {
        return 0.0;
    }
    let min_len = left_set.len().min(right_set.len()) as f64;
    let max_len = left_set.len().max(right_set.len()) as f64;
    let overlap = intersection / max_len.max(1.0);
    if overlap < TITLE_OVERLAP_RATIO_MIN {
        return 0.0;
    }
    let union = left_set.len().max(right_set.len()) as f64;
    let jaccard = intersection / union.max(1.0);
    let containment = intersection / min_len.max(1.0);
    (0.60 * overlap + 0.25 * jaccard + 0.15 * containment).clamp(0.0, 1.0)
}

fn artist_similarity(left: &str, right: &str) -> f64 {
    let left_tokens = normalized_artist_tokens(left);
    let right_tokens = normalized_artist_tokens(right);
    if left_tokens.is_empty() || right_tokens.is_empty() {
        return 0.0;
    }
    let left_joined = left_tokens.join(" ");
    let right_joined = right_tokens.join(" ");
    if left_joined == right_joined {
        return 1.0;
    }
    let left_set: HashSet<&str> = left_tokens.iter().map(String::as_str).collect();
    let right_set: HashSet<&str> = right_tokens.iter().map(String::as_str).collect();
    if left_set == right_set {
        return 0.95;
    }
    let intersection = left_set.intersection(&right_set).count() as f64;
    if intersection == 0.0 {
        return 0.0;
    }
    let precision = intersection / left_set.len() as f64;
    if precision < 0.75 {
        return 0.0;
    }
    let recall = intersection / right_set.len() as f64;
    let union = left_set.len().max(right_set.len()) as f64;
    let jaccard = intersection / union.max(1.0);
    (0.65 * precision + 0.20 * recall + 0.15 * jaccard).clamp(0.0, 1.0)
}

fn clean_artist_alias(raw: &str) -> Option<String> {
    let stripped = strip_bracketed_noise(raw.trim());
    let mut cleaned = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = cleaned.to_ascii_lowercase();
    for suffix in [" - topic"] {
        if lower.ends_with(suffix) && cleaned.len() > suffix.len() {
            cleaned.truncate(cleaned.len() - suffix.len());
            cleaned = cleaned.trim().to_owned();
            break;
        }
    }
    let lower = cleaned.to_ascii_lowercase();
    if lower.ends_with("vevo") && cleaned.chars().count() > 4 {
        let trimmed_len = cleaned.len().saturating_sub(4);
        if cleaned.is_char_boundary(trimmed_len) {
            cleaned.truncate(trimmed_len);
            cleaned = cleaned.trim().to_owned();
        }
    }
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn normalized_tokens(value: &str) -> Vec<String> {
    let mut normalized = String::with_capacity(value.len());
    for character in value.chars() {
        if character.is_alphanumeric() {
            normalized.extend(character.to_lowercase());
        } else {
            normalized.push(' ');
        }
    }
    normalized
        .split_whitespace()
        .filter(|token| !is_noise_token(token))
        .map(str::to_owned)
        .collect()
}

fn normalized_artist_tokens(value: &str) -> Vec<String> {
    let mut tokens = normalized_tokens(&strip_bracketed_noise(value));
    tokens.retain(|token| {
        !matches!(
            token.as_str(),
            "the" | "a" | "an" | "and" | "feat" | "ft" | "featuring"
        )
    });
    tokens
}

fn is_noise_token(token: &str) -> bool {
    matches!(
        token,
        "official"
            | "video"
            | "lyrics"
            | "lyric"
            | "audio"
            | "visualizer"
            | "clip"
            | "mv"
            | "mvideo"
            | "hd"
            | "hq"
            | "4k"
            | "full"
            | "paroles"
            | "remaster"
            | "remastered"
            | "feat"
            | "ft"
            | "featuring"
    )
}

fn split_title_artist(raw: &str) -> (String, Option<String>) {
    let cleaned = strip_bracketed_noise(raw.trim());
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    for separator in [" - ", " – ", " — "] {
        if let Some((left, right)) = cleaned.split_once(separator) {
            let left = left.trim();
            let right = right.trim();
            let left_chars = left.chars().count();
            let right_chars = right.chars().count();
            if (2..=80).contains(&left_chars) && (2..=180).contains(&right_chars) {
                return (right.to_owned(), Some(left.to_owned()));
            }
        }
    }
    (cleaned, None)
}

fn strip_bracketed_noise(input: &str) -> String {
    const NOISE_KEYWORDS: &[&str] = &[
        "official",
        "lyrics",
        "lyric",
        "audio",
        "video",
        "visualizer",
        "paroles",
        "clip",
        "remaster",
        "explicit",
        "clean version",
        "color coded",
        "music video",
    ];
    let chars: Vec<char> = input.chars().collect();
    let mut output = String::with_capacity(input.len());
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        if current == '(' || current == '[' {
            let closing = if current == '(' { ')' } else { ']' };
            let mut end = index + 1;
            while end < chars.len() && chars[end] != closing {
                end += 1;
            }
            if end < chars.len() {
                let inner: String = chars[index + 1..end].iter().collect();
                let lower = inner.to_lowercase();
                if NOISE_KEYWORDS.iter().any(|keyword| lower.contains(keyword)) {
                    index = end + 1;
                    while index < chars.len() && chars[index].is_whitespace() {
                        index += 1;
                    }
                    continue;
                }
                output.extend(&chars[index..=end]);
                index = end + 1;
                continue;
            }
        }
        output.push(current);
        index += 1;
    }
    output
}

/// Fetches authoritative YouTube title/author metadata from the public oEmbed endpoint.
///
/// Network failures return `None` so lyrics lookup can still fall back to title parsing and
/// strict duration/title verification.
#[must_use]
pub fn fetch_youtube_track_metadata(video_id: &str) -> Option<TrackMetadata> {
    let video_id = crate::innertube::normalize_video_id(video_id).ok()?;
    let encoded_video_id = form_urlencoded::byte_serialize(video_id.as_bytes()).collect::<String>();
    let url = format!(
        "https://www.youtube.com/oembed?url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3D{encoded_video_id}&format=json"
    );
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(4)))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();
    let mut response = agent
        .get(&url)
        .header("User-Agent", LYRICS_USER_AGENT)
        .header("Accept", "application/json")
        .call()
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let body = response.body_mut().read_to_string().ok()?;
    #[derive(Deserialize)]
    struct OEmbedMetadata {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        author_name: Option<String>,
    }
    let parsed: OEmbedMetadata = serde_json::from_str(&body).ok()?;
    let title = parsed.title.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    });
    let artist = parsed.author_name.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    });
    if title.is_none() && artist.is_none() {
        None
    } else {
        Some(TrackMetadata { title, artist })
    }
}

/// Parses an LRC document into ordered, time-stamped lines.
#[must_use]
pub fn parse_lrc(raw: &str) -> Vec<LyricsLine> {
    let mut entries: Vec<(f64, String)> = Vec::new();
    let mut offset_ms = 0.0_f64;
    let mut total_chars = 0_usize;
    for raw_line in raw.lines().take(MAX_LYRICS_LINES * 2) {
        let mut rest = raw_line.trim();
        let mut times = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close];
            if let Some(value) = tag.strip_prefix("offset:") {
                if let Ok(parsed) = value.trim().parse::<f64>() {
                    offset_ms = parsed;
                }
            } else if let Some(milliseconds) = parse_lrc_timestamp_ms(tag) {
                times.push(milliseconds);
            }
            rest = after_open[close + 1..].trim_start();
        }
        let text = rest.trim();
        if times.is_empty() {
            continue;
        }
        // Keep timestamped empty lines as instrumental/silence markers so the previous lyric is
        // not highlighted across long breaks; metadata-only lines have no timestamps and are
        // still skipped above.
        let text = truncate_chars(text, MAX_LINE_CHARS);
        total_chars = total_chars.saturating_add(text.chars().count());
        if total_chars > MAX_LYRICS_CHARS {
            break;
        }
        for milliseconds in times {
            entries.push((milliseconds, text.clone()));
        }
    }
    entries.sort_by(|left, right| {
        left.0
            .partial_cmp(&right.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    entries.truncate(MAX_LYRICS_LINES);
    entries
        .into_iter()
        .map(|(milliseconds, text)| LyricsLine {
            time_secs: Some(
                ((milliseconds + offset_ms).max(0.0) / 1000.0 * 1000.0).round() / 1000.0,
            ),
            text,
        })
        .collect()
}

fn parse_lrc_timestamp_ms(tag: &str) -> Option<f64> {
    let (minutes, rest) = tag.trim().split_once(':')?;
    let minutes: u64 = minutes.trim().parse().ok()?;
    let (seconds_text, fraction_text) = match rest.split_once('.') {
        Some((seconds, fraction)) => (seconds, Some(fraction)),
        None => (rest, None),
    };
    let seconds: u64 = seconds_text.trim().parse().ok()?;
    if seconds >= 60 {
        return None;
    }
    let fraction_ms = match fraction_text {
        Some(fraction) => {
            let digits: String = fraction
                .chars()
                .filter(|c| c.is_ascii_digit())
                .take(3)
                .collect();
            if digits.is_empty() {
                0.0
            } else {
                let value = digits.parse::<u32>().ok()?;
                let millis = match digits.len() {
                    1 => value * 100,
                    2 => value * 10,
                    _ => value,
                };
                f64::from(millis)
            }
        }
        None => 0.0,
    };
    Some((minutes * 60 + seconds) as f64 * 1000.0 + fraction_ms)
}

fn parse_plain(raw: &str) -> Vec<LyricsLine> {
    let mut lines = Vec::new();
    let mut total_chars = 0_usize;
    for raw_line in raw.lines().take(MAX_LYRICS_LINES * 2) {
        let text = raw_line.trim_end().trim();
        if text.is_empty() && lines.is_empty() {
            continue;
        }
        let text = truncate_chars(text, MAX_LINE_CHARS);
        total_chars = total_chars.saturating_add(text.chars().count());
        if total_chars > MAX_LYRICS_CHARS {
            break;
        }
        lines.push(LyricsLine {
            time_secs: None,
            text,
        });
        if lines.len() >= MAX_LYRICS_LINES {
            break;
        }
    }
    while lines.last().is_some_and(|line| line.text.is_empty()) {
        lines.pop();
    }
    lines
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        value.to_owned()
    } else {
        value.chars().take(max_chars).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn splits_artist_and_strips_video_noise() {
        assert_eq!(
            split_title_artist("Artist - Song Title (Official Video)"),
            ("Song Title".to_owned(), Some("Artist".to_owned()))
        );
        assert_eq!(
            split_title_artist("  Just a Song  [Lyrics] "),
            ("Just a Song".to_owned(), None)
        );
    }

    #[test]
    fn parses_lrc_with_metadata_multiple_timestamps_and_offset() {
        let raw =
            "[ar:Artist]\n[ti:Title]\n[offset:500]\n[00:01.50][00:10.00]Hello\n[00:05.250]World\n";
        let lines = parse_lrc(raw);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].time_secs, Some(2.0));
        assert_eq!(lines[0].text, "Hello");
        assert_eq!(lines[1].time_secs, Some(5.75));
        assert_eq!(lines[1].text, "World");
        assert_eq!(lines[2].time_secs, Some(10.5));
    }

    #[test]
    fn keeps_timestamped_empty_lines_as_instrumental_markers() {
        let raw = "[00:10.00]First line\n[00:20.00]\n[00:35.00]After break\n";
        let lines = parse_lrc(raw);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].text, "First line");
        assert_eq!(lines[1].time_secs, Some(20.0));
        assert_eq!(lines[1].text, "");
        assert_eq!(lines[2].time_secs, Some(35.0));
        assert_eq!(lines[2].text, "After break");
    }

    #[test]
    fn selects_best_record_by_title_artist_and_duration() {
        let candidates = [
            LrclibRecord {
                id: Some(1),
                track_name: Some("Other Song".to_owned()),
                artist_name: Some("Someone".to_owned()),
                duration: Some(200.0),
                instrumental: false,
                plain_lyrics: Some("wrong".to_owned()),
                synced_lyrics: None,
            },
            LrclibRecord {
                id: Some(2),
                track_name: Some("Song Title".to_owned()),
                artist_name: Some("Artist".to_owned()),
                duration: Some(201.0),
                instrumental: false,
                plain_lyrics: Some("plain".to_owned()),
                synced_lyrics: Some("[00:01.00]Right line".to_owned()),
            },
        ];
        let artists = ["Artist".to_owned()];
        let best = candidates
            .iter()
            .max_by(|left, right| {
                record_score(left, "Song Title", &artists, Some(200.0))
                    .partial_cmp(&record_score(right, "Song Title", &artists, Some(200.0)))
                    .unwrap()
            })
            .unwrap();
        assert_eq!(best.id, Some(2));
        assert_eq!(best.to_result().status, LyricsStatus::Synced);
    }

    #[test]
    fn prefers_synced_lyrics_over_exact_duration_plain_record() {
        let plain = LrclibRecord {
            id: Some(1),
            track_name: Some("La confession".to_owned()),
            artist_name: Some("Manau".to_owned()),
            duration: Some(242.0),
            instrumental: false,
            plain_lyrics: Some("Paroles".to_owned()),
            synced_lyrics: None,
        };
        let synced = LrclibRecord {
            id: Some(2),
            track_name: Some("La confession".to_owned()),
            artist_name: Some("Manau".to_owned()),
            duration: Some(247.0),
            instrumental: false,
            plain_lyrics: Some("Paroles".to_owned()),
            synced_lyrics: Some("[00:01.00]Paroles".to_owned()),
        };
        let artists = ["Manau".to_owned()];
        let score =
            |record: &LrclibRecord| record_score(record, "La confession", &artists, Some(242.0));
        assert!(score(&synced) > score(&plain));
        assert_eq!(synced.to_result().status, LyricsStatus::Synced);
    }

    #[test]
    fn falls_back_to_plain_when_no_synced_record_is_available() {
        let plain = LrclibRecord {
            id: Some(1),
            track_name: Some("La confession".to_owned()),
            artist_name: Some("Manau".to_owned()),
            duration: Some(242.0),
            instrumental: false,
            plain_lyrics: Some("Paroles".to_owned()),
            synced_lyrics: None,
        };
        let artists = ["Manau".to_owned()];
        let score = record_score(&plain, "La confession", &artists, Some(242.0));
        assert!(score >= MIN_MATCH_SCORE);
        assert_eq!(plain.to_result().status, LyricsStatus::Plain);
    }

    #[test]
    fn unrelated_synced_record_does_not_beat_exact_plain_match() {
        let plain = LrclibRecord {
            id: Some(1),
            track_name: Some("La confession".to_owned()),
            artist_name: Some("Manau".to_owned()),
            duration: Some(242.0),
            instrumental: false,
            plain_lyrics: Some("Paroles".to_owned()),
            synced_lyrics: None,
        };
        let unrelated_synced = LrclibRecord {
            id: Some(2),
            track_name: Some("Autre chanson".to_owned()),
            artist_name: Some("Autre artiste".to_owned()),
            duration: Some(244.0),
            instrumental: false,
            plain_lyrics: None,
            synced_lyrics: Some("[00:01.00]Texte different".to_owned()),
        };
        let artists = ["Manau".to_owned()];
        let score =
            |record: &LrclibRecord| record_score(record, "La confession", &artists, Some(242.0));
        assert!(score(&plain) > score(&unrelated_synced));
        assert_eq!(plain.to_result().status, LyricsStatus::Plain);
    }

    #[test]
    fn instrumental_record_is_not_treated_as_synced() {
        let instrumental = LrclibRecord {
            id: Some(1),
            track_name: Some("La confession".to_owned()),
            artist_name: Some("Manau".to_owned()),
            duration: Some(242.0),
            instrumental: true,
            plain_lyrics: None,
            synced_lyrics: Some("[00:01.00]Ignored".to_owned()),
        };
        let unrelated_synced = LrclibRecord {
            id: Some(2),
            track_name: Some("Autre chanson".to_owned()),
            artist_name: Some("Autre artiste".to_owned()),
            duration: Some(242.0),
            instrumental: false,
            plain_lyrics: None,
            synced_lyrics: Some("[00:01.00]Texte different".to_owned()),
        };
        let artists = ["Manau".to_owned()];
        let score =
            |record: &LrclibRecord| record_score(record, "La confession", &artists, Some(242.0));
        assert!(!instrumental.has_synced_lyrics());
        assert!(score(&instrumental) <= 1.0);
        assert!(score(&instrumental) > score(&unrelated_synced));
        assert_eq!(instrumental.to_result().status, LyricsStatus::Instrumental);
    }

    #[test]
    fn cleans_artist_aliases_from_channels() {
        assert_eq!(
            clean_artist_alias("Manau - Topic").as_deref(),
            Some("Manau")
        );
        assert_eq!(
            clean_artist_alias("BeyoncéVEVO").as_deref(),
            Some("Beyoncé")
        );
        assert_eq!(clean_artist_alias("  "), None);
    }

    #[test]
    fn rejects_truncated_titles_artist_mismatches_and_wrong_durations() {
        let bare = |id, title: &str, artist: &str, duration: f64, synced: bool| LrclibRecord {
            id: Some(id),
            track_name: Some(title.to_owned()),
            artist_name: Some(artist.to_owned()),
            duration: Some(duration),
            instrumental: false,
            plain_lyrics: None,
            synced_lyrics: synced.then(|| "[00:01.00]Line".to_owned()),
        };
        let score_with =
            |record: &LrclibRecord, title: &str, artists: &[String], duration: Option<f64>| {
                record_score(record, title, artists, duration)
            };

        // Wrong extended title (query is only a fragment of the LRCLIB title).
        let wrong_title = bare(
            1,
            "Hey Mama Don’t Stress Your Mind",
            "Adam Abrams",
            180.0,
            true,
        );
        assert_eq!(
            score_with(&wrong_title, "Don't Stress Your Mind", &[], Some(203.0)),
            0.0
        );
        let wrong_title2 = bare(2, "Deux autres bieres", "Offenbach", 207.0, false);
        assert_eq!(score_with(&wrong_title2, "Bières", &[], Some(10.0)), 0.0);

        // Same title but wrong artist.
        let wrong_artist = bare(3, "Stay Close", "Flume", 146.0, true);
        let artists = ["Delorean".to_owned()];
        assert_eq!(
            score_with(&wrong_artist, "Stay Close", &artists, Some(146.0)),
            0.0
        );

        // Right title and artist but very different duration (e.g. another version).
        let wrong_duration = bare(4, "Dirty beat", "Roni size", 241.7, true);
        let roni = ["Roni size".to_owned()];
        assert_eq!(
            score_with(&wrong_duration, "Dirty Beat", &roni, Some(184.4)),
            0.0
        );

        // Without artist metadata only exact title + tight duration match is accepted.
        let exact = bare(5, "Mais qui est la belette", "Manau", 238.0, true);
        assert!(
            score_with(&exact, "Mais qui est la belette", &[], Some(238.06)) >= MIN_MATCH_SCORE
        );
        assert_eq!(
            score_with(&exact, "Mais qui est la belette", &[], Some(203.0)),
            0.0
        );

        // Featuring noise tokens do not prevent an exact title match.
        let feat = bare(
            6,
            "Deep Frequency feat. Panda Dub",
            "Ondubground",
            261.07,
            false,
        );
        let ondub = ["Ondubground".to_owned()];
        assert!(
            score_with(
                &feat,
                "Deep Frequency (feat. Panda Dub)",
                &ondub,
                Some(261.0)
            ) >= MIN_MATCH_SCORE
        );
    }

    #[test]
    fn lookup_picks_matching_artist_over_same_title_records() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock LRCLIB");
        let address = listener.local_addr().expect("mock address");
        let body = r#"[
          {"id":1,"trackName":"Stay Close","artistName":"Flume","duration":146,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01.00]Wrong artist"},
          {"id":2,"trackName":"Stay Close","artistName":"Delorean","duration":146,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01.00]Right artist"}
        ]"#;
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buffer = [0_u8; 4096];
            let read = stream.read(&mut buffer).expect("read request");
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).expect("write");
            request
        });
        let mut client = LyricsClient::with_base_url(&format!("http://{address}"));
        let result = client
            .lookup("Stay Close", Some("Delorean"), Some(146.0))
            .expect("lookup");
        assert_eq!(result.status, LyricsStatus::Synced);
        assert_eq!(result.artist_name.as_deref(), Some("Delorean"));
        assert_eq!(result.lines[0].text, "Right artist");
        let request = handle.join().expect("join");
        assert!(request.contains("artist_name=Delorean"), "{request}");
    }

    #[test]
    #[ignore = "requires outbound network access to LRCLIB"]
    fn live_lookup_rejects_mismatched_titles_artists_and_durations() {
        let mut client = LyricsClient::new();
        // Known bad cached matches: wrong extended title, huge duration mismatch, wrong artist.
        assert_eq!(
            client
                .lookup("Bières", None, Some(10.0))
                .expect("lookup Bières")
                .status,
            LyricsStatus::NotFound
        );
        assert_eq!(
            client
                .lookup("Dirty Beat", None, Some(184.37))
                .expect("lookup Dirty Beat")
                .status,
            LyricsStatus::NotFound
        );
        assert_eq!(
            client
                .lookup("Don't Stress Your Mind", None, Some(203.13))
                .expect("lookup Don't Stress")
                .status,
            LyricsStatus::NotFound
        );
        assert_eq!(
            client
                .lookup("Stay Close", Some("Flume"), Some(146.0))
                .expect("lookup Stay Close Flume")
                .status,
            LyricsStatus::NotFound
        );
        assert_eq!(
            client
                .lookup("Stay Close", Some("Nobody At All"), Some(272.0))
                .expect("lookup Stay Close nobody")
                .status,
            LyricsStatus::NotFound
        );
        // Exact title + artist + duration matches still resolve.
        let delorean = client
            .lookup("Stay Close", Some("Delorean"), Some(272.0))
            .expect("lookup Stay Close Delorean");
        assert_eq!(delorean.status, LyricsStatus::Synced);
        assert_eq!(delorean.artist_name.as_deref(), Some("Delorean"));
        let belette = client
            .lookup("Mais qui est la belette", Some("Manau"), Some(238.06))
            .expect("lookup belette");
        assert_eq!(belette.status, LyricsStatus::Synced);
        assert_eq!(belette.artist_name.as_deref(), Some("Manau"));
        let deep = client
            .lookup(
                "Deep Frequency (feat. Panda Dub)",
                Some("Ondubground"),
                Some(261.04),
            )
            .expect("lookup Deep Frequency");
        assert_eq!(deep.status, LyricsStatus::Instrumental);
        assert_eq!(deep.artist_name.as_deref(), Some("Ondubground"));

        let metadata = fetch_youtube_track_metadata("M1wM3jvOpKQ").expect("YouTube oEmbed");
        assert_eq!(metadata.artist.as_deref(), Some("Manau - Topic"));
        assert!(
            metadata
                .title
                .as_deref()
                .is_some_and(|title| title.to_lowercase().contains("belette"))
        );
        assert_eq!(
            clean_artist_alias(metadata.artist.as_deref().unwrap_or_default()).as_deref(),
            Some("Manau")
        );
    }

    #[test]
    fn fetches_synced_lyrics_from_lrclib_shape() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock LRCLIB");
        let address = listener.local_addr().expect("mock address");
        let body = r#"[{"id":1,"trackName":"Song Title","artistName":"Artist","duration":200,"instrumental":false,"plainLyrics":"Hello\nWorld","syncedLyrics":"[00:01.00]Hello\n[00:03.50]World"}]"#;
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buffer = [0_u8; 4096];
            let read = stream.read(&mut buffer).expect("read request");
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(response.as_bytes())
                .expect("write response");
            request
        });
        let mut client = LyricsClient::with_base_url(&format!("http://{address}"));
        let result = client
            .lookup("Artist - Song Title (Official Video)", None, Some(200.0))
            .expect("lyrics lookup");
        assert_eq!(result.status, LyricsStatus::Synced);
        assert_eq!(result.track_name.as_deref(), Some("Song Title"));
        assert_eq!(result.artist_name.as_deref(), Some("Artist"));
        assert_eq!(result.lines.len(), 2);
        assert_eq!(result.lines[0].time_secs, Some(1.0));
        let request = handle.join().expect("join mock server");
        assert!(request.contains("GET /api/search?"), "{request}");
        assert!(request.contains("track_name=Song+Title"), "{request}");
        assert!(request.contains("artist_name=Artist"), "{request}");
        assert!(
            request.to_lowercase().contains("user-agent: party player/"),
            "{request}"
        );
    }
}
