//! Minimal keyless ReccoBeats client (catalogue search + audio features).
//!
//! Enabled by default in the Master app. All calls are cached by the caller; failures are
//! non-fatal and degrade gracefully to local/DSP analysis.

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

const BASE: &str = "https://api.reccobeats.com";
const TIMEOUT_SECS: u64 = 6;

/// Audio-feature subset merged into our analysis record.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReccoFeatures {
    pub tempo: Option<f64>,
    pub energy: Option<f32>,
    pub valence: Option<f32>,
    pub danceability: Option<f32>,
    pub acousticness: Option<f32>,
    pub instrumentalness: Option<f32>,
    pub speechiness: Option<f32>,
    pub liveness: Option<f32>,
    pub loudness: Option<f32>,
}

/// Cached, throttled client.
pub struct ReccoClient {
    agent: ureq::Agent,
    cache: HashMap<String, Option<ReccoFeatures>>,
    failures: u32,
}

impl Default for ReccoClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ReccoClient {
    #[must_use]
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(TIMEOUT_SECS)))
            .http_status_as_error(false)
            .build();
        Self {
            agent: config.into(),
            cache: HashMap::new(),
            failures: 0,
        }
    }

    /// Returns cached features, or queries ReccoBeats (at most a few requests per track).
    ///
    /// A small circuit breaker disables further network calls after repeated failures so a
    /// flaky connection cannot slow down every queue analysis.
    pub fn lookup(&mut self, title: &str, artist: Option<&str>) -> Option<ReccoFeatures> {
        let query = format!("{} {}", title.trim(), artist.unwrap_or("").trim());
        let key = normalize(&query);
        if key.is_empty() {
            return None;
        }
        if let Some(cached) = self.cache.get(&key) {
            return cached.clone();
        }
        let result = if self.failures >= 4 {
            None
        } else {
            self.lookup_remote(title, artist).or_else(|| {
                self.failures = self.failures.saturating_add(1);
                None
            })
        };
        if result.is_some() {
            self.failures = 0;
        }
        self.cache.insert(key, result.clone());
        result
    }

    fn lookup_remote(&self, title: &str, artist: Option<&str>) -> Option<ReccoFeatures> {
        let query = format!("{} {}", title.trim(), artist.unwrap_or("").trim());
        let url = format!(
            "{BASE}/v1/track/search?searchText={}&size=5",
            percent_encode(query.trim())
        );
        let mut response = self.agent.get(&url).call().ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body = response.body_mut().read_to_string().ok()?;
        let parsed: serde_json::Value = serde_json::from_str(&body).ok()?;
        let content = parsed.get("content")?.as_array()?;
        let wanted = normalize(&format!("{} {}", title, artist.unwrap_or("")));
        let mut best: Option<(f64, String)> = None;
        for item in content {
            let Some(id) = item.get("id").and_then(|value| value.as_str()) else {
                continue;
            };
            let candidate_title = item
                .get("trackTitle")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let artists: String = item
                .get("artists")
                .and_then(|value| value.as_array())
                .map(|artists| {
                    artists
                        .iter()
                        .filter_map(|artist| artist.get("name").and_then(|v| v.as_str()))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let score = similarity(&wanted, &normalize(&format!("{candidate_title} {artists}")));
            if score > best.as_ref().map_or(0.0, |(score, _)| *score) {
                best = Some((score, id.to_owned()));
            }
        }
        let (score, id) = best?;
        if score < 0.35 {
            return None;
        }
        let features_url = format!("{BASE}/v1/audio-features?ids={}", percent_encode(&id));
        let mut response = self.agent.get(&features_url).call().ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body = response.body_mut().read_to_string().ok()?;
        let parsed: serde_json::Value = serde_json::from_str(&body).ok()?;
        let item = parsed.get("content")?.as_array()?.first()?;
        Some(ReccoFeatures {
            tempo: item.get("tempo").and_then(|v| v.as_f64()),
            energy: item
                .get("energy")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32),
            valence: item
                .get("valence")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32),
            danceability: item
                .get("danceability")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32),
            acousticness: item
                .get("acousticness")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32),
            instrumentalness: item
                .get("instrumentalness")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32),
            speechiness: item
                .get("speechiness")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32),
            liveness: item
                .get("liveness")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32),
            loudness: item
                .get("loudness")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32),
        })
    }
}

fn normalize(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn similarity(wanted: &str, candidate: &str) -> f64 {
    if wanted.is_empty() || candidate.is_empty() {
        return 0.0;
    }
    let wanted_tokens: Vec<&str> = wanted.split_whitespace().collect();
    let candidate_tokens: Vec<&str> = candidate.split_whitespace().collect();
    let matches = wanted_tokens
        .iter()
        .filter(|token| candidate_tokens.contains(token))
        .count();
    if matches == 0 {
        return 0.0;
    }
    let precision = matches as f64 / candidate_tokens.len().max(1) as f64;
    let recall = matches as f64 / wanted_tokens.len().max(1) as f64;
    if precision + recall <= 0.0 {
        0.0
    } else {
        2.0 * precision * recall / (precision + recall)
    }
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 2);
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_prefers_names_with_more_shared_tokens() {
        let wanted = normalize("Daft Punk One More Time");
        let good = normalize("One More Time Daft Punk");
        let bad = normalize("Phonk Cover Station");
        assert!(similarity(&wanted, &good) > similarity(&wanted, &bad));
    }

    #[test]
    fn percent_encoding_is_url_safe() {
        assert_eq!(percent_encode("Daft Punk"), "Daft%20Punk");
    }
}
