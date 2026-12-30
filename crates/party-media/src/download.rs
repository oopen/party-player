//! Authenticated-free audio file download with size limit and SHA-256 verification.
//!
//! This module streams an audio URL (resolved by a provider such as `innertube-rs`) to a local
//! cache file. It never executes downloaded content. HTTPS is required; plain HTTP is accepted
//! only for loopback addresses so tests can use a local server.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::http::{HttpProfile, shared_http_agent, status_is_success};
use crate::provider::MediaError;

/// Default maximum size of a single downloaded audio file (256 MiB).
pub const MAX_AUDIO_BYTES: u64 = 256 * 1024 * 1024;

const COPY_BUFFER_BYTES: usize = 64 * 1024;

/// Removes orphaned partial download files (`*.part`) left in `dir` by an interrupted process.
///
/// Only regular files directly inside `dir` whose name ends with `.part` are removed. Errors are
/// ignored so startup cleanup never blocks the app. Returns the number of files removed.
pub fn cleanup_partial_downloads(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_partial = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".part"));
        if !is_partial {
            continue;
        }
        if path.is_file() && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Result of a completed audio download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadSummary {
    /// Number of bytes written to the destination file.
    pub bytes: u64,
    /// Lowercase hex SHA-256 of the downloaded bytes.
    pub sha256: String,
}

/// Ensures a download URL uses HTTPS, or loopback HTTP for local tests.
pub fn validate_download_url(url: &str) -> Result<(), MediaError> {
    if let Some(rest) = url.strip_prefix("https://")
        && !rest.is_empty()
        && !rest.starts_with('/')
    {
        return Ok(());
    }
    let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|prefix| {
            url.strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with(':') || rest.starts_with('/'))
        });
    if loopback {
        return Ok(());
    }
    Err(MediaError::InvalidConfig(
        "download URL must use https (plain http is allowed only for loopback addresses)"
            .to_owned(),
    ))
}

/// Maps a provider MIME type / container hint to a cache file extension.
#[must_use]
pub fn audio_file_extension(mime_type: &str, container_hint: Option<&str>) -> &'static str {
    let mime = mime_type.to_ascii_lowercase();
    if mime.starts_with("audio/webm") {
        return "webm";
    }
    if mime.starts_with("audio/mp4") || mime.starts_with("audio/x-m4a") {
        return "m4a";
    }
    if mime.starts_with("audio/mpeg") {
        return "mp3";
    }
    if mime.starts_with("audio/ogg") {
        return "ogg";
    }
    if mime.starts_with("audio/flac") {
        return "flac";
    }
    if mime.starts_with("audio/wav") || mime.starts_with("audio/x-wav") {
        return "wav";
    }
    match container_hint.map(str::to_ascii_lowercase).as_deref() {
        Some("mp4") | Some("m4a") => "m4a",
        Some("webm") => "webm",
        Some("mp3") => "mp3",
        Some("ogg") => "ogg",
        _ => "bin",
    }
}

/// Downloads `url` into `dest` atomically, enforcing `max_bytes` and computing its SHA-256.
///
/// The body is streamed to a temporary file next to `dest`, then renamed into place only after
/// a complete, size-bounded download. On any failure the temporary file is removed.
pub fn download_to_file(
    url: &str,
    dest: &Path,
    max_bytes: u64,
) -> Result<DownloadSummary, MediaError> {
    download_to_file_with_agent(
        url,
        dest,
        max_bytes,
        shared_http_agent(HttpProfile::Download),
    )
}

/// Downloads `url` into `dest` using an injected/shared pooled agent.
pub fn download_to_file_with_agent(
    url: &str,
    dest: &Path,
    max_bytes: u64,
    agent: &ureq::Agent,
) -> Result<DownloadSummary, MediaError> {
    validate_download_url(url)?;
    if dest.as_os_str().is_empty() {
        return Err(MediaError::InvalidConfig(
            "download destination path is empty".to_owned(),
        ));
    }
    let parent = dest.parent().ok_or_else(|| {
        MediaError::InvalidConfig(format!(
            "download destination has no parent: {}",
            dest.display()
        ))
    })?;
    fs::create_dir_all(parent).map_err(io_error)?;

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp_path = parent.join(format!(".download-{}-{nonce}.part", std::process::id()));

    let result = stream_to_temp(url, &temp_path, max_bytes, agent);
    match result {
        Ok(summary) => {
            if let Err(error) = fs::rename(&temp_path, dest) {
                let _ = fs::remove_file(&temp_path);
                return Err(io_error(error));
            }
            Ok(summary)
        }
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            Err(error)
        }
    }
}

fn stream_to_temp(
    url: &str,
    temp_path: &Path,
    max_bytes: u64,
    agent: &ureq::Agent,
) -> Result<DownloadSummary, MediaError> {
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| MediaError::Transport(format!("download failed: {error}")))?;
    let status = response.status().as_u16();
    if !status_is_success(status) {
        return Err(MediaError::Transport(format!(
            "download failed: http status: {status}"
        )));
    }
    let mut reader = response.body_mut().as_reader();
    let mut file = File::create(temp_path).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; COPY_BUFFER_BYTES];
    let mut total: u64 = 0;

    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| MediaError::Transport(format!("download read failed: {error}")))?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > max_bytes {
            return Err(MediaError::Upstream(format!(
                "download exceeds the maximum size of {max_bytes} bytes"
            )));
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read]).map_err(io_error)?;
    }

    file.sync_all().map_err(io_error)?;
    Ok(DownloadSummary {
        bytes: total,
        sha256: hex::encode(hasher.finalize()),
    })
}

fn io_error(error: std::io::Error) -> MediaError {
    MediaError::Transport(format!("download I/O error: {error}"))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn serve_once(body: &'static [u8], max_chunk: Option<usize>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let address = listener.local_addr().expect("local addr");
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0_u8; 1024];
                let _ = stream.read(&mut request);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                match max_chunk {
                    Some(size) => {
                        for chunk in body.chunks(size) {
                            if stream.write_all(chunk).is_err() {
                                break;
                            }
                        }
                    }
                    None => {
                        let _ = stream.write_all(body);
                    }
                }
                let _ = stream.flush();
            }
        });
        format!("http://{address}/audio")
    }

    #[test]
    fn downloads_with_injected_shared_pooled_agent() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("track.webm");
        let url = serve_once(b"pooled-agent-bytes", None);
        let clients = crate::http::SharedHttpClients::new();
        let summary = download_to_file_with_agent(&url, &dest, 1024, clients.download())
            .expect("download with shared agent");
        assert_eq!(summary.bytes, 18);
        assert_eq!(std::fs::read(&dest).unwrap(), b"pooled-agent-bytes");
        assert!(std::ptr::eq(
            clients.download(),
            clients.agent(crate::http::HttpProfile::Download)
        ));
    }

    #[test]
    fn downloads_bytes_with_sha256_and_cleans_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("nested").join("track.webm");
        let url = serve_once(b"hello-audio-bytes", Some(4));
        let summary = download_to_file(&url, &dest, 1024).expect("download");
        assert_eq!(summary.bytes, 17);
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello-audio-bytes");
        let expected_sha = hex::encode(Sha256::digest(b"hello-audio-bytes"));
        assert_eq!(summary.sha256, expected_sha);

        let leftovers: Vec<_> = std::fs::read_dir(dest.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn enforces_max_size_and_removes_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("too-big.bin");
        let url = serve_once(b"0123456789", None);
        let error = download_to_file(&url, &dest, 4).unwrap_err();
        assert!(matches!(error, MediaError::Upstream(_)));
        assert!(!dest.exists());
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn rejects_non_https_non_loopback_urls() {
        for url in [
            "http://example.com/audio",
            "ftp://example.com/audio",
            "file:///etc/passwd",
            "https://",
        ] {
            assert!(
                validate_download_url(url).is_err(),
                "url should be rejected: {url}"
            );
        }
        assert!(validate_download_url("https://example.com/audio").is_ok());
        assert!(validate_download_url("http://127.0.0.1:8080/a").is_ok());
        assert!(validate_download_url("http://localhost:8080/a").is_ok());
        assert!(validate_download_url("http://[::1]:8080/a").is_ok());
    }

    #[test]
    fn rejects_empty_destination() {
        let error = download_to_file("https://example.com/a", Path::new(""), 10).unwrap_err();
        assert!(matches!(error, MediaError::InvalidConfig(_)));
    }

    #[test]
    fn cleanup_partial_downloads_removes_only_part_files() {
        let dir = tempfile::tempdir().unwrap();
        let part_a = dir.path().join(".audio-1.part");
        let part_b = dir.path().join(".soundcloud-2.part");
        let keep = dir.path().join("track.m4a");
        let keep_part_name = dir.path().join("part.txt");
        std::fs::write(&part_a, b"partial").unwrap();
        std::fs::write(&part_b, b"partial").unwrap();
        std::fs::write(&keep, b"complete").unwrap();
        std::fs::write(&keep_part_name, b"keep").unwrap();
        assert_eq!(cleanup_partial_downloads(dir.path()), 2);
        assert!(!part_a.exists());
        assert!(!part_b.exists());
        assert!(keep.exists());
        assert!(keep_part_name.exists());
        assert_eq!(cleanup_partial_downloads(&dir.path().join("missing")), 0);
    }

    #[test]
    fn maps_audio_extensions() {
        assert_eq!(
            audio_file_extension("audio/webm; codecs=\"opus\"", None),
            "webm"
        );
        assert_eq!(
            audio_file_extension("audio/mp4; codecs=\"mp4a.40.2\"", None),
            "m4a"
        );
        assert_eq!(audio_file_extension("audio/mpeg", None), "mp3");
        assert_eq!(audio_file_extension("audio/ogg", None), "ogg");
        assert_eq!(audio_file_extension("audio/flac", None), "flac");
        assert_eq!(audio_file_extension("audio/wav", None), "wav");
        assert_eq!(
            audio_file_extension("application/octet-stream", Some("mp4")),
            "m4a"
        );
        assert_eq!(
            audio_file_extension("application/octet-stream", Some("webm")),
            "webm"
        );
        assert_eq!(
            audio_file_extension("application/octet-stream", None),
            "bin"
        );
    }
}
