//! Strict parsing of supported music track URLs (YouTube and SoundCloud).
//!
//! The parser is pure and deterministic so it can be used by the Master command layer, the
//! guest adapter and offline tests. It accepts only allowlisted provider hosts over HTTP(S) and
//! rejects arbitrary hosts, credentials, non-HTTP schemes, unsupported paths and malformed IDs.
//! SoundCloud `on.soundcloud.com` short links are returned with `short: true` so callers resolve
//! them through a bounded allowlisted redirect path before querying provider metadata.

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::discovery::QualityInfo;
use crate::innertube::normalize_video_id;

/// Provider identifier for YouTube tracks.
pub const YOUTUBE_PROVIDER: &str = "youtube";
/// Provider identifier for SoundCloud tracks.
pub const SOUNDCLOUD_PROVIDER: &str = "soundcloud";
/// Maximum accepted raw music URL length in characters.
pub const MAX_MUSIC_URL_CHARS: usize = 2048;
/// Maximum number of SoundCloud short-link redirects followed by providers.
pub const MAX_SOUNDCLOUD_REDIRECTS: usize = 3;
/// Host serving SoundCloud short share links.
pub const SOUNDCLOUD_SHORT_HOST: &str = "on.soundcloud.com";
/// Canonical host for SoundCloud permalinks.
pub const SOUNDCLOUD_CANONICAL_HOST: &str = "soundcloud.com";
/// Canonical host for YouTube watch URLs.
pub const YOUTUBE_CANONICAL_HOST: &str = "www.youtube.com";

const MAX_SOUNDCLOUD_SEGMENT_CHARS: usize = 255;
const MAX_SOUNDCLOUD_SHORT_SEGMENTS: usize = 4;

/// Parsed supported music track URL marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedMusicUrl {
    /// YouTube track identified by a validated video id.
    YouTube {
        /// Validated YouTube video id.
        video_id: String,
    },
    /// SoundCloud track permalink (or an allowlisted short link when `short` is true).
    SoundCloud {
        /// Canonical `https://soundcloud.com/<user>/<track>` permalink, or the normalized
        /// `https://on.soundcloud.com/...` short URL that needs redirect resolution.
        permalink: String,
        /// Whether this is an `on.soundcloud.com` short link that must be resolved via
        /// allowlisted redirects before metadata lookup.
        short: bool,
    },
}

impl ParsedMusicUrl {
    /// Parses a raw URL with the strict supported-provider rules.
    pub fn parse(raw: &str) -> Result<Self, UrlParseError> {
        parse_music_url(raw)
    }

    /// Stable provider identifier (`youtube` or `soundcloud`).
    #[must_use]
    pub fn provider(&self) -> &'static str {
        match self {
            Self::YouTube { .. } => YOUTUBE_PROVIDER,
            Self::SoundCloud { .. } => SOUNDCLOUD_PROVIDER,
        }
    }

    /// Known provider source id. SoundCloud permalinks require provider resolution first and
    /// therefore return `None`; YouTube video ids are known directly from the URL.
    #[must_use]
    pub fn source_id(&self) -> Option<&str> {
        match self {
            Self::YouTube { video_id } => Some(video_id),
            Self::SoundCloud { .. } => None,
        }
    }

    /// Returns the canonical HTTPS URL for the parsed entry.
    #[must_use]
    pub fn canonical_url(&self) -> String {
        match self {
            Self::YouTube { video_id } => {
                format!("https://{YOUTUBE_CANONICAL_HOST}/watch?v={video_id}")
            }
            Self::SoundCloud { permalink, .. } => permalink.clone(),
        }
    }

    /// Returns whether this entry is a SoundCloud short link requiring redirect resolution.
    #[must_use]
    pub fn is_soundcloud_short(&self) -> bool {
        matches!(self, Self::SoundCloud { short: true, .. })
    }
}

/// Error returned by strict music URL parsing and redirect target validation.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum UrlParseError {
    /// The URL was empty after trimming.
    #[error("music URL must not be empty")]
    Empty,
    /// The URL exceeds [`MAX_MUSIC_URL_CHARS`].
    #[error("music URL is too long")]
    TooLong,
    /// The URL contains whitespace or control characters.
    #[error("music URL contains whitespace or control characters")]
    InvalidCharacters,
    /// The URL could not be parsed.
    #[error("malformed music URL")]
    Malformed,
    /// The URL scheme is not `http` or `https`.
    #[error("music URL must use http or https")]
    UnsupportedScheme,
    /// The URL includes userinfo credentials.
    #[error("music URL must not contain credentials")]
    CredentialsNotAllowed,
    /// The URL includes an explicit non-default port.
    #[error("music URL must not specify a port")]
    PortNotAllowed,
    /// The host is not an allowlisted YouTube or SoundCloud host.
    #[error("unsupported music URL host")]
    UnsupportedHost,
    /// The YouTube video id failed provider id validation.
    #[error("invalid YouTube video id")]
    InvalidVideoId,
    /// The path is not a supported YouTube or SoundCloud track path.
    #[error("unsupported music URL path")]
    UnsupportedPath,
    /// A redirect target used an insecure non-HTTPS scheme.
    #[error("redirect target must use https")]
    InsecureRedirect,
}

/// Result of resolving a music URL through a provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedUrlTrack {
    /// Stable provider identifier (`youtube` or `soundcloud`).
    pub provider: String,
    /// Provider-specific track/video identifier (numeric id for SoundCloud).
    pub source_id: String,
    /// Display title.
    pub title: String,
    /// Artist/channel/uploader when known.
    pub artist: Option<String>,
    /// Duration in whole seconds when known.
    pub duration_secs: Option<u64>,
    /// Thumbnail/artwork URL when known.
    pub thumbnail_url: Option<String>,
    /// Structured audio quality metadata when known.
    pub quality: Option<QualityInfo>,
}

/// Parses a supported YouTube or SoundCloud track URL strictly.
///
/// Trailing/leading whitespace is trimmed. Any embedded whitespace or control characters are
/// rejected instead of being stripped by the URL parser. Query and fragment components are
/// ignored for SoundCloud permalinks and canonicalized away in the returned marker.
pub fn parse_music_url(raw: &str) -> Result<ParsedMusicUrl, UrlParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(UrlParseError::Empty);
    }
    if trimmed.chars().count() > MAX_MUSIC_URL_CHARS {
        return Err(UrlParseError::TooLong);
    }
    if trimmed
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(UrlParseError::InvalidCharacters);
    }
    if has_raw_dot_segment(trimmed) {
        return Err(UrlParseError::UnsupportedPath);
    }
    let url = Url::parse(trimmed).map_err(|_| UrlParseError::Malformed)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(UrlParseError::UnsupportedScheme);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(UrlParseError::CredentialsNotAllowed);
    }
    if url.port().is_some() {
        return Err(UrlParseError::PortNotAllowed);
    }
    let host = url
        .host_str()
        .ok_or(UrlParseError::Malformed)?
        .to_ascii_lowercase();
    match host.as_str() {
        "youtu.be" => parse_youtube_short(&url),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" => {
            parse_youtube_host(&url)
        }
        "soundcloud.com" | "www.soundcloud.com" | "m.soundcloud.com" => {
            parse_soundcloud_permalink(&url)
        }
        "on.soundcloud.com" => parse_soundcloud_short(&url),
        _ => Err(UrlParseError::UnsupportedHost),
    }
}

/// Returns whether `raw` is a supported music track URL.
#[must_use]
pub fn is_supported_music_url(raw: &str) -> bool {
    parse_music_url(raw).is_ok()
}

/// Builds the canonical YouTube watch URL for a validated video id.
#[must_use]
pub fn canonical_youtube_url(video_id: &str) -> String {
    format!("https://{YOUTUBE_CANONICAL_HOST}/watch?v={video_id}")
}

/// Validates a redirect `location` from a SoundCloud short-link response without performing
/// network I/O.
///
/// The location may be relative to `current_url`. The resolved target must remain on an
/// allowlisted SoundCloud host or `on.soundcloud.com`, must use HTTPS and must parse as a
/// supported SoundCloud marker.
pub fn resolve_soundcloud_redirect_target(
    current_url: &str,
    location: &str,
) -> Result<ParsedMusicUrl, UrlParseError> {
    let location = location.trim();
    if location.is_empty()
        || location
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(UrlParseError::InvalidCharacters);
    }
    if location
        .split(['?', '#'])
        .next()
        .unwrap_or(location)
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        return Err(UrlParseError::UnsupportedPath);
    }
    let current = Url::parse(current_url).map_err(|_| UrlParseError::Malformed)?;
    let current_host = current
        .host_str()
        .ok_or(UrlParseError::Malformed)?
        .to_ascii_lowercase();
    if !is_soundcloud_host(&current_host) && current_host != SOUNDCLOUD_SHORT_HOST {
        return Err(UrlParseError::UnsupportedHost);
    }
    let joined = current
        .join(location)
        .map_err(|_| UrlParseError::Malformed)?;
    if joined.scheme() != "https" {
        return Err(UrlParseError::InsecureRedirect);
    }
    if !joined.username().is_empty() || joined.password().is_some() {
        return Err(UrlParseError::CredentialsNotAllowed);
    }
    let target_host = joined
        .host_str()
        .ok_or(UrlParseError::Malformed)?
        .to_ascii_lowercase();
    if !is_soundcloud_host(&target_host) && target_host != SOUNDCLOUD_SHORT_HOST {
        return Err(UrlParseError::UnsupportedHost);
    }
    parse_music_url(joined.as_str())
}

fn has_raw_dot_segment(raw: &str) -> bool {
    let without_fragment = raw.split_once('#').map_or(raw, |(before, _)| before);
    let without_suffix = without_fragment
        .split_once('?')
        .map_or(without_fragment, |(before, _)| before);
    let path = without_suffix
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|index| &rest[index..]))
        .unwrap_or("");
    path.split('/')
        .any(|segment| segment == "." || segment == "..")
}

fn is_soundcloud_host(host: &str) -> bool {
    matches!(
        host,
        "soundcloud.com" | "www.soundcloud.com" | "m.soundcloud.com"
    )
}

fn path_segments(url: &Url) -> Result<Vec<&str>, UrlParseError> {
    match url.path_segments() {
        Some(segments) => Ok(segments.collect()),
        None => Err(UrlParseError::UnsupportedPath),
    }
}

fn validate_youtube_video_id(raw: &str) -> Result<String, UrlParseError> {
    normalize_video_id(raw).map_err(|_| UrlParseError::InvalidVideoId)
}

fn parse_youtube_short(url: &Url) -> Result<ParsedMusicUrl, UrlParseError> {
    let segments = path_segments(url)?;
    if segments.len() != 1 {
        return Err(UrlParseError::UnsupportedPath);
    }
    let video_id = validate_youtube_video_id(segments[0])?;
    Ok(ParsedMusicUrl::YouTube { video_id })
}

fn parse_youtube_host(url: &Url) -> Result<ParsedMusicUrl, UrlParseError> {
    let segments = path_segments(url)?;
    match segments.as_slice() {
        ["watch"] => {
            let mut values = url
                .query_pairs()
                .filter(|(key, _)| key == "v")
                .map(|(_, value)| value.into_owned());
            let Some(raw_id) = values.next() else {
                return Err(UrlParseError::UnsupportedPath);
            };
            if values.next().is_some() {
                return Err(UrlParseError::InvalidVideoId);
            }
            let video_id = validate_youtube_video_id(&raw_id)?;
            Ok(ParsedMusicUrl::YouTube { video_id })
        }
        ["shorts", raw_id] | ["live", raw_id] => {
            let video_id = validate_youtube_video_id(raw_id)?;
            Ok(ParsedMusicUrl::YouTube { video_id })
        }
        _ => Err(UrlParseError::UnsupportedPath),
    }
}

fn is_reserved_soundcloud_first_segment(segment: &str) -> bool {
    matches!(
        segment.to_ascii_lowercase().as_str(),
        "sets"
            | "users"
            | "likes"
            | "search"
            | "discover"
            | "stream"
            | "charts"
            | "tags"
            | "groups"
            | "upload"
            | "you"
            | "messages"
            | "notifications"
            | "settings"
            | "stations"
            | "mobile"
            | "terms-of-use"
            | "pages"
            | "people"
            | "jobs"
            | "imprint"
            | "logout"
            | "connect"
            | "explore"
            | "feed"
            | "tracks"
            | "playlists"
            | "albums"
            | "comments"
            | "reposts"
            | "followers"
            | "following"
            | "popular-tracks"
    )
}

fn is_reserved_soundcloud_second_segment(segment: &str) -> bool {
    matches!(
        segment.to_ascii_lowercase().as_str(),
        "sets"
            | "likes"
            | "tracks"
            | "reposts"
            | "followers"
            | "following"
            | "popular-tracks"
            | "groups"
            | "albums"
            | "playlists"
            | "comments"
            | "spotlight"
    )
}

fn valid_soundcloud_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= MAX_SOUNDCLOUD_SEGMENT_CHARS
        && segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn parse_soundcloud_permalink(url: &Url) -> Result<ParsedMusicUrl, UrlParseError> {
    let segments = path_segments(url)?;
    if segments.len() != 2 {
        return Err(UrlParseError::UnsupportedPath);
    }
    let (user, track) = (segments[0], segments[1]);
    if !valid_soundcloud_segment(user)
        || !valid_soundcloud_segment(track)
        || is_reserved_soundcloud_first_segment(user)
        || is_reserved_soundcloud_second_segment(track)
    {
        return Err(UrlParseError::UnsupportedPath);
    }
    Ok(ParsedMusicUrl::SoundCloud {
        permalink: format!("https://{SOUNDCLOUD_CANONICAL_HOST}/{user}/{track}"),
        short: false,
    })
}

fn parse_soundcloud_short(url: &Url) -> Result<ParsedMusicUrl, UrlParseError> {
    let segments = path_segments(url)?;
    if segments.is_empty()
        || segments.len() > MAX_SOUNDCLOUD_SHORT_SEGMENTS
        || segments.iter().any(|segment| {
            segment.is_empty()
                || segment.len() > MAX_SOUNDCLOUD_SEGMENT_CHARS
                || *segment == "."
                || *segment == ".."
                || !segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
    {
        return Err(UrlParseError::UnsupportedPath);
    }
    Ok(ParsedMusicUrl::SoundCloud {
        permalink: format!("https://{SOUNDCLOUD_SHORT_HOST}/{}", segments.join("/")),
        short: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn youtube(id: &str) -> ParsedMusicUrl {
        ParsedMusicUrl::YouTube {
            video_id: id.to_owned(),
        }
    }

    fn soundcloud(user: &str, track: &str) -> ParsedMusicUrl {
        ParsedMusicUrl::SoundCloud {
            permalink: format!("https://soundcloud.com/{user}/{track}"),
            short: false,
        }
    }

    #[test]
    fn parses_youtube_watch_short_shorts_and_live_urls() {
        let expected = youtube("dQw4w9WgXcQ");
        for raw in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com/watch?v=dQw4w9WgXcQ",
            "https://m.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ&list=RD123",
            "http://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?t=42",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/live/dQw4w9WgXcQ?feature=share",
            "  https://youtu.be/dQw4w9WgXcQ  ",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ#t=10",
        ] {
            assert_eq!(parse_music_url(raw).expect(raw), expected, "{raw}");
        }
        assert_eq!(expected.provider(), "youtube");
        assert_eq!(expected.source_id(), Some("dQw4w9WgXcQ"));
        assert_eq!(
            expected.canonical_url(),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        assert!(!expected.is_soundcloud_short());
    }

    #[test]
    fn parses_soundcloud_permalinks_and_strips_query_fragment() {
        let expected = soundcloud("artist-name", "track-name");
        for raw in [
            "https://soundcloud.com/artist-name/track-name",
            "https://www.soundcloud.com/artist-name/track-name",
            "https://m.soundcloud.com/artist-name/track-name",
            "https://soundcloud.com/artist-name/track-name?utm_source=clipboard#t=1:02",
            "http://soundcloud.com/artist-name/track-name",
            "  https://soundcloud.com/artist-name/track-name  ",
        ] {
            assert_eq!(parse_music_url(raw).expect(raw), expected, "{raw}");
        }
        assert_eq!(expected.provider(), "soundcloud");
        assert_eq!(expected.source_id(), None);
        assert_eq!(
            expected.canonical_url(),
            "https://soundcloud.com/artist-name/track-name"
        );
        assert!(!expected.is_soundcloud_short());
    }

    #[test]
    fn parses_soundcloud_short_links_marked_for_redirect_resolution() {
        let parsed = parse_music_url("https://on.soundcloud.com/AbC123?utm=x#frag").expect("short");
        assert_eq!(
            parsed,
            ParsedMusicUrl::SoundCloud {
                permalink: "https://on.soundcloud.com/AbC123".to_owned(),
                short: true,
            }
        );
        assert_eq!(parsed.provider(), "soundcloud");
        assert_eq!(parsed.source_id(), None);
        assert!(parsed.is_soundcloud_short());
        assert_eq!(parsed.canonical_url(), "https://on.soundcloud.com/AbC123");

        let nested = parse_music_url("https://on.soundcloud.com/a/b").expect("nested short");
        assert!(nested.is_soundcloud_short());
        for bad in [
            "https://on.soundcloud.com",
            "https://on.soundcloud.com/",
            "https://on.soundcloud.com/a/",
            "https://on.soundcloud.com/../x",
            "https://on.soundcloud.com/a%2Fb",
            "https://on.soundcloud.com/a/b/c/d/e",
        ] {
            assert!(parse_music_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_non_track_soundcloud_paths() {
        for bad in [
            "https://soundcloud.com/sets/artist",
            "https://soundcloud.com/users/artist",
            "https://soundcloud.com/likes/artist",
            "https://soundcloud.com/search?q=track",
            "https://soundcloud.com/artist",
            "https://soundcloud.com/artist/sets",
            "https://soundcloud.com/artist/likes",
            "https://soundcloud.com/artist/tracks",
            "https://soundcloud.com/artist/track/extra",
            "https://soundcloud.com/artist/track/",
            "https://soundcloud.com//artist/track",
            "https://soundcloud.com/artist/..",
            "https://soundcloud.com/artist/track name",
            "https://soundcloud.com/artist/track%2Fname",
        ] {
            assert!(parse_music_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_unsupported_youtube_paths_and_ids() {
        for bad in [
            "https://www.youtube.com/",
            "https://www.youtube.com/watch",
            "https://www.youtube.com/watch?v=",
            "https://www.youtube.com/watch?v=../etc",
            "https://www.youtube.com/watch?v=abc%20def",
            "https://www.youtube.com/watch?v=abc&v=def",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
            "https://www.youtube.com/shorts/",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ/extra",
            "https://www.youtube.com/live/",
            "https://youtu.be/",
            "https://youtu.be/dQw4w9WgXcQ/extra",
            "https://youtu.be/dQw4w9WgXcQ/",
            "https://youtube.com/watch?v=abc&v=dQw4w9WgXcQ",
            "https://youtube.com/watch?v=id%2Fbad",
            "https://youtube.com/watch?v=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert!(parse_music_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_arbitrary_hosts_schemes_credentials_ports_and_malformed_input() {
        for (raw, expected) in [
            ("", UrlParseError::Empty),
            ("   ", UrlParseError::Empty),
            ("not a url", UrlParseError::InvalidCharacters),
            (
                "https://evil.example/watch?v=dQw4w9WgXcQ",
                UrlParseError::UnsupportedHost,
            ),
            (
                "https://youtube.com.evil.example/watch?v=dQw4w9WgXcQ",
                UrlParseError::UnsupportedHost,
            ),
            (
                "https://evil-youtube.com/watch?v=dQw4w9WgXcQ",
                UrlParseError::UnsupportedHost,
            ),
            (
                "https://soundcloud.com.evil.example/a/b",
                UrlParseError::UnsupportedHost,
            ),
            (
                "https://on.soundcloud.com.evil.example/a",
                UrlParseError::UnsupportedHost,
            ),
            (
                "ftp://youtube.com/watch?v=dQw4w9WgXcQ",
                UrlParseError::UnsupportedScheme,
            ),
            ("javascript:alert(1)", UrlParseError::UnsupportedScheme),
            ("file:///tmp/track.mp3", UrlParseError::UnsupportedScheme),
            ("data:text/plain,hello", UrlParseError::UnsupportedScheme),
            (
                "https://user:pass@youtube.com/watch?v=dQw4w9WgXcQ",
                UrlParseError::CredentialsNotAllowed,
            ),
            (
                "https://user@youtube.com/watch?v=dQw4w9WgXcQ",
                UrlParseError::CredentialsNotAllowed,
            ),
            (
                "https://soundcloud.com:8443/a/b",
                UrlParseError::PortNotAllowed,
            ),
            (
                "https://youtube.com:8443/watch?v=dQw4w9WgXcQ",
                UrlParseError::PortNotAllowed,
            ),
            (
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ\nx",
                UrlParseError::InvalidCharacters,
            ),
            (
                "https://www.youtube.com/watch?v=dQw4 9WgXcQ",
                UrlParseError::InvalidCharacters,
            ),
            (
                "https://[::1]/watch?v=dQw4w9WgXcQ",
                UrlParseError::UnsupportedHost,
            ),
            (
                "https://127.0.0.1/watch?v=dQw4w9WgXcQ",
                UrlParseError::UnsupportedHost,
            ),
        ] {
            assert_eq!(parse_music_url(raw), Err(expected), "{raw}");
        }
        let too_long = format!(
            "https://soundcloud.com/artist/{}",
            "a".repeat(MAX_MUSIC_URL_CHARS)
        );
        assert_eq!(parse_music_url(&too_long), Err(UrlParseError::TooLong));
    }

    #[test]
    fn redirect_target_validation_is_allowlisted_and_https_only() {
        let short = "https://on.soundcloud.com/AbC123";
        assert_eq!(
            resolve_soundcloud_redirect_target(short, "https://soundcloud.com/artist/track?utm=1")
                .expect("direct target"),
            soundcloud("artist", "track")
        );
        assert_eq!(
            resolve_soundcloud_redirect_target(short, "/Def456").expect("relative short"),
            ParsedMusicUrl::SoundCloud {
                permalink: "https://on.soundcloud.com/Def456".to_owned(),
                short: true,
            }
        );
        assert_eq!(
            resolve_soundcloud_redirect_target(short, "/artist/track").expect("relative short"),
            ParsedMusicUrl::SoundCloud {
                permalink: "https://on.soundcloud.com/artist/track".to_owned(),
                short: true,
            }
        );
        for bad in [
            "https://evil.example/artist/track",
            "http://soundcloud.com/artist/track",
            "//evil.example/artist/track",
            "https://soundcloud.com/sets/artist",
            "https://user:pass@soundcloud.com/artist/track",
            "https://soundcloud.com:8443/artist/track",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://on.soundcloud.com.evil.example/a",
            "not a location",
            "",
        ] {
            assert!(
                resolve_soundcloud_redirect_target(short, bad).is_err(),
                "{bad}"
            );
        }
        assert_eq!(
            resolve_soundcloud_redirect_target(
                short,
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
            ),
            Err(UrlParseError::UnsupportedHost)
        );
    }

    #[test]
    fn canonical_url_and_supported_helper_agree() {
        assert_eq!(
            canonical_youtube_url("dQw4w9WgXcQ"),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        assert!(is_supported_music_url("https://youtu.be/dQw4w9WgXcQ"));
        assert!(is_supported_music_url("https://soundcloud.com/a/b"));
        assert!(!is_supported_music_url("https://example.com/a/b"));
    }
}
