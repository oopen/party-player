//! Live network probe for the default no-auth SoundCloud provider (ignored by default).
//!
//! Run with:
//! `cargo test -p party-media --test soundcloud_anon_live -- --ignored --nocapture`

use party_media::{MAX_AUDIO_BYTES, MediaError, SearchRequest, SoundCloudAnonProvider};

#[test]
#[ignore = "requires outbound network access to SoundCloud"]
fn live_soundcloud_noauth_searches_and_downloads_a_track() {
    let provider = SoundCloudAnonProvider::new().expect("soundcloud init");
    let results = provider
        .search(SearchRequest::new("daft punk", 5))
        .expect("search");
    assert!(!results.is_empty(), "search should return tracks");
    assert!(results.iter().all(|result| result.provider == "soundcloud"));
    for result in &results {
        println!(
            "result id={} title={} author={:?} duration={:?}",
            result.source_id, result.title, result.author, result.duration_secs
        );
    }

    let mut downloaded = None;
    let dir = tempfile::tempdir().expect("tempdir");
    for result in results.iter().take(3) {
        match provider.resolve_stream(&result.source_id) {
            Ok(stream) => {
                println!(
                    "resolved id={} protocol={} mime={} quality={} url_host={}",
                    stream.source_id,
                    stream.protocol,
                    stream.mime_type,
                    stream.quality,
                    url::Url::parse(&stream.url)
                        .ok()
                        .and_then(|url| url.host_str().map(str::to_owned))
                        .unwrap_or_default()
                );
                assert!(stream.url.starts_with("https://"));
                let mut saw_segments = false;
                match provider.download_audio_with_progress(
                    &result.source_id,
                    dir.path(),
                    MAX_AUDIO_BYTES,
                    |progress| {
                        if progress.segments_total > 0 {
                            saw_segments = true;
                            assert!(progress.segments_completed <= progress.segments_total);
                        }
                        true
                    },
                ) {
                    Ok(download) => {
                        println!(
                            "downloaded {} bytes sha256={} mime={} path={} cached={}",
                            download.summary.bytes,
                            download.summary.sha256,
                            download.mime_type,
                            download.path.display(),
                            download.cached
                        );
                        assert!(download.summary.bytes > 50_000);
                        assert!(saw_segments, "HLS downloads should report segment progress");
                        assert!(download.path.is_file());
                        let bytes = std::fs::read(&download.path).expect("read download");
                        assert_eq!(bytes.len() as u64, download.summary.bytes);
                        if download.path.extension().and_then(|ext| ext.to_str()) == Some("m4a") {
                            assert_eq!(&bytes[4..8], b"ftyp");
                        }
                        // Second call must hit the cache.
                        let cached = provider
                            .download_audio(&result.source_id, dir.path(), MAX_AUDIO_BYTES)
                            .expect("cached download");
                        assert!(cached.cached);
                        assert_eq!(cached.summary, download.summary);
                        assert_eq!(cached.duration_secs, download.duration_secs);
                        assert!(download.duration_secs.is_some());

                        // Cancellation returns MediaError::Cancelled and removes temporary files.
                        let cancel_dir = tempfile::tempdir().expect("cancel tempdir");
                        let error = provider
                            .download_audio_with_progress(
                                &result.source_id,
                                cancel_dir.path(),
                                MAX_AUDIO_BYTES,
                                |progress| progress.bytes < 150_000,
                            )
                            .unwrap_err();
                        assert!(matches!(error, MediaError::Cancelled), "got {error}");
                        let leftovers: Vec<_> = std::fs::read_dir(cancel_dir.path())
                            .expect("read cancel dir")
                            .filter_map(Result::ok)
                            .collect();
                        assert!(
                            leftovers.is_empty(),
                            "cancelled download left files: {leftovers:?}"
                        );
                        downloaded = Some(download);
                        break;
                    }
                    Err(error) => println!("download failed for {}: {error}", result.title),
                }
            }
            Err(error) => println!("resolve failed for {}: {error}", result.title),
        }
    }
    assert!(
        downloaded.is_some(),
        "at least one search result should resolve and download"
    );
}
