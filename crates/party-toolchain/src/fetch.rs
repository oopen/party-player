//! Artifact download abstraction and HTTPS implementation.

use std::fs::File;
use std::io;
use std::path::Path;
use std::time::Duration;

use crate::error::ToolchainError;

/// Maximum artifact size accepted from a manifest URL (512 MiB).
pub const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;

/// Downloads an artifact from a URL into a destination file.
pub trait Fetcher {
    /// Fetches `url` and writes the body to `dest`, returning the number of bytes written.
    fn fetch(&self, url: &str, dest: &Path) -> Result<u64, ToolchainError>;
}

/// Blocking HTTPS fetcher backed by `ureq` (rustls).
#[derive(Clone)]
pub struct UreqFetcher {
    agent: ureq::Agent,
}

impl Default for UreqFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqFetcher {
    /// Creates a fetcher with a 10-minute global timeout.
    #[must_use]
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(600)))
            .build();
        Self {
            agent: config.into(),
        }
    }
}

impl Fetcher for UreqFetcher {
    fn fetch(&self, url: &str, dest: &Path) -> Result<u64, ToolchainError> {
        if !url.starts_with("https://") {
            return Err(ToolchainError::Download(
                "only https URLs are allowed".to_owned(),
            ));
        }
        let mut response = self
            .agent
            .get(url)
            .call()
            .map_err(|error| ToolchainError::Download(error.to_string()))?;
        let reader = response.body_mut().as_reader();
        let mut limited = io::Read::take(reader, MAX_ARTIFACT_BYTES + 1);
        let mut file = File::create(dest)?;
        let bytes = io::copy(&mut limited, &mut file)?;
        if bytes > MAX_ARTIFACT_BYTES {
            return Err(ToolchainError::Download(format!(
                "artifact exceeds the {MAX_ARTIFACT_BYTES} byte limit"
            )));
        }
        file.sync_all()?;
        Ok(bytes)
    }
}
