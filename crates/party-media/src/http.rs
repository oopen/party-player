//! Shared pooled `ureq` HTTP client profiles.
//!
//! Creating a `ureq::Agent` per request or per HLS segment discards keep-alive connections and
//! adds latency. This module exposes a small fixed set of timeout profiles built once per
//! process (or injected in tests) and reused across media control/search/metadata, thumbnail,
//! manifest and download paths.

use std::sync::OnceLock;
use std::time::Duration;

/// Timeout profile for control/search/metadata HTTP requests.
pub const CONTROL_TIMEOUT_SECS: u64 = 10;
/// Timeout profile for HLS manifest and playlist fetches.
pub const MANIFEST_TIMEOUT_SECS: u64 = 15;
/// Timeout profile for thumbnail downloads.
pub const THUMBNAIL_TIMEOUT_SECS: u64 = 20;
/// Timeout profile for audio/media downloads.
pub const DOWNLOAD_TIMEOUT_SECS: u64 = 300;

/// Logical pooled HTTP profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HttpProfile {
    /// Search, metadata, lyrics and OAuth/API control calls.
    Control,
    /// HLS manifests/playlists.
    Manifest,
    /// Thumbnail downloads.
    Thumbnail,
    /// Audio/media file and HLS segment downloads.
    Download,
}

/// Process-wide set of pooled `ureq` agents. Cloning an agent is cheap and shares its pool.
#[derive(Clone, Debug)]
pub struct SharedHttpClients {
    control: ureq::Agent,
    manifest: ureq::Agent,
    thumbnail: ureq::Agent,
    download: ureq::Agent,
}

impl SharedHttpClients {
    /// Builds a fresh profile set with bounded global timeouts. Non-2xx responses are returned
    /// as normal responses so callers can map status codes explicitly.
    #[must_use]
    pub fn new() -> Self {
        Self {
            control: build_agent(CONTROL_TIMEOUT_SECS),
            manifest: build_agent(MANIFEST_TIMEOUT_SECS),
            thumbnail: build_agent(THUMBNAIL_TIMEOUT_SECS),
            download: build_agent(DOWNLOAD_TIMEOUT_SECS),
        }
    }

    /// Returns the lazy process-wide shared profile set.
    #[must_use]
    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<SharedHttpClients> = OnceLock::new();
        GLOBAL.get_or_init(Self::new)
    }

    /// Borrows the pooled agent for a profile.
    #[must_use]
    pub fn agent(&self, profile: HttpProfile) -> &ureq::Agent {
        match profile {
            HttpProfile::Control => &self.control,
            HttpProfile::Manifest => &self.manifest,
            HttpProfile::Thumbnail => &self.thumbnail,
            HttpProfile::Download => &self.download,
        }
    }

    /// Borrows the control/search/metadata profile.
    #[must_use]
    pub fn control(&self) -> &ureq::Agent {
        &self.control
    }

    /// Borrows the HLS manifest profile.
    #[must_use]
    pub fn manifest(&self) -> &ureq::Agent {
        &self.manifest
    }

    /// Borrows the thumbnail profile.
    #[must_use]
    pub fn thumbnail(&self) -> &ureq::Agent {
        &self.thumbnail
    }

    /// Borrows the audio download profile.
    #[must_use]
    pub fn download(&self) -> &ureq::Agent {
        &self.download
    }
}

impl Default for SharedHttpClients {
    fn default() -> Self {
        Self::new()
    }
}

fn build_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Returns the process-wide shared clients.
#[must_use]
pub fn shared_http_clients() -> &'static SharedHttpClients {
    SharedHttpClients::global()
}

/// Returns the requested process-wide pooled agent.
#[must_use]
pub fn shared_http_agent(profile: HttpProfile) -> &'static ureq::Agent {
    shared_http_clients().agent(profile)
}

/// Returns whether an HTTP status code is successful (2xx).
#[must_use]
pub fn status_is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_profiles_are_process_singletons_and_distinct() {
        let first = shared_http_clients();
        let second = shared_http_clients();
        assert!(std::ptr::eq(first, second));
        assert!(std::ptr::eq(
            first.agent(HttpProfile::Control),
            shared_http_agent(HttpProfile::Control)
        ));
        assert!(!std::ptr::eq(
            first.agent(HttpProfile::Control),
            first.agent(HttpProfile::Download)
        ));
        assert!(!std::ptr::eq(
            first.agent(HttpProfile::Thumbnail),
            first.agent(HttpProfile::Manifest)
        ));
    }

    #[test]
    fn fresh_profile_sets_are_reusable_and_distinct_from_global() {
        let local = SharedHttpClients::new();
        assert!(std::ptr::eq(
            local.control(),
            local.agent(HttpProfile::Control)
        ));
        assert!(!std::ptr::eq(
            local.control(),
            shared_http_clients().control()
        ));
        assert!(status_is_success(200));
        assert!(status_is_success(204));
        assert!(!status_is_success(302));
        assert!(!status_is_success(404));
        assert!(!status_is_success(500));
    }
}
