//! Pure, deterministic search discovery primitives.
//!
//! This module implements cross-source normalization, duplicate matching, deterministic
//! merging, album grouping and structured quality metadata helpers. It performs no network or
//! filesystem I/O so it can be reused by the Master discovery service, the guest search adapter
//! and offline tests.
//!
//! Normalization uses an in-crate accent folding table and a Jaro-Winkler implementation
//! instead of adding new crates: the workspace dependency set is frozen for this change while
//! preserving the NFKD-style accent folding, Unicode-safe equality and 0.92 similarity threshold
//! required by the feature contract.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Minimum normalized title similarity for fuzzy duplicate matching.
pub const TITLE_SIMILARITY_MIN: f64 = 0.92;
/// Minimum normalized artist similarity for fuzzy duplicate matching.
pub const ARTIST_SIMILARITY_MIN: f64 = 0.92;
/// Fuzzy title matching requires at least this many normalized characters on both titles.
pub const SHORT_TITLE_SIMILARITY_MIN_CHARS: usize = 8;
/// Absolute duration difference always accepted when both durations are known.
pub const DURATION_MAX_DIFF_SECS: u64 = 3;
/// Relaxed absolute duration difference accepted only when within the relative tolerance too.
pub const DURATION_RELAXED_DIFF_SECS: u64 = 5;
/// Relative duration tolerance against the longer duration.
pub const DURATION_RELAXED_RATIO: f64 = 0.02;
/// Maximum number of items accepted by a quality resolution batch.
pub const QUALITY_BATCH_MAX: usize = 20;
/// Maximum concurrent provider lookups per provider for quality/artist metadata.
pub const PROVIDER_LOOKUP_CONCURRENCY: usize = 2;
/// Bitrate threshold (kbps) at or above which a lossy stream is classified as high quality.
pub const HIGH_QUALITY_BITRATE_KBPS: u32 = 160;
/// Bitrate threshold (kbps) at or above which a lossy stream is classified as medium quality.
pub const MEDIUM_QUALITY_BITRATE_KBPS: u32 = 96;

/// Structured quality tier, ordered from unknown to best for deterministic winner selection.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum QualityTier {
    /// No known quality metadata.
    #[default]
    Unknown,
    /// Low bitrate lossy stream.
    Low,
    /// Medium bitrate lossy stream (for example AAC 128 kbps).
    Medium,
    /// High bitrate lossy stream (for example Opus 160 kbps).
    High,
    /// Lossless audio (for example FLAC/ALAC/WAV).
    Lossless,
}

impl QualityTier {
    /// Stable snake_case wire representation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Lossless => "lossless",
        }
    }

    /// Parses a snake_case wire value.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "unknown" => Some(Self::Unknown),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "lossless" => Some(Self::Lossless),
            _ => None,
        }
    }
}

/// Structured quality metadata exposed to clients. It never contains stream URLs or host paths.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualityInfo {
    /// Quality tier.
    #[serde(default)]
    pub tier: QualityTier,
    /// Audio codec (for example `opus`, `aac`, `mp3`, `flac`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    /// Container or transport format (`webm`, `m4a`, `mp3`, `m3u8`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// Average or nominal bitrate in kilobits per second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    /// Transport protocol when relevant (`hls` or `progressive`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    /// Audio sample rate in hertz when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate_hz: Option<u32>,
    /// Sample bit depth in bits when reported (typically lossless formats).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<u8>,
    /// Audio channel count when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u8>,
}

impl QualityInfo {
    /// Creates a quality record with only a tier.
    #[must_use]
    pub fn with_tier(tier: QualityTier) -> Self {
        Self {
            tier,
            ..Self::default()
        }
    }
}

/// Maps a known bitrate in kbps to a lossy quality tier.
#[must_use]
pub fn bitrate_tier(bitrate_kbps: u32) -> QualityTier {
    if bitrate_kbps == 0 {
        QualityTier::Unknown
    } else if bitrate_kbps >= HIGH_QUALITY_BITRATE_KBPS {
        QualityTier::High
    } else if bitrate_kbps >= MEDIUM_QUALITY_BITRATE_KBPS {
        QualityTier::Medium
    } else {
        QualityTier::Low
    }
}

/// Extracts a normalized codec and container from a MIME type and optional container hint.
#[must_use]
pub fn mime_to_codec_container(
    mime_type: &str,
    container_hint: Option<&str>,
) -> (Option<String>, Option<String>) {
    let lower = mime_type.trim().to_ascii_lowercase();
    let mut parts = lower.split(';');
    let base = parts.next().unwrap_or_default().trim();
    let mut codec = None;
    for parameter in parts {
        let parameter = parameter.trim();
        let Some((name, value)) = parameter.split_once('=') else {
            continue;
        };
        if name.trim() != "codecs" {
            continue;
        }
        let value = value.trim().trim_matches('"').to_ascii_lowercase();
        if value.contains("opus") {
            codec = Some("opus".to_owned());
        } else if value.contains("mp4a") || value.contains("aac") {
            codec = Some("aac".to_owned());
        } else if value.contains("mpeg") || value.contains("mp3") {
            codec = Some("mp3".to_owned());
        } else if value.contains("vorbis") {
            codec = Some("vorbis".to_owned());
        } else if value.contains("flac") {
            codec = Some("flac".to_owned());
        } else if value.contains("pcm") || value.contains("lpcm") {
            codec = Some("pcm".to_owned());
        }
        if codec.is_some() {
            break;
        }
    }

    let container = match base {
        "audio/webm" | "video/webm" => Some("webm"),
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => Some("m4a"),
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        "audio/ogg" | "application/ogg" => Some("ogg"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some("wav"),
        "application/vnd.apple.mpegurl" | "audio/mpegurl" | "application/x-mpegurl" => Some("m3u8"),
        _ => None,
    }
    .map(str::to_owned)
    .or_else(|| {
        container_hint
            .map(|hint| hint.trim().to_ascii_lowercase())
            .filter(|hint| !hint.is_empty())
            .map(|hint| match hint.as_str() {
                "mp4" => "m4a".to_owned(),
                other => other.to_owned(),
            })
    });

    if codec.is_none() {
        codec = match base {
            "audio/mp4" | "audio/x-m4a" | "audio/m4a" => Some("aac".to_owned()),
            "audio/mpeg" | "audio/mp3" => Some("mp3".to_owned()),
            "audio/flac" | "audio/x-flac" => Some("flac".to_owned()),
            "audio/webm"
                if container_hint.is_some_and(|hint| hint.eq_ignore_ascii_case("webm")) =>
            {
                None
            }
            _ => None,
        };
    }

    (codec, container)
}

/// Builds a structured quality record from a MIME type, bitrate and optional protocol.
#[must_use]
pub fn quality_from_mime(
    mime_type: &str,
    bitrate_kbps: Option<u32>,
    protocol: Option<&str>,
) -> QualityInfo {
    let (codec, container) = mime_to_codec_container(mime_type, None);
    let tier = if mime_type.to_ascii_lowercase().contains("flac") {
        QualityTier::Lossless
    } else if let Some(bitrate) = bitrate_kbps {
        bitrate_tier(bitrate)
    } else {
        QualityTier::Unknown
    };
    QualityInfo {
        tier,
        codec,
        container,
        bitrate_kbps,
        protocol: protocol
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.to_ascii_lowercase()),
        ..QualityInfo::default()
    }
}

/// Classifies a local/cached file extension into structured quality metadata.
#[must_use]
pub fn quality_from_extension(extension: &str, bitrate_kbps: Option<u32>) -> Option<QualityInfo> {
    let ext = extension
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if ext.is_empty() || ext.len() > 16 {
        return None;
    }
    let (tier, codec, container) = match ext.as_str() {
        "flac" => (QualityTier::Lossless, Some("flac"), Some("flac")),
        "wav" => (QualityTier::Lossless, Some("pcm"), Some("wav")),
        "aif" | "aiff" => (QualityTier::Lossless, Some("pcm"), Some("aiff")),
        "alac" => (QualityTier::Lossless, Some("alac"), Some("m4a")),
        "mp3" => (
            bitrate_kbps.map_or(QualityTier::Unknown, bitrate_tier),
            Some("mp3"),
            Some("mp3"),
        ),
        "m4a" | "mp4" => (
            bitrate_kbps.map_or(QualityTier::Unknown, bitrate_tier),
            Some("aac"),
            Some("m4a"),
        ),
        "webm" => (
            bitrate_kbps.map_or(QualityTier::Unknown, bitrate_tier),
            Some("opus"),
            Some("webm"),
        ),
        "opus" => (
            bitrate_kbps.map_or(QualityTier::Unknown, bitrate_tier),
            Some("opus"),
            Some("ogg"),
        ),
        "ogg" => (
            bitrate_kbps.map_or(QualityTier::Unknown, bitrate_tier),
            None,
            Some("ogg"),
        ),
        _ => return None,
    };
    Some(QualityInfo {
        tier,
        codec: codec.map(str::to_owned),
        container: container.map(str::to_owned),
        bitrate_kbps: if tier == QualityTier::Lossless {
            None
        } else {
            bitrate_kbps
        },
        protocol: None,
        ..QualityInfo::default()
    })
}

/// Builds a structured quality record for a local file from its extension and probed audio
/// properties. Zero values are treated as unknown; probed properties (including bitrate for
/// lossless files) are preserved whenever present.
#[must_use]
pub fn quality_from_local_properties(
    extension: &str,
    bitrate_kbps: Option<u32>,
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    channels: Option<u8>,
) -> Option<QualityInfo> {
    let mut info = quality_from_extension(extension, bitrate_kbps)?;
    if let Some(bitrate) = bitrate_kbps.filter(|value| *value > 0) {
        info.bitrate_kbps = Some(bitrate);
    }
    info.sample_rate_hz = sample_rate_hz.filter(|value| *value > 0);
    info.bit_depth = bit_depth.filter(|value| *value > 0);
    info.channels = channels.filter(|value| *value > 0);
    Some(info)
}

/// Parses a SoundCloud transcoding preset/label and builds structured quality metadata.
#[must_use]
pub fn quality_from_transcoding(
    protocol: &str,
    mime_type: &str,
    preset: &str,
    quality_label: &str,
) -> QualityInfo {
    let bitrate =
        parse_bitrate_from_label(preset).or_else(|| parse_bitrate_from_label(quality_label));
    let mut info = quality_from_mime(mime_type, bitrate, Some(protocol));
    if info.tier == QualityTier::Unknown {
        info.tier = match quality_label.trim().to_ascii_lowercase().as_str() {
            "hq" => QualityTier::High,
            "sq" => QualityTier::Medium,
            "lq" => QualityTier::Low,
            _ => QualityTier::Unknown,
        };
    }
    info
}

fn parse_bitrate_from_label(label: &str) -> Option<u32> {
    let lower = label.trim().to_ascii_lowercase();
    let digits: String = lower
        .chars()
        .skip_while(|ch| !ch.is_ascii_digit())
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    // Labels such as `hls_aac_160` contain the number after an underscore rather than at the
    // start, so search every digit run and pick the first plausible audio bitrate.
    let mut runs = Vec::new();
    let mut current = String::new();
    for ch in lower.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    if let Ok(value) = digits.parse::<u32>()
        && (16..=1024).contains(&value)
    {
        return Some(value);
    }
    runs.into_iter()
        .filter_map(|run| run.parse::<u32>().ok())
        .find(|value| (32..=1024).contains(value))
}

/// Score used for deterministic winner and best-quality comparisons.
///
/// Ordering is quality tier first, then lossless detail (bit depth, then sample rate in Hz) for
/// lossless entries, then bitrate in kbps. Missing values compare as zero.
#[must_use]
pub fn quality_score(quality: &QualityInfo) -> (u8, u8, u32, u32) {
    let tier = match quality.tier {
        QualityTier::Unknown => 0,
        QualityTier::Low => 1,
        QualityTier::Medium => 2,
        QualityTier::High => 3,
        QualityTier::Lossless => 4,
    };
    let (bit_depth, sample_rate_hz) = if quality.tier == QualityTier::Lossless {
        (
            quality.bit_depth.unwrap_or(0),
            quality.sample_rate_hz.unwrap_or(0),
        )
    } else {
        (0, 0)
    };
    (
        tier,
        bit_depth,
        sample_rate_hz,
        quality.bitrate_kbps.unwrap_or(0),
    )
}

/// Returns the best quality from an iterator, keeping the first entry on ties.
#[must_use]
pub fn best_quality<I>(candidates: I) -> Option<QualityInfo>
where
    I: IntoIterator<Item = QualityInfo>,
{
    let mut best: Option<QualityInfo> = None;
    for quality in candidates {
        if best
            .as_ref()
            .is_none_or(|current| quality_score(&quality) > quality_score(current))
        {
            best = Some(quality);
        }
    }
    best
}

/// Normalized track identity used for cross-source matching.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalizedTrack {
    /// Normalized title key without video-title noise, featured credits or variant qualifiers.
    pub title_key: String,
    /// Normalized artist identities, primary first then featured/additional artists.
    pub artist_keys: Vec<String>,
    /// Sorted variant keys that must match exactly for two tracks to merge.
    pub variant_keys: Vec<String>,
    /// Normalized featured artist keys extracted from title/artist credits.
    pub feat_artists: Vec<String>,
}

/// Folds a single character into its lowercase accent-free representation.
fn fold_char(ch: char) -> Option<&'static str> {
    Some(match ch {
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' => "a",
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => "c",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'Ð' | 'Ď' | 'Đ' => "d",
        'ð' | 'ď' | 'đ' => "d",
        'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => "e",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => "g",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'Ĥ' | 'Ħ' => "h",
        'ĥ' | 'ħ' => "h",
        'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => "i",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'Ĵ' => "j",
        'ĵ' => "j",
        'Ķ' => "k",
        'ķ' => "k",
        'Ĺ' | 'Ļ' | 'Ľ' | 'Ŀ' | 'Ł' => "l",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'Ñ' | 'Ń' | 'Ņ' | 'Ň' => "n",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' => "o",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'Ŕ' | 'Ŗ' | 'Ř' => "r",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'Ś' | 'Ŝ' | 'Ş' | 'Š' => "s",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'Ţ' | 'Ť' | 'Ŧ' => "t",
        'ţ' | 'ť' | 'ŧ' => "t",
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => "u",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'Ŵ' => "w",
        'ŵ' => "w",
        'Ý' | 'Ŷ' | 'Ÿ' => "y",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'Ź' | 'Ż' | 'Ž' => "z",
        'ź' | 'ż' | 'ž' => "z",
        'Æ' | 'Ǽ' => "ae",
        'æ' | 'ǽ' => "ae",
        'Œ' => "oe",
        'œ' => "oe",
        'ß' | 'ẞ' => "ss",
        'Þ' => "th",
        'þ' => "th",
        'Ĳ' => "ij",
        'ĳ' => "ij",
        'Ạ' | 'Ả' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ' => {
            "a"
        }
        'ạ' | 'ả' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' => {
            "a"
        }
        'Ẹ' | 'Ẻ' | 'Ẽ' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => "e",
        'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' => "e",
        'Ỉ' | 'Ị' => "i",
        'ỉ' | 'ị' => "i",
        'Ọ' | 'Ỏ' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => {
            "o"
        }
        'ọ' | 'ỏ' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => {
            "o"
        }
        'Ụ' | 'Ủ' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => "u",
        'ụ' | 'ủ' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' => "u",
        'Ỳ' | 'Ỵ' | 'Ỷ' | 'Ỹ' => "y",
        'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => "y",
        'Ṣ' | 'Ṥ' | 'Ṧ' | 'Ṩ' => "s",
        'ṣ' | 'ṥ' | 'ṧ' | 'ṩ' => "s",
        _ => return None,
    })
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

/// Folds accents and case while keeping non-Latin scripts intact.
#[must_use]
pub fn fold_text(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if is_combining_mark(ch) {
            continue;
        }
        if let Some(folded) = fold_char(ch) {
            output.push_str(folded);
        } else {
            output.extend(ch.to_lowercase());
        }
    }
    output
}

/// Produces a normalized key from arbitrary text: accents folded, case folded, `&` mapped to
/// `and`, apostrophes removed and punctuation collapsed to single spaces.
#[must_use]
pub fn normalize_words(raw: &str) -> String {
    let folded = fold_text(raw);
    let mut output = String::with_capacity(folded.len());
    let mut pending_space = false;
    for ch in folded.chars() {
        if ch == '&' {
            output.push_str(" and ");
            pending_space = false;
            continue;
        }
        if ch == '\'' || ch == '’' || ch == '‘' {
            continue;
        }
        if ch.is_alphanumeric() {
            if pending_space && !output.is_empty() {
                output.push(' ');
            }
            pending_space = false;
            output.push(ch);
        } else if !output.is_empty() {
            pending_space = true;
        }
    }
    output.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalizes an artist/channel display name into a stable artist identity key.
#[must_use]
pub fn normalize_artist_key(raw: &str) -> String {
    let trimmed = strip_channel_suffixes(raw);
    let key = normalize_words(trimmed);
    if key.is_empty() {
        normalize_words(raw)
    } else {
        key
    }
}

fn strip_channel_suffixes(raw: &str) -> &str {
    let mut current = raw.trim();
    loop {
        let lower = current.to_ascii_lowercase();
        let stripped = if lower.ends_with("- topic") {
            let cut = current.len() - "- topic".len();
            Some(current[..cut].trim_end())
        } else if lower.ends_with(" - topic") {
            let cut = current.len() - " - topic".len();
            Some(current[..cut].trim_end())
        } else if lower.ends_with("vevo") {
            let cut = current.len() - "vevo".len();
            let candidate = current[..cut].trim_end();
            if candidate.is_empty() {
                None
            } else {
                Some(candidate)
            }
        } else {
            None
        };
        let Some(next) = stripped else {
            break;
        };
        if next == current || next.is_empty() {
            break;
        }
        current = next;
    }
    current
}

/// Splits an artist/credit list into normalized artist keys.
///
/// Separators include commas, `&`, `/`, `+`, `;`, `|`, `and`, `with`, `x`, `feat.`, `ft.` and
/// `featuring`. Common channel suffixes (`- Topic`, `VEVO`) are stripped from each segment.
fn push_artist_segment(keys: &mut Vec<String>, segment: &str) {
    let key = normalize_artist_key(segment);
    if key.is_empty()
        || matches!(
            key.as_str(),
            "feat" | "ft" | "featuring" | "with" | "and" | "x"
        )
    {
        return;
    }
    if !keys.contains(&key) {
        keys.push(key);
    }
}

fn flush_artist_word(word: &mut String, current: &mut String, keys: &mut Vec<String>) {
    if word.is_empty() {
        return;
    }
    let cleaned = word
        .trim_matches(|ch: char| !ch.is_alphanumeric())
        .to_ascii_lowercase();
    if matches!(
        cleaned.as_str(),
        "feat" | "ft" | "featuring" | "with" | "and" | "x"
    ) {
        push_artist_segment(keys, current);
        current.clear();
    } else {
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    word.clear();
}

#[must_use]
pub fn split_artists(raw: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut current = String::new();
    let mut word = String::new();
    for ch in raw.chars() {
        match ch {
            ',' | ';' | '&' | '/' | '+' | '|' | '(' | ')' => {
                flush_artist_word(&mut word, &mut current, &mut keys);
                push_artist_segment(&mut keys, &current);
                current.clear();
            }
            ch if ch.is_whitespace() => {
                flush_artist_word(&mut word, &mut current, &mut keys);
            }
            _ => word.push(ch),
        }
    }
    flush_artist_word(&mut word, &mut current, &mut keys);
    push_artist_segment(&mut keys, &current);
    keys
}

fn is_feat_keyword(word: &str) -> bool {
    matches!(
        word.trim_matches(|ch: char| !ch.is_alphanumeric())
            .to_ascii_lowercase()
            .as_str(),
        "feat" | "ft" | "featuring"
    )
}

const NOISE_PHRASES: &[&str] = &[
    "official music video",
    "official lyric video",
    "official audio",
    "official video",
    "lyric video",
    "lyrics video",
    "music video",
    "audio only",
    "video clip",
    "clip officiel",
    "visualizer",
    "visualiser",
    "official",
    "lyrics",
    "lyric",
    "remastered",
    "remaster",
    "hd",
    "hq",
    "4k",
    "m/v",
    "mv",
    "audio",
    "video",
    "clip",
];

fn words_contain_sequence(words: &[&str], sequence: &[&str]) -> bool {
    if sequence.is_empty() || sequence.len() > words.len() {
        return false;
    }
    words
        .windows(sequence.len())
        .any(|window| window == sequence)
}

fn segment_is_noise(words: &str) -> bool {
    if words.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = words.split_whitespace().collect();
    NOISE_PHRASES.iter().any(|phrase| {
        let phrase = normalize_words(phrase);
        let phrase_tokens: Vec<&str> = phrase.split_whitespace().collect();
        !phrase_tokens.is_empty() && words_contain_sequence(&tokens, &phrase_tokens)
    })
}

fn is_variant_phrase(words: &str) -> bool {
    variant_keys_from_phrase(words).is_some() || contains_variant_keyword(words)
}

fn contains_variant_keyword(words: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "remix",
        "rmx",
        "live",
        "cover",
        "instrumental",
        "karaoke",
        "acoustic",
        "radio edit",
        "extended",
        "edit",
        "sped up",
        "spedup",
        "nightcore",
        "slowed",
        "reverb",
        "bass boosted",
        "mashup",
        "medley",
        "demo",
    ];
    KEYWORDS.iter().any(|keyword| {
        let keyword = *keyword;
        if keyword.contains(' ') {
            words
                .split_whitespace()
                .collect::<Vec<_>>()
                .windows(keyword.split_whitespace().count())
                .any(|window| window.join(" ") == keyword)
        } else {
            words.split_whitespace().any(|word| word == keyword)
        }
    })
}

/// Extracts canonical variant keys from a title segment/phrase. Returns `None` when the phrase
/// contains no variant qualifier.
#[must_use]
pub fn variant_keys_from_phrase(phrase: &str) -> Option<Vec<String>> {
    let words = normalize_words(phrase);
    if words.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = words.split_whitespace().collect();
    let mut keys = BTreeSet::new();

    let contains_seq = |sequence: &[&str]| words_contain_sequence(&tokens, sequence);

    if contains_seq(&["bass", "boosted"]) {
        keys.insert("bass boosted".to_owned());
    }
    if contains_seq(&["radio", "edit"]) {
        keys.insert("radio edit".to_owned());
    } else if contains_seq(&["extended"]) {
        keys.insert("extended".to_owned());
    }
    if contains_seq(&["sped", "up"]) || contains_seq(&["spedup"]) {
        keys.insert("sped up".to_owned());
    }
    if contains_seq(&["nightcore"]) {
        keys.insert("nightcore".to_owned());
    }
    if contains_seq(&["slowed"]) {
        keys.insert("slowed".to_owned());
    }
    if contains_seq(&["reverb"]) {
        keys.insert("reverb".to_owned());
    }
    if contains_seq(&["mashup"]) {
        keys.insert("mashup".to_owned());
    }
    if contains_seq(&["medley"]) {
        keys.insert("medley".to_owned());
    }
    if contains_seq(&["demo"]) {
        keys.insert("demo".to_owned());
    }
    if contains_seq(&["live"]) {
        keys.insert("live".to_owned());
    }
    if contains_seq(&["cover"]) {
        keys.insert("cover".to_owned());
    }
    if contains_seq(&["instrumental"]) {
        keys.insert("instrumental".to_owned());
    }
    if contains_seq(&["karaoke"]) {
        keys.insert("karaoke".to_owned());
    }
    if contains_seq(&["acoustic"]) {
        keys.insert("acoustic".to_owned());
    }
    if contains_seq(&["edit"]) && !contains_seq(&["radio", "edit"]) {
        keys.insert("edit".to_owned());
    }

    let has_remix = contains_seq(&["remix"]) || contains_seq(&["rmx"]);
    if has_remix {
        let fillers = [
            "remix", "rmx", "the", "a", "an", "by", "version", "official", "edit", "mix",
        ];
        let name: Vec<&str> = tokens
            .iter()
            .copied()
            .filter(|token| !fillers.contains(token))
            .collect();
        if name.is_empty() {
            keys.insert("remix".to_owned());
        } else {
            keys.insert(format!("remix:{}", name.join(" ")));
        }
    }

    if keys.is_empty() {
        None
    } else {
        Some(keys.into_iter().collect())
    }
}

fn extract_feat_credits(segment: &str) -> Option<String> {
    let tokens: Vec<&str> = segment.split_whitespace().collect();
    for (index, token) in tokens.iter().enumerate() {
        if is_feat_keyword(token) {
            let rest = tokens[index + 1..].join(" ");
            let trimmed = rest
                .trim_start_matches(|ch: char| !ch.is_alphanumeric())
                .trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn split_bracket_segments(raw: &str) -> (Vec<String>, Vec<String>) {
    // Returns outside chunks and bracket inner contents.
    let mut outside = Vec::new();
    let mut inner = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '(' || ch == '[' {
            if !current.trim().is_empty() {
                outside.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            let close = if ch == '(' { ')' } else { ']' };
            let mut content = String::new();
            index += 1;
            let mut depth = 1usize;
            while index < chars.len() {
                let inner_ch = chars[index];
                if inner_ch == ch {
                    depth += 1;
                    content.push(inner_ch);
                } else if inner_ch == close {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    content.push(inner_ch);
                } else {
                    content.push(inner_ch);
                }
                index += 1;
            }
            if !content.trim().is_empty() {
                inner.push(content);
            }
            index += 1;
            continue;
        }
        current.push(ch);
        index += 1;
    }
    if !current.trim().is_empty() {
        outside.push(current);
    }
    (outside, inner)
}

fn parse_title(raw_title: &str) -> (String, BTreeSet<String>, Vec<String>) {
    let (outside, brackets) = split_bracket_segments(raw_title);
    let mut variants = BTreeSet::new();
    let mut feats = Vec::new();
    let mut kept_brackets = Vec::new();

    for content in brackets {
        if let Some(feat) = extract_feat_credits(&content) {
            feats.push(feat);
            continue;
        }
        let words = normalize_words(&content);
        if let Some(keys) = variant_keys_from_phrase(&content) {
            for key in keys {
                variants.insert(key);
            }
            continue;
        }
        if segment_is_noise(&words) {
            continue;
        }
        kept_brackets.push(content);
    }

    let mut clean_tokens: Vec<String> = Vec::new();
    for chunk in &outside {
        let tokens: Vec<&str> = chunk.split_whitespace().collect();
        let mut index = 0;
        let mut chunk_tokens: Vec<String> = Vec::new();
        while index < tokens.len() {
            if is_feat_keyword(tokens[index]) {
                let mut feat_tokens = Vec::new();
                index += 1;
                while index < tokens.len() && !matches!(tokens[index], "-" | "–" | "—" | "|" | "/")
                {
                    feat_tokens.push(tokens[index]);
                    index += 1;
                }
                let feat = feat_tokens
                    .join(" ")
                    .trim()
                    .trim_matches(|ch: char| !ch.is_alphanumeric())
                    .to_owned();
                if !feat.is_empty() {
                    feats.push(feat);
                }
                continue;
            }
            chunk_tokens.push(tokens[index].to_owned());
            index += 1;
        }
        clean_tokens.extend(chunk_tokens);
    }

    // Keep non-noise bracket contents as ordinary title words.
    for bracket in kept_brackets {
        clean_tokens.extend(bracket.split_whitespace().map(str::to_owned));
    }

    // Split into dash/pipe separated segments and peel trailing variant/noise segments.
    let mut segments: Vec<Vec<String>> = vec![Vec::new()];
    for token in clean_tokens {
        if matches!(token.as_str(), "-" | "–" | "—" | "|") {
            if !segments.last().is_some_and(Vec::is_empty) {
                segments.push(Vec::new());
            }
        } else {
            if let Some(last) = segments.last_mut() {
                last.push(token);
            }
        }
    }
    while segments.last().is_some_and(|segment| segment.is_empty()) {
        segments.pop();
    }
    if segments.is_empty() {
        return (String::new(), variants, feats);
    }

    let normalized_segment = |segment: &[String]| normalize_words(&segment.join(" "));
    let mut keep_segments: Vec<Vec<String>> = segments.clone();
    while keep_segments.len() > 1 {
        let Some(last) = keep_segments.last() else {
            break;
        };
        let words = normalized_segment(last);
        if words.is_empty() || segment_is_noise(&words) {
            keep_segments.pop();
            continue;
        }
        if is_variant_phrase(&words) {
            if let Some(keys) = variant_keys_from_phrase(&words) {
                for key in keys {
                    variants.insert(key);
                }
            }
            keep_segments.pop();
            continue;
        }
        break;
    }

    // Peel trailing noise and variant words from the final remaining segment.
    if let Some(last) = keep_segments.last_mut() {
        let mut changed = true;
        while changed && !last.is_empty() {
            changed = false;
            for phrase in NOISE_PHRASES {
                if remove_trailing_normalized(last, &normalize_words(phrase)) {
                    changed = true;
                    break;
                }
            }
            if changed {
                continue;
            }
            let joined = normalize_words(&last.join(" "));
            if let Some((keys, consumed)) = trailing_variant_keys(&joined) {
                let consumed_phrase = consumed.join(" ");
                if remove_trailing_normalized(last, &consumed_phrase) {
                    for key in keys {
                        variants.insert(key);
                    }
                    changed = true;
                }
            }
        }
    }

    let title_key = normalize_words(
        &keep_segments
            .iter()
            .map(|segment| segment.join(" "))
            .collect::<Vec<_>>()
            .join(" "),
    );
    let fallback = normalize_words(raw_title);
    let title_key = if title_key.is_empty() {
        fallback
    } else {
        title_key
    };
    (title_key, variants, feats)
}

fn normalized_token_words(tokens: &[String]) -> Vec<String> {
    tokens
        .iter()
        .flat_map(|token| {
            normalize_words(token)
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Removes trailing normalized words from raw tokens when they match, keeping at least one
/// meaningful token so titles are never emptied by noise/variant stripping.
fn remove_trailing_normalized(tokens: &mut Vec<String>, removed_phrase: &str) -> bool {
    let removed_words: Vec<&str> = removed_phrase.split_whitespace().collect();
    if removed_words.is_empty() {
        return false;
    }
    let mut flat: Vec<(usize, String)> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        for word in normalize_words(token).split_whitespace() {
            flat.push((index, word.to_owned()));
        }
    }
    if flat.len() <= removed_words.len() {
        return false;
    }
    let suffix_start = flat.len() - removed_words.len();
    if !flat[suffix_start..]
        .iter()
        .zip(removed_words.iter())
        .all(|((_, left), right)| left == right)
    {
        return false;
    }
    let first_index = flat[suffix_start].0;
    let mut candidate = tokens[..first_index].to_vec();
    candidate.retain(|token| !normalize_words(token).is_empty());
    if normalized_token_words(&candidate).is_empty() {
        return false;
    }
    *tokens = candidate;
    true
}

/// Returns variant keys and the trailing normalized words to consume for a trailing variant.
fn trailing_variant_keys(joined: &str) -> Option<(Vec<String>, Vec<&'static str>)> {
    let checks: &[(&'static [&'static str], &'static str)] = &[
        (&["bass", "boosted"], "bass boosted"),
        (&["radio", "edit"], "radio edit"),
        (&["sped", "up"], "sped up"),
        (&["spedup"], "sped up"),
        (&["extended", "edit"], "extended"),
        (&["extended", "version"], "extended"),
        (&["extended"], "extended"),
        (&["nightcore"], "nightcore"),
        (&["slowed"], "slowed"),
        (&["reverb"], "reverb"),
        (&["mashup"], "mashup"),
        (&["medley"], "medley"),
        (&["demo"], "demo"),
        (&["acoustic"], "acoustic"),
        (&["instrumental"], "instrumental"),
        (&["karaoke"], "karaoke"),
        (&["cover"], "cover"),
        (&["live"], "live"),
        (&["rmx"], "remix"),
        (&["remix"], "remix"),
        (&["edit"], "edit"),
    ];
    let words: Vec<&str> = joined.split_whitespace().collect();
    for (sequence, canonical) in checks {
        if words.len() < sequence.len() {
            continue;
        }
        let suffix = &words[words.len() - sequence.len()..];
        if suffix == *sequence {
            let mut keys = vec![(*canonical).to_owned()];
            if *canonical == "remix" {
                // Include the immediately preceding token as the remix name when available.
                let name_index = words.len().saturating_sub(sequence.len() + 1);
                if words.len() > sequence.len() + 1 {
                    let candidate = words[name_index];
                    if !matches!(
                        candidate,
                        "the" | "a" | "an" | "song" | "track" | "official" | "video"
                    ) {
                        keys = vec![format!("remix:{candidate}")];
                    }
                }
            }
            return Some((keys, (*sequence).to_vec()));
        }
    }
    None
}

/// Normalizes a title and artist into a [`NormalizedTrack`].
#[must_use]
pub fn normalize_track(title: &str, artist: Option<&str>) -> NormalizedTrack {
    let (title_key, variant_set, title_feats) = parse_title(title);
    let mut artist_keys: Vec<String> = Vec::new();
    if let Some(artist) = artist {
        for key in split_artists(artist) {
            if !artist_keys.contains(&key) {
                artist_keys.push(key);
            }
        }
    }
    let mut featured_keys = Vec::new();
    for credits in title_feats {
        for key in split_artists(&credits) {
            if !featured_keys.contains(&key) {
                featured_keys.push(key.clone());
            }
            if !artist_keys.contains(&key) {
                artist_keys.push(key);
            }
        }
    }
    // Additional artists from the explicit artist list after the first are featured credits.
    for key in artist_keys.iter().skip(1) {
        if !featured_keys.contains(key) {
            featured_keys.push(key.clone());
        }
    }
    NormalizedTrack {
        title_key,
        artist_keys,
        variant_keys: variant_set.into_iter().collect(),
        feat_artists: featured_keys,
    }
}

/// Computes Jaro similarity in `0.0..=1.0`.
fn jaro_similarity(left: &[char], right: &[char]) -> f64 {
    if left.is_empty() && right.is_empty() {
        return 1.0;
    }
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    if left == right {
        return 1.0;
    }
    let match_distance = (left.len().max(right.len()) / 2).saturating_sub(1);
    let mut left_matches = vec![false; left.len()];
    let mut right_matches = vec![false; right.len()];
    let mut matches = 0_usize;
    for (i, left_char) in left.iter().enumerate() {
        let start = i.saturating_sub(match_distance);
        let end = (i + match_distance + 1).min(right.len());
        for j in start..end {
            if right_matches[j] || left_char != &right[j] {
                continue;
            }
            left_matches[i] = true;
            right_matches[j] = true;
            matches += 1;
            break;
        }
    }
    if matches == 0 {
        return 0.0;
    }
    let mut transpositions = 0_usize;
    let mut right_index = 0_usize;
    for (i, matched) in left_matches.iter().enumerate() {
        if !matched {
            continue;
        }
        while right_index < right.len() && !right_matches[right_index] {
            right_index += 1;
        }
        if right_index < right.len() && left[i] != right[right_index] {
            transpositions += 1;
        }
        right_index += 1;
    }
    let matches_f = matches as f64;
    let transpositions_f = (transpositions / 2) as f64;
    (matches_f / left.len() as f64
        + matches_f / right.len() as f64
        + (matches_f - transpositions_f) / matches_f)
        / 3.0
}

/// Computes Jaro-Winkler similarity in `0.0..=1.0` using a maximum prefix of four characters.
#[must_use]
pub fn jaro_winkler(left: &str, right: &str) -> f64 {
    if left == right {
        return if left.is_empty() { 0.0 } else { 1.0 };
    }
    let left_chars: Vec<char> = left.chars().collect();
    let right_chars: Vec<char> = right.chars().collect();
    let jaro = jaro_similarity(&left_chars, &right_chars);
    if jaro <= 0.7 {
        return jaro;
    }
    let prefix = left_chars
        .iter()
        .zip(right_chars.iter())
        .take(4)
        .take_while(|(a, b)| a == b)
        .count() as f64;
    jaro + prefix * 0.1 * (1.0 - jaro)
}

/// Returns whether two known durations are compatible per the merge contract.
#[must_use]
pub fn durations_compatible(left: u64, right: u64) -> bool {
    let difference = left.abs_diff(right);
    if difference <= DURATION_MAX_DIFF_SECS {
        return true;
    }
    if difference > DURATION_RELAXED_DIFF_SECS {
        return false;
    }
    let longer = left.max(right) as f64;
    difference as f64 <= longer * DURATION_RELAXED_RATIO
}

fn artist_sets_equal(left: &[String], right: &[String]) -> bool {
    !left.is_empty()
        && !right.is_empty()
        && left.iter().all(|key| right.contains(key))
        && right.iter().all(|key| left.contains(key))
}

fn artist_sets_subset(left: &[String], right: &[String]) -> bool {
    !left.is_empty()
        && !right.is_empty()
        && (left.iter().all(|key| right.contains(key))
            || right.iter().all(|key| left.contains(key)))
}

fn artist_identity_matches(
    left: &NormalizedTrack,
    right: &NormalizedTrack,
    allow_fuzzy: bool,
) -> bool {
    if left.artist_keys.is_empty() || right.artist_keys.is_empty() {
        return false;
    }
    let left_primary = left
        .artist_keys
        .first()
        .map(String::as_str)
        .unwrap_or_default();
    let right_primary = right
        .artist_keys
        .first()
        .map(String::as_str)
        .unwrap_or_default();
    if left_primary == right_primary && !left_primary.is_empty() {
        return true;
    }
    if artist_sets_equal(&left.artist_keys, &right.artist_keys) {
        return true;
    }
    if allow_fuzzy && artist_sets_subset(&left.artist_keys, &right.artist_keys) {
        return true;
    }
    if allow_fuzzy
        && !left_primary.is_empty()
        && !right_primary.is_empty()
        && jaro_winkler(left_primary, right_primary) >= ARTIST_SIMILARITY_MIN
    {
        return true;
    }
    false
}

/// Returns whether two normalized tracks represent the same track version with compatible
/// durations and artist identity.
#[must_use]
pub fn tracks_match(
    left: &NormalizedTrack,
    left_duration_secs: Option<u64>,
    right: &NormalizedTrack,
    right_duration_secs: Option<u64>,
) -> bool {
    if left.title_key.is_empty() || right.title_key.is_empty() {
        return false;
    }
    if left.variant_keys != right.variant_keys {
        return false;
    }
    let exact_title = left.title_key == right.title_key;
    match (left_duration_secs, right_duration_secs) {
        (Some(left_duration), Some(right_duration)) => {
            if !durations_compatible(left_duration, right_duration) {
                return false;
            }
            if !artist_identity_matches(left, right, true) {
                return false;
            }
            if exact_title {
                return true;
            }
            if left.title_key.chars().count() < SHORT_TITLE_SIMILARITY_MIN_CHARS
                || right.title_key.chars().count() < SHORT_TITLE_SIMILARITY_MIN_CHARS
            {
                return false;
            }
            jaro_winkler(&left.title_key, &right.title_key) >= TITLE_SIMILARITY_MIN
        }
        _ => {
            // Missing duration metadata only merges exact strong title + artist + variant matches.
            exact_title && artist_identity_matches(left, right, false)
        }
    }
}

/// Stable merge identity for a normalized title/artist/variant version.
#[must_use]
pub fn merge_key_for(track: &NormalizedTrack) -> String {
    let primary_artist = track
        .artist_keys
        .first()
        .map(String::as_str)
        .unwrap_or_default();
    let variants = track.variant_keys.join(",");
    let signature = format!(
        "v1\x1f{}\x1f{}\x1f{}",
        track.title_key, primary_artist, variants
    );
    let digest = Sha256::digest(signature.as_bytes());
    hex::encode(&digest[..16])
}

/// Candidate input for deterministic cross-source merging.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeCandidate {
    /// Provider identifier (`youtube`, `soundcloud`, `local`, ...).
    pub provider: String,
    /// Provider-specific source id.
    pub source_id: String,
    /// Display title.
    pub title: String,
    /// Canonical display artist, when known.
    pub artist: Option<String>,
    /// Duration in whole seconds, when known.
    pub duration_secs: Option<u64>,
    /// Canonical webpage URL when provided by the provider (never exposed in quality metadata).
    pub url: Option<String>,
    /// Same-origin or provider thumbnail URL when known.
    pub thumbnail_url: Option<String>,
    /// Whether host-verified cached audio exists.
    pub cached: bool,
    /// Host-verified availability origin (`cache` or `folder`).
    pub origin: Option<String>,
    /// Whether the candidate comes from the local collection.
    pub local: bool,
    /// Structured album metadata when provider/host metadata actually supplied it.
    pub album: Option<String>,
    /// Optional album artist metadata.
    pub album_artist: Option<String>,
    /// Optional track number metadata.
    pub track_number: Option<u32>,
    /// Optional release year metadata.
    pub year: Option<u32>,
    /// Immediate quality hint, when free metadata is available.
    pub quality: Option<QualityInfo>,
    /// Stable original interleaved provider order used for deterministic tie-breaking.
    pub order: u64,
}

impl MergeCandidate {
    /// Builds a minimal candidate; quality/album/availability fields can be filled by the caller.
    #[must_use]
    pub fn new(
        provider: impl Into<String>,
        source_id: impl Into<String>,
        title: impl Into<String>,
        order: u64,
    ) -> Self {
        Self {
            provider: provider.into(),
            source_id: source_id.into(),
            title: title.into(),
            artist: None,
            duration_secs: None,
            url: None,
            thumbnail_url: None,
            cached: false,
            origin: None,
            local: false,
            album: None,
            album_artist: None,
            track_number: None,
            year: None,
            quality: None,
            order,
        }
    }
}

/// One merged source alternative retained for transparency and provider filtering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergedSource {
    /// Provider identifier.
    pub provider: String,
    /// Provider-specific source id.
    pub source_id: String,
    /// Host-verified cached state.
    pub cached: bool,
    /// Host-verified origin (`cache` or `folder`).
    pub origin: Option<String>,
    /// Best known quality for this source.
    pub quality: Option<QualityInfo>,
    /// Whether this source is local-only.
    pub local: bool,
}

/// Deterministically merged search result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergedResult {
    /// Stable canonical merge key.
    pub merge_key: String,
    /// Winning provider id.
    pub provider: String,
    /// Winning provider source id.
    pub source_id: String,
    /// Winning display title.
    pub title: String,
    /// Display artist.
    pub artist: Option<String>,
    /// Duration in seconds.
    pub duration_secs: Option<u64>,
    /// Canonical webpage URL when available.
    pub url: Option<String>,
    /// Thumbnail URL or same-origin proxy path.
    pub thumbnail_url: Option<String>,
    /// Host-verified cached state of the winning source.
    pub cached: bool,
    /// Host-verified origin (`cache` or `folder`).
    pub origin: Option<String>,
    /// Whether the winning source is local-only.
    pub local: bool,
    /// Album metadata when provided.
    pub album: Option<String>,
    /// Album artist metadata when provided.
    pub album_artist: Option<String>,
    /// Track number metadata when provided.
    pub track_number: Option<u32>,
    /// Release year metadata when provided.
    pub year: Option<u32>,
    /// Best known quality across all merged candidates.
    pub quality: Option<QualityInfo>,
    /// All merged source references.
    pub sources: Vec<MergedSource>,
    /// Normalized identity of the winning candidate.
    pub normalized: NormalizedTrack,
    candidates: Vec<MergeCandidate>,
}

impl MergedResult {
    /// Returns the original candidates merged into this row.
    #[must_use]
    pub fn candidates(&self) -> &[MergeCandidate] {
        &self.candidates
    }
}

fn prefer_candidate(left: &MergeCandidate, right: &MergeCandidate) -> std::cmp::Ordering {
    // Lower ordering value sorts first (is the winner).
    right
        .cached
        .cmp(&left.cached)
        .then_with(|| {
            let left_score = left
                .quality
                .as_ref()
                .map(quality_score)
                .unwrap_or((0, 0, 0, 0));
            let right_score = right
                .quality
                .as_ref()
                .map(quality_score)
                .unwrap_or((0, 0, 0, 0));
            right_score.cmp(&left_score)
        })
        .then_with(|| left.order.cmp(&right.order))
        .then_with(|| left.provider.cmp(&right.provider))
        .then_with(|| left.source_id.cmp(&right.source_id))
}

fn recompute_merged(candidates: &[MergeCandidate]) -> Option<MergedResult> {
    if candidates.is_empty() {
        return None;
    }
    let mut sorted: Vec<&MergeCandidate> = candidates.iter().collect();
    sorted.sort_by(|left, right| prefer_candidate(left, right));
    let winner = *sorted.first()?;
    let normalized = normalize_track(&winner.title, winner.artist.as_deref());

    let first_text = |pick: fn(&MergeCandidate) -> Option<&str>| -> Option<String> {
        sorted
            .iter()
            .filter_map(|candidate| pick(candidate))
            .map(str::trim)
            .find(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let first_u32 = |pick: fn(&MergeCandidate) -> Option<u32>| -> Option<u32> {
        sorted.iter().find_map(|candidate| pick(candidate))
    };
    let first_u64 = |pick: fn(&MergeCandidate) -> Option<u64>| -> Option<u64> {
        sorted.iter().find_map(|candidate| pick(candidate))
    };

    let quality = best_quality(
        sorted
            .iter()
            .filter_map(|candidate| candidate.quality.clone())
            .chain(winner.quality.clone()),
    );
    let mut seen_sources = BTreeSet::new();
    let mut source_entries: Vec<&MergeCandidate> = candidates.iter().collect();
    source_entries.sort_by(|left, right| {
        left.order
            .cmp(&right.order)
            .then_with(|| left.provider.cmp(&right.provider))
            .then_with(|| left.source_id.cmp(&right.source_id))
    });
    let mut sources = Vec::new();
    for candidate in source_entries {
        let key = format!("{}:{}", candidate.provider, candidate.source_id);
        if !seen_sources.insert(key) {
            continue;
        }
        sources.push(MergedSource {
            provider: candidate.provider.clone(),
            source_id: candidate.source_id.clone(),
            cached: candidate.cached,
            origin: candidate.origin.clone(),
            quality: candidate.quality.clone(),
            local: candidate.local,
        });
    }

    let cached = winner.cached;
    let origin = winner.origin.clone().or_else(|| {
        if cached {
            Some("cache".to_owned())
        } else if winner.local || winner.provider.eq_ignore_ascii_case("local") {
            Some("folder".to_owned())
        } else {
            None
        }
    });
    Some(MergedResult {
        merge_key: merge_key_for(&normalized),
        provider: winner.provider.clone(),
        source_id: winner.source_id.clone(),
        title: winner.title.clone(),
        artist: first_text(|candidate| candidate.artist.as_deref()),
        duration_secs: winner
            .duration_secs
            .or_else(|| first_u64(|candidate| candidate.duration_secs)),
        url: first_text(|candidate| candidate.url.as_deref()),
        thumbnail_url: first_text(|candidate| candidate.thumbnail_url.as_deref()),
        cached,
        origin,
        local: winner.local || winner.provider.eq_ignore_ascii_case("local"),
        album: first_text(|candidate| candidate.album.as_deref()),
        album_artist: first_text(|candidate| candidate.album_artist.as_deref()),
        track_number: first_u32(|candidate| candidate.track_number),
        year: first_u32(|candidate| candidate.year),
        quality,
        sources,
        normalized,
        candidates: candidates.to_vec(),
    })
}

/// Builds deterministically merged results from candidates in display order.
///
/// Candidates with `local == true` (or provider `local`) never merge with other sources.
#[must_use]
pub fn build_merged_result(candidates: &[MergeCandidate]) -> Vec<MergedResult> {
    let mut seen_source_ids = BTreeSet::new();
    let mut groups: Vec<(NormalizedTrack, Option<u64>, Vec<MergeCandidate>)> = Vec::new();

    for candidate in candidates {
        let source_key = format!("{}:{}", candidate.provider, candidate.source_id);
        if !seen_source_ids.insert(source_key) {
            continue;
        }
        let normalized = normalize_track(&candidate.title, candidate.artist.as_deref());
        let local = candidate.local || candidate.provider.eq_ignore_ascii_case("local");
        if !local
            && let Some((_, _, members)) = groups.iter_mut().find(|group| {
                let group_local = group.2.first().is_some_and(|member| {
                    member.local || member.provider.eq_ignore_ascii_case("local")
                });
                !group_local
                    && tracks_match(&group.0, group.1, &normalized, candidate.duration_secs)
            })
        {
            members.push(candidate.clone());
            continue;
        }
        groups.push((normalized, candidate.duration_secs, vec![candidate.clone()]));
    }

    groups
        .into_iter()
        .filter_map(|(_, _, members)| recompute_merged(&members))
        .collect()
}

/// Attempts to merge `incoming` into an existing merged result.
///
/// Returns `true` when it merged (mutating `existing` with the deterministically recomputed
/// winner and source list) and `false` when the candidates do not match or are local-only.
pub fn merge_candidate(existing: &mut MergedResult, incoming: &MergeCandidate) -> bool {
    let local_existing = existing.local || existing.provider.eq_ignore_ascii_case("local");
    let local_incoming = incoming.local || incoming.provider.eq_ignore_ascii_case("local");
    if local_existing || local_incoming {
        return false;
    }
    if existing.candidates.iter().any(|candidate| {
        candidate.provider == incoming.provider && candidate.source_id == incoming.source_id
    }) {
        return false;
    }
    let existing_normalized = normalize_track(&existing.title, existing.artist.as_deref());
    let incoming_normalized = normalize_track(&incoming.title, incoming.artist.as_deref());
    if !tracks_match(
        &existing_normalized,
        existing.duration_secs,
        &incoming_normalized,
        incoming.duration_secs,
    ) {
        return false;
    }
    let mut candidates = existing.candidates.clone();
    candidates.push(incoming.clone());
    if let Some(updated) = recompute_merged(&candidates) {
        *existing = updated;
        true
    } else {
        false
    }
}

/// Returns whether an artist string satisfies an explicit artist filter.
#[must_use]
pub fn artist_matches(filter: &str, artist: &str) -> bool {
    let filter_keys = split_artists(filter);
    let artist_keys = split_artists(artist);
    if filter_keys.is_empty() || artist_keys.is_empty() {
        return false;
    }
    filter_keys.iter().any(|filter_key| {
        artist_keys.iter().any(|artist_key| {
            filter_key == artist_key
                || jaro_winkler(filter_key, artist_key) >= ARTIST_SIMILARITY_MIN
        })
    })
}

/// One entry in an album-grouped presentation list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AlbumGroupEntry {
    /// An ungrouped result at this index in the input slice.
    Track(usize),
    /// A metadata-backed album group positioned at its first result.
    Album(AlbumGroup),
}

/// Presentation group for results sharing a non-empty normalized album and primary artist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlbumGroup {
    /// Stable normalized grouping key.
    pub key: String,
    /// Display album title from the first matching result.
    pub album: String,
    /// Album artist when available.
    pub album_artist: Option<String>,
    /// Artwork URL/path from the first matching result with one.
    pub artwork_url: Option<String>,
    /// Result indices in original order.
    pub track_indices: Vec<usize>,
}

/// Computes the metadata-only album group key for an album and primary artist.
#[must_use]
pub fn album_group_key(album: Option<&str>, primary_artist: Option<&str>) -> Option<String> {
    let album = album?.trim();
    let artist = primary_artist?.trim();
    if album.is_empty() || artist.is_empty() {
        return None;
    }
    let album_key = normalize_words(album);
    let artist_keys = split_artists(artist);
    let artist_key = artist_keys.first()?;
    if album_key.is_empty() || artist_key.is_empty() {
        return None;
    }
    Some(format!("{album_key}\u{1f}{artist_key}"))
}

/// Groups results by non-empty album and primary artist when at least two results share them.
///
/// Only structured album metadata participates; missing metadata never groups or invents albums.
/// Input order is preserved and single-track albums stay ordinary entries.
#[must_use]
pub fn group_albums(results: &[MergedResult]) -> Vec<AlbumGroupEntry> {
    let keys: Vec<Option<String>> = results
        .iter()
        .map(|result| {
            album_group_key(
                result.album.as_deref(),
                result.album_artist.as_deref().or(result.artist.as_deref()),
            )
        })
        .collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for key in keys.iter().flatten() {
        *counts.entry(key.as_str()).or_default() += 1;
    }
    let mut emitted = BTreeSet::new();
    let mut entries = Vec::new();
    for (index, key) in keys.iter().enumerate() {
        let Some(key) = key.as_deref() else {
            entries.push(AlbumGroupEntry::Track(index));
            continue;
        };
        if counts.get(key).copied().unwrap_or(0) < 2 {
            entries.push(AlbumGroupEntry::Track(index));
            continue;
        }
        if !emitted.insert(key.to_owned()) {
            continue;
        }
        let track_indices: Vec<usize> = keys
            .iter()
            .enumerate()
            .filter_map(|(other_index, other_key)| {
                (other_key.as_deref() == Some(key)).then_some(other_index)
            })
            .collect();
        let first = &results[track_indices[0]];
        let artwork_url = track_indices
            .iter()
            .find_map(|result_index| results[*result_index].thumbnail_url.clone());
        entries.push(AlbumGroupEntry::Album(AlbumGroup {
            key: key.to_owned(),
            album: first.album.clone().unwrap_or_default(),
            album_artist: first.album_artist.clone().or_else(|| first.artist.clone()),
            artwork_url,
            track_indices,
        }));
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(
        provider: &str,
        source_id: &str,
        title: &str,
        artist: Option<&str>,
        duration: Option<u64>,
        order: u64,
    ) -> MergeCandidate {
        let mut candidate = MergeCandidate::new(provider, source_id, title, order);
        candidate.artist = artist.map(str::to_owned);
        candidate.duration_secs = duration;
        candidate
    }

    #[test]
    fn normalizes_accents_case_ampersand_and_non_latin() {
        let accented = normalize_track("Déjà Vu (Official Video)", Some("Beyoncé"));
        assert_eq!(accented.title_key, "deja vu");
        assert_eq!(accented.artist_keys, vec!["beyonce".to_owned()]);

        let amp = normalize_track("Rock & Roll", Some("Simon & Garfunkel"));
        let and = normalize_track("Rock and Roll", Some("Simon and Garfunkel"));
        assert_eq!(amp.title_key, "rock and roll");
        assert_eq!(amp.title_key, and.title_key);
        assert_eq!(
            amp.artist_keys,
            vec!["simon".to_owned(), "garfunkel".to_owned()]
        );

        let non_latin = normalize_track("夜に駆ける", Some("YOASOBI"));
        assert_eq!(non_latin.title_key, "夜に駆ける");
        assert_eq!(non_latin.artist_keys, vec!["yoasobi".to_owned()]);

        let decomposed = normalize_words("e\u{0301}clair");
        assert_eq!(decomposed, "eclair");
    }

    #[test]
    fn strips_video_noise_and_extracts_featured_artists() {
        let noisy = normalize_track(
            "Song Name (Official Music Video) [HD] (feat. Guest Artist)",
            Some("Channel - Topic"),
        );
        assert_eq!(noisy.title_key, "song name");
        assert_eq!(
            noisy.artist_keys,
            vec!["channel".to_owned(), "guest artist".to_owned()]
        );
        assert_eq!(noisy.feat_artists, vec!["guest artist".to_owned()]);

        let trailing = normalize_track("Other Song - Lyrics Video", Some("ArtistVEVO"));
        assert_eq!(trailing.title_key, "other song");
        assert_eq!(trailing.artist_keys, vec!["artist".to_owned()]);

        let unbracketed = normalize_track("Track feat. Someone", Some("Primary"));
        assert_eq!(unbracketed.title_key, "track");
        assert!(unbracketed.artist_keys.contains(&"someone".to_owned()));
    }

    #[test]
    fn preserves_variant_qualifiers_and_separates_versions() {
        for (left, right) in [
            ("Song", "Song (Tiesto Remix)"),
            ("Song", "Song - Live"),
            ("Song", "Song (Acoustic)"),
            ("Song", "Song (Cover)"),
            ("Song", "Song (Instrumental)"),
            ("Song", "Song (Sped Up)"),
            ("Song", "Song (Nightcore)"),
            ("Song", "Song (Demo)"),
        ] {
            let left_norm = normalize_track(left, Some("Artist"));
            let right_norm = normalize_track(right, Some("Artist"));
            assert_ne!(
                left_norm.variant_keys, right_norm.variant_keys,
                "{left} vs {right}"
            );
            assert!(!tracks_match(&left_norm, Some(180), &right_norm, Some(180)));
        }
        let remix_a = normalize_track("Song (Tiesto Remix)", Some("Artist"));
        let remix_b = normalize_track("Song (Armin Remix)", Some("Artist"));
        assert_ne!(remix_a.variant_keys, remix_b.variant_keys);
        assert!(!tracks_match(&remix_a, Some(180), &remix_b, Some(180)));
        let remastered = normalize_track("Song (Remastered 2011)", Some("Artist"));
        let studio = normalize_track("Song", Some("Artist"));
        assert_eq!(remastered.variant_keys, Vec::<String>::new());
        assert_eq!(remastered.title_key, studio.title_key);
        assert!(tracks_match(&studio, Some(180), &remastered, Some(180)));
    }

    #[test]
    fn similarity_and_duration_boundaries_follow_contract() {
        assert!(jaro_winkler("martha", "marhta") > 0.94);
        assert!(jaro_winkler("same", "same") > 0.999);
        assert_eq!(jaro_winkler("", ""), 0.0);

        let a = normalize_track("Bohemian Rhapsody", Some("Queen"));
        let b = normalize_track("Bohemian Rhapsodi", Some("Queen"));
        assert!(tracks_match(&a, Some(355), &b, Some(356)));
        assert!(durations_compatible(100, 103));
        assert!(!durations_compatible(100, 105));
        assert!(durations_compatible(300, 304));
        assert!(!durations_compatible(100, 104));
        assert!(!durations_compatible(100, 106));

        // Short titles only match exactly, not fuzzily.
        let short_a = normalize_track("abc", Some("Artist"));
        let short_b = normalize_track("abd", Some("Artist"));
        assert!(!tracks_match(&short_a, Some(100), &short_b, Some(100)));

        // Missing duration allows only exact title + artist + variant matches.
        assert!(tracks_match(&a, None, &a, Some(355)));
        assert!(!tracks_match(&a, None, &b, Some(356)));
        // Missing artist never merges.
        let no_artist = normalize_track("Bohemian Rhapsody", None);
        assert!(!tracks_match(&a, Some(355), &no_artist, Some(355)));

        // Different variants and clearly different durations stay separate.
        let live = normalize_track("Bohemian Rhapsody (Live)", Some("Queen"));
        assert!(!tracks_match(&a, Some(355), &live, Some(355)));
        let other_duration = normalize_track("Bohemian Rhapsody", Some("Queen"));
        assert!(!tracks_match(&a, Some(355), &other_duration, Some(400)));
    }

    #[test]
    fn artist_matching_handles_suffixes_accents_and_featured_credits() {
        assert!(artist_matches("Beyoncé", "Beyonce - Topic"));
        assert!(artist_matches("Artist", "ArtistVEVO"));
        assert!(artist_matches("Artist", "Artist feat. Guest"));
        assert!(artist_matches("Daft Punk", "daft punk"));
        assert!(!artist_matches("Artist", "Different Artist"));
        assert!(artist_matches("Café Tacvba", "Cafe Tacvba"));
    }

    #[test]
    fn merge_is_deterministic_and_prefers_cached_then_quality_then_order() {
        let mut yt = candidate(
            "youtube",
            "yt1",
            "Déjà Vu (Official Video)",
            Some("Artist - Topic"),
            Some(200),
            0,
        );
        let mut sc = candidate("soundcloud", "sc1", "Deja Vu", Some("Artist"), Some(201), 1);
        sc.quality = Some(QualityInfo {
            tier: QualityTier::High,
            codec: Some("aac".to_owned()),
            container: Some("m4a".to_owned()),
            bitrate_kbps: Some(160),
            protocol: Some("hls".to_owned()),
            ..QualityInfo::default()
        });
        let merged = build_merged_result(&[yt.clone(), sc.clone()]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].provider, "soundcloud");
        assert_eq!(merged[0].sources.len(), 2);
        assert_eq!(
            merged[0]
                .quality
                .as_ref()
                .and_then(|quality| quality.bitrate_kbps),
            Some(160)
        );

        // Cached wins over quality and order.
        yt.cached = true;
        yt.origin = Some("cache".to_owned());
        let merged_cached = build_merged_result(&[sc.clone(), yt.clone()]);
        assert_eq!(merged_cached.len(), 1);
        assert_eq!(merged_cached[0].provider, "youtube");
        assert!(merged_cached[0].cached);
        assert_eq!(merged_cached[0].origin.as_deref(), Some("cache"));

        // Equal cached/quality falls back to original interleaved order deterministically.
        let first = candidate("youtube", "a", "Same Song", Some("Artist"), Some(120), 5);
        let second = candidate("soundcloud", "b", "Same Song", Some("Artist"), Some(121), 2);
        let forward = build_merged_result(&[first.clone(), second.clone()]);
        let reverse = build_merged_result(&[second, first]);
        assert_eq!(forward[0].provider, "soundcloud");
        assert_eq!(forward[0].provider, reverse[0].provider);
        assert_eq!(forward[0].source_id, reverse[0].source_id);
        assert_eq!(forward[0].merge_key, reverse[0].merge_key);

        // merge_candidate matches build_merged_result behaviour.
        let mut existing = build_merged_result(&[candidate(
            "youtube",
            "a1",
            "Song One",
            Some("Artist"),
            Some(120),
            0,
        )])
        .remove(0);
        let incoming = candidate("soundcloud", "b1", "Song One", Some("Artist"), Some(121), 1);
        assert!(merge_candidate(&mut existing, &incoming));
        assert_eq!(existing.sources.len(), 2);
        assert!(!merge_candidate(&mut existing, &incoming));
    }

    #[test]
    fn local_tracks_never_merge_with_provider_results() {
        let mut local = candidate("local", "local1", "Song", Some("Artist"), Some(120), 0);
        local.local = true;
        local.origin = Some("folder".to_owned());
        let provider = candidate("youtube", "yt1", "Song", Some("Artist"), Some(120), 1);
        let merged = build_merged_result(&[local, provider]);
        assert_eq!(merged.len(), 2);
        assert!(merged[0].local);
        assert!(!merged[1].local);
    }

    #[test]
    fn album_grouping_requires_metadata_and_at_least_two_tracks() {
        let mut first = candidate("youtube", "1", "A1", Some("Artist"), Some(100), 0);
        first.album = Some("Album One".to_owned());
        first.album_artist = Some("Artist".to_owned());
        let mut second = candidate("soundcloud", "2", "A2", Some("Artist"), Some(100), 1);
        second.album = Some("album one".to_owned());
        let mut single = candidate("youtube", "3", "B1", Some("Artist"), Some(100), 2);
        single.album = Some("Singleton".to_owned());
        let no_album = candidate("youtube", "4", "C1", Some("Artist"), Some(100), 3);
        let results = build_merged_result(&[first, second, single, no_album]);
        let grouped = group_albums(&results);
        assert!(
            matches!(grouped[0], AlbumGroupEntry::Album(ref group) if group.track_indices == vec![0, 1])
        );
        assert_eq!(grouped.len(), 3);
        assert!(matches!(grouped[1], AlbumGroupEntry::Track(2)));
        assert!(matches!(grouped[2], AlbumGroupEntry::Track(3)));

        let mut different_artist = candidate("youtube", "5", "A3", Some("Other"), Some(100), 4);
        different_artist.album = Some("Album One".to_owned());
        let no_groups = build_merged_result(&[{
            let mut a = candidate("youtube", "6", "A4", Some("Artist"), Some(100), 5);
            a.album = Some("Album One".to_owned());
            a
        }]);
        let grouped = group_albums(&no_groups);
        assert!(matches!(grouped[0], AlbumGroupEntry::Track(0)));
        let _ = different_artist;
    }

    #[test]
    fn quality_classification_and_best_selection() {
        assert_eq!(bitrate_tier(320), QualityTier::High);
        assert_eq!(bitrate_tier(160), QualityTier::High);
        assert_eq!(bitrate_tier(128), QualityTier::Medium);
        assert_eq!(bitrate_tier(64), QualityTier::Low);
        assert_eq!(bitrate_tier(0), QualityTier::Unknown);

        let (codec, container) = mime_to_codec_container("audio/mp4; codecs=\"mp4a.40.2\"", None);
        assert_eq!(codec.as_deref(), Some("aac"));
        assert_eq!(container.as_deref(), Some("m4a"));
        let (codec, container) = mime_to_codec_container("audio/webm; codecs=opus", None);
        assert_eq!(codec.as_deref(), Some("opus"));
        assert_eq!(container.as_deref(), Some("webm"));

        let soundcloud = quality_from_transcoding(
            "hls",
            "audio/mp4; codecs=\"mp4a.40.2\"",
            "hls_aac_160",
            "hq",
        );
        assert_eq!(soundcloud.tier, QualityTier::High);
        assert_eq!(soundcloud.codec.as_deref(), Some("aac"));
        assert_eq!(soundcloud.container.as_deref(), Some("m4a"));
        assert_eq!(soundcloud.bitrate_kbps, Some(160));
        assert_eq!(soundcloud.protocol.as_deref(), Some("hls"));

        let flac = quality_from_extension("flac", None).expect("flac");
        assert_eq!(flac.tier, QualityTier::Lossless);
        let mp3 = quality_from_extension(".mp3", None).expect("mp3");
        assert_eq!(mp3.tier, QualityTier::Unknown);
        assert_eq!(mp3.codec.as_deref(), Some("mp3"));

        let best = best_quality([
            QualityInfo::with_tier(QualityTier::Low),
            flac.clone(),
            soundcloud,
        ])
        .expect("best");
        assert_eq!(best.tier, QualityTier::Lossless);
        assert_eq!(best.container.as_deref(), Some("flac"));

        let serialized = serde_json::to_string(&flac).expect("serialize quality");
        assert!(serialized.contains("\"tier\":\"lossless\""));
        assert!(!serialized.contains("http"));
        assert!(!serialized.contains("sample_rate_hz"));
        assert!(!serialized.contains("bit_depth"));
        assert!(!serialized.contains("channels"));
    }

    #[test]
    fn quality_ranking_prefers_tier_then_lossless_detail_then_bitrate() {
        let cd = QualityInfo {
            tier: QualityTier::Lossless,
            container: Some("flac".to_owned()),
            bit_depth: Some(16),
            sample_rate_hz: Some(44_100),
            bitrate_kbps: Some(900),
            ..QualityInfo::default()
        };
        let hi_res = QualityInfo {
            tier: QualityTier::Lossless,
            container: Some("flac".to_owned()),
            bit_depth: Some(24),
            sample_rate_hz: Some(96_000),
            bitrate_kbps: Some(600),
            ..QualityInfo::default()
        };
        let high_rate_16 = QualityInfo {
            tier: QualityTier::Lossless,
            container: Some("flac".to_owned()),
            bit_depth: Some(16),
            sample_rate_hz: Some(96_000),
            bitrate_kbps: Some(500),
            ..QualityInfo::default()
        };
        let high_bitrate_lossy = QualityInfo {
            tier: QualityTier::High,
            bitrate_kbps: Some(320),
            ..QualityInfo::default()
        };
        let low_bitrate_lossy = QualityInfo {
            tier: QualityTier::High,
            bitrate_kbps: Some(160),
            ..QualityInfo::default()
        };

        assert!(quality_score(&hi_res) > quality_score(&cd));
        assert!(quality_score(&high_rate_16) > quality_score(&cd));
        assert!(quality_score(&high_rate_16) > quality_score(&high_bitrate_lossy));
        assert!(quality_score(&high_bitrate_lossy) > quality_score(&low_bitrate_lossy));

        // Lossless detail never makes a lossy entry outrank a higher bitrate lossy entry.
        let lossy_with_rate = QualityInfo {
            tier: QualityTier::High,
            bitrate_kbps: Some(160),
            sample_rate_hz: Some(48_000),
            bit_depth: Some(24),
            ..QualityInfo::default()
        };
        assert!(quality_score(&high_bitrate_lossy) > quality_score(&lossy_with_rate));

        // Best quality selects the highest ranked entry and keeps the first on exact ties.
        let best = best_quality([cd.clone(), hi_res.clone(), high_bitrate_lossy]).expect("best");
        assert_eq!(best, hi_res);
        let tied_a = QualityInfo {
            tier: QualityTier::Medium,
            codec: Some("aac".to_owned()),
            bitrate_kbps: Some(128),
            ..QualityInfo::default()
        };
        let tied_b = QualityInfo {
            tier: QualityTier::Medium,
            codec: Some("mp3".to_owned()),
            bitrate_kbps: Some(128),
            ..QualityInfo::default()
        };
        assert_eq!(best_quality([tied_a.clone(), tied_b]).expect("tie"), tied_a);

        // Merge winner selection uses the same deterministic ranking.
        let mut cd_candidate = candidate(
            "youtube",
            "yt-lossless",
            "Lossless Song",
            Some("Artist"),
            Some(200),
            0,
        );
        cd_candidate.quality = Some(cd);
        let mut hires_candidate = candidate(
            "soundcloud",
            "sc-lossless",
            "Lossless Song",
            Some("Artist"),
            Some(200),
            1,
        );
        hires_candidate.quality = Some(hi_res.clone());
        let merged = build_merged_result(&[cd_candidate, hires_candidate]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].provider, "soundcloud");
        assert_eq!(merged[0].quality.as_ref(), Some(&hi_res));
    }

    #[test]
    fn quality_details_serialize_additively_and_local_properties_populate_them() {
        let details = QualityInfo {
            tier: QualityTier::Lossless,
            codec: Some("flac".to_owned()),
            container: Some("flac".to_owned()),
            sample_rate_hz: Some(96_000),
            bit_depth: Some(24),
            channels: Some(2),
            ..QualityInfo::default()
        };
        let json = serde_json::to_string(&details).expect("serialize");
        assert!(json.contains("\"sample_rate_hz\":96000"));
        assert!(json.contains("\"bit_depth\":24"));
        assert!(json.contains("\"channels\":2"));
        let legacy: QualityInfo =
            serde_json::from_str("{\"tier\":\"lossless\",\"codec\":\"flac\"}").expect("legacy");
        assert_eq!(legacy.sample_rate_hz, None);
        assert_eq!(legacy.bit_depth, None);
        assert_eq!(legacy.channels, None);

        let local =
            quality_from_local_properties("flac", Some(1234), Some(96_000), Some(24), Some(2))
                .expect("local quality");
        assert_eq!(local.tier, QualityTier::Lossless);
        assert_eq!(local.codec.as_deref(), Some("flac"));
        assert_eq!(local.container.as_deref(), Some("flac"));
        assert_eq!(local.bitrate_kbps, Some(1234));
        assert_eq!(local.sample_rate_hz, Some(96_000));
        assert_eq!(local.bit_depth, Some(24));
        assert_eq!(local.channels, Some(2));

        let zeroes =
            quality_from_local_properties("wav", Some(0), Some(0), Some(0), Some(0)).expect("wav");
        assert_eq!(zeroes.tier, QualityTier::Lossless);
        assert_eq!(zeroes.bitrate_kbps, None);
        assert_eq!(zeroes.sample_rate_hz, None);
        assert_eq!(zeroes.bit_depth, None);
        assert_eq!(zeroes.channels, None);
        assert!(quality_from_local_properties("unknown", None, None, None, None).is_none());
    }

    #[test]
    fn normalization_is_idempotent_and_symmetric_for_fixtures() {
        let fixtures = [
            ("Déjà Vu (Official Video)", "Artist - Topic"),
            ("Song feat. Guest", "Primary"),
            ("夜に駆ける", "YOASOBI"),
            ("Song (Tiesto Remix)", "Artist"),
        ];
        for (title, artist) in fixtures {
            let first = normalize_track(title, Some(artist));
            assert_eq!(
                normalize_words(&first.title_key),
                first.title_key,
                "{title}"
            );
            for key in &first.artist_keys {
                assert_eq!(normalize_artist_key(key), *key, "{title}");
            }
            assert!(
                tracks_match(&first, Some(180), &first, Some(180)),
                "{title}"
            );
        }
    }
}
