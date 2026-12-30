//! Safe thumbnail fetching and caching helpers.
//!
//! Only allowlisted media hosts are fetched, over HTTPS (loopback HTTP is accepted for local
//! tests). Downloads are bounded, atomic and never execute content.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::http::{HttpProfile, shared_http_agent, status_is_success};
use crate::innertube::normalize_video_id;
use crate::provider::MediaError;

/// Maximum accepted thumbnail size (2 MiB).
pub const MAX_THUMBNAIL_BYTES: u64 = 2 * 1024 * 1024;
const COPY_BUFFER_BYTES: usize = 16 * 1024;
const THUMBNAIL_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

/// Builds the preferred YouTube thumbnail URL for a video id (smallest reliable variant).
pub fn youtube_thumbnail_url(source_id: &str) -> Result<String, MediaError> {
    youtube_thumbnail_urls(source_id).map(|urls| urls[0].clone())
}

/// Builds YouTube thumbnail URLs ordered from smallest reliable variant to largest so callers can
/// fetch compact thumbnails first and fall back to higher resolutions when needed.
pub fn youtube_thumbnail_urls(source_id: &str) -> Result<Vec<String>, MediaError> {
    let video_id = normalize_video_id(source_id)?;
    Ok(["hqdefault", "mqdefault", "maxresdefault"]
        .into_iter()
        .map(|variant| format!("https://i.ytimg.com/vi/{video_id}/{variant}.jpg"))
        .collect())
}

/// Validates that a thumbnail URL targets an allowlisted media host.
pub fn validate_thumbnail_url(raw: &str) -> Result<(), MediaError> {
    let url = raw.trim();
    let rest = if let Some(rest) = url.strip_prefix("https://") {
        rest
    } else if let Some(rest) = url.strip_prefix("http://")
        && ["127.0.0.1", "localhost", "[::1]"]
            .iter()
            .any(|host| rest.starts_with(host))
    {
        rest
    } else {
        return Err(MediaError::InvalidConfig(
            "thumbnail URL must use HTTPS".to_owned(),
        ));
    };
    if rest.is_empty()
        || url
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(MediaError::InvalidConfig(
            "thumbnail URL contains whitespace".to_owned(),
        ));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err(MediaError::InvalidConfig(
            "thumbnail URL must not contain credentials".to_owned(),
        ));
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let loopback = ["127.0.0.1", "localhost", "[::1]"].contains(&host.as_str());
    let allowed = host == "i.ytimg.com"
        || host == "img.youtube.com"
        || host.ends_with(".ytimg.com")
        || host == "sndcdn.com"
        || host.ends_with(".sndcdn.com")
        || loopback;
    if !allowed {
        return Err(MediaError::InvalidConfig(
            "thumbnail host is not allowlisted".to_owned(),
        ));
    }
    Ok(())
}

/// Downloads a thumbnail atomically into `dest`, enforcing `max_bytes`.
pub fn download_thumbnail_to_file(
    url: &str,
    dest: &Path,
    max_bytes: u64,
) -> Result<u64, MediaError> {
    download_thumbnail_to_file_with_agent(
        url,
        dest,
        max_bytes,
        shared_http_agent(HttpProfile::Thumbnail),
    )
}

/// Downloads a thumbnail using an injected/shared pooled agent.
pub fn download_thumbnail_to_file_with_agent(
    url: &str,
    dest: &Path,
    max_bytes: u64,
    agent: &ureq::Agent,
) -> Result<u64, MediaError> {
    validate_thumbnail_url(url)?;
    if dest.as_os_str().is_empty() {
        return Err(MediaError::InvalidConfig(
            "thumbnail destination path is empty".to_owned(),
        ));
    }
    let parent = dest.parent().ok_or_else(|| {
        MediaError::InvalidConfig("thumbnail destination has no parent".to_owned())
    })?;
    fs::create_dir_all(parent).map_err(io_error)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp_path = parent.join(format!(".thumb-{}-{nonce}.part", std::process::id()));
    let result = (|| -> Result<u64, MediaError> {
        let mut response = agent
            .get(url)
            .header("User-Agent", THUMBNAIL_USER_AGENT)
            .call()
            .map_err(|error| {
                MediaError::Transport(format!("thumbnail download failed: {error}"))
            })?;
        let status = response.status().as_u16();
        if !status_is_success(status) {
            return Err(MediaError::Transport(format!(
                "thumbnail download failed: http status: {status}"
            )));
        }
        let mut reader = response.body_mut().as_reader();
        let mut file = File::create(&temp_path).map_err(io_error)?;
        let mut buffer = [0_u8; COPY_BUFFER_BYTES];
        let mut total = 0_u64;
        loop {
            let read = reader.read(&mut buffer).map_err(|error| {
                MediaError::Transport(format!("thumbnail read failed: {error}"))
            })?;
            if read == 0 {
                break;
            }
            total = total.saturating_add(read as u64);
            if total > max_bytes {
                return Err(MediaError::Upstream(format!(
                    "thumbnail exceeds the maximum size of {max_bytes} bytes"
                )));
            }
            file.write_all(&buffer[..read]).map_err(io_error)?;
        }
        if total == 0 {
            return Err(MediaError::Upstream(
                "thumbnail response was empty".to_owned(),
            ));
        }
        file.sync_all().map_err(io_error)?;
        Ok(total)
    })();
    match result {
        Ok(total) => {
            if let Err(error) = fs::rename(&temp_path, dest) {
                let _ = fs::remove_file(&temp_path);
                return Err(io_error(error));
            }
            Ok(total)
        }
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            Err(error)
        }
    }
}

/// Detects a supported image MIME type from magic bytes; returns `None` for non-images.
#[must_use]
pub fn thumbnail_content_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

fn io_error(error: std::io::Error) -> MediaError {
    MediaError::Transport(format!("thumbnail I/O error: {error}"))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn builds_youtube_thumbnail_and_validates_hosts() {
        assert_eq!(
            youtube_thumbnail_url("A2VpR8HahKc").unwrap(),
            "https://i.ytimg.com/vi/A2VpR8HahKc/hqdefault.jpg"
        );
        assert_eq!(
            youtube_thumbnail_urls("A2VpR8HahKc").unwrap(),
            vec![
                "https://i.ytimg.com/vi/A2VpR8HahKc/hqdefault.jpg",
                "https://i.ytimg.com/vi/A2VpR8HahKc/mqdefault.jpg",
                "https://i.ytimg.com/vi/A2VpR8HahKc/maxresdefault.jpg",
            ]
        );
        assert!(youtube_thumbnail_url("../evil").is_err());
        for good in [
            "https://i.ytimg.com/vi/a/mqdefault.jpg",
            "https://i1.sndcdn.com/artworks-a-t500x500.jpg",
            "https://img.youtube.com/vi/a/default.jpg",
        ] {
            assert!(validate_thumbnail_url(good).is_ok(), "{good}");
        }
        for bad in [
            "http://i.ytimg.com/vi/a/mqdefault.jpg",
            "https://evil.example/a.jpg",
            "https://i.ytimg.com.evil.example/a.jpg",
            "https://user@i.ytimg.com/a.jpg",
            "https://i.ytimg.com/a b.jpg",
        ] {
            assert!(validate_thumbnail_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn detects_image_content_types() {
        assert_eq!(
            thumbnail_content_type(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        assert_eq!(
            thumbnail_content_type(b"\x89PNG\r\n\x1a\nrest"),
            Some("image/png")
        );
        assert_eq!(
            thumbnail_content_type(b"RIFF1234WEBPdata"),
            Some("image/webp")
        );
        assert_eq!(thumbnail_content_type(b"<html>"), None);
    }

    #[test]
    fn downloads_thumbnail_atomically_and_enforces_size_cap() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr");
        thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut request = [0_u8; 1024];
                    let _ = stream.read(&mut request);
                    let body = [0xFF_u8, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4];
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body);
                }
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("thumb.jpg");
        let url = format!("http://{address}/t.jpg");
        assert_eq!(download_thumbnail_to_file(&url, &dest, 1024).unwrap(), 8);
        assert_eq!(fs::read(&dest).unwrap().len(), 8);
        let too_big = dir.path().join("big.jpg");
        assert!(download_thumbnail_to_file(&url, &too_big, 4).is_err());
        assert!(!too_big.exists());
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());
    }
}
