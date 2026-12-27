//! Guest lyrics abstraction for the read-only party screen.
//!
//! The guest server never calls LRCLIB directly: the host supplies an optional
//! [`GuestLyricsProvider`] when starting the server (for example an adapter over
//! `party-media`'s LRCLIB client). `GET /api/lyrics/current` resolves the currently playing
//! track from the party snapshot plus the host playback duration and calls that provider on a
//! blocking worker thread.

use serde::{Deserialize, Serialize};

/// One lyrics line shown on the party screen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuestLyricsLine {
    /// Line start offset in seconds for synced lyrics (`None` for plain lyrics).
    #[serde(default)]
    pub time_secs: Option<f64>,
    /// Line text.
    pub text: String,
}

/// Lyrics lookup result returned by `GET /api/lyrics/current`.
///
/// Mirrors the JSON shape produced by `party-media`'s LRCLIB lyrics lookup so host adapters can
/// forward cached results without reshaping the payload. `status` is one of `synced`, `plain`,
/// `instrumental` or `not_found`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuestLyrics {
    /// Result kind: `synced`, `plain`, `instrumental` or `not_found`.
    pub status: String,
    /// Attribution label (for example `LRCLIB`).
    pub source: String,
    /// Matched track title when known.
    #[serde(default)]
    pub track_name: Option<String>,
    /// Matched artist name when known.
    #[serde(default)]
    pub artist_name: Option<String>,
    /// Ordered lyrics lines, empty for instrumental/not-found results.
    #[serde(default)]
    pub lines: Vec<GuestLyricsLine>,
}

/// Host-provided lyrics backend used by `GET /api/lyrics/current`.
///
/// Implementations may block on network I/O: the server calls provider methods from a blocking
/// worker thread so its own runtime is never blocked.
pub trait GuestLyricsProvider: Send + Sync {
    /// Looks up lyrics for the currently playing track.
    ///
    /// Returns `Ok(None)` when lyrics are unavailable or no match was found; failures are
    /// reported to guests as a safe `502` error without exposing provider details.
    fn lyrics(
        &self,
        provider: &str,
        source_id: &str,
        title: &str,
        duration_secs: Option<f64>,
    ) -> Result<Option<GuestLyrics>, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_lyrics_matches_lrclib_result_json_shape() {
        let json = r#"{
            "status": "synced",
            "source": "LRCLIB",
            "track_name": "One More Time",
            "artist_name": "Daft Punk",
            "lines": [
                { "time_secs": 1.25, "text": "One more time" },
                { "time_secs": null, "text": "We're gonna celebrate" }
            ]
        }"#;
        let parsed: GuestLyrics = serde_json::from_str(json).expect("parse lyrics");
        assert_eq!(parsed.status, "synced");
        assert_eq!(parsed.source, "LRCLIB");
        assert_eq!(parsed.track_name.as_deref(), Some("One More Time"));
        assert_eq!(parsed.artist_name.as_deref(), Some("Daft Punk"));
        assert_eq!(
            parsed.lines,
            vec![
                GuestLyricsLine {
                    time_secs: Some(1.25),
                    text: "One more time".to_owned(),
                },
                GuestLyricsLine {
                    time_secs: None,
                    text: "We're gonna celebrate".to_owned(),
                },
            ]
        );

        // Optional fields default cleanly for not-found results.
        let minimal: GuestLyrics =
            serde_json::from_str(r#"{"status":"not_found","source":"LRCLIB"}"#)
                .expect("parse minimal lyrics");
        assert_eq!(minimal.lines, Vec::new());
        assert_eq!(minimal.track_name, None);
        assert_eq!(minimal.artist_name, None);
    }
}
