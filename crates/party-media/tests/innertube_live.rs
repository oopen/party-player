//! Live network probes for the `innertube-rs` provider (ignored by default).
//!
//! Run with:
//! `cargo test -p party-media --test innertube_live -- --ignored --nocapture`

use party_media::{InnertubeProvider, MAX_AUDIO_BYTES, audio_file_extension};

#[test]
#[ignore = "requires outbound network access to YouTube"]
fn live_innertube_searches_and_downloads_audio_streams() {
    let provider = InnertubeProvider::new().expect("innertube init");
    let results = provider
        .search_videos(party_media::SearchRequest::new(
            "daft punk one more time",
            5,
        ))
        .expect("search");
    assert!(!results.is_empty(), "search should return videos");
    assert!(results.iter().all(|result| result.provider == "innertube"));
    println!("search results: {}", results.len());

    let dir = tempfile::tempdir().expect("tempdir");

    // Preferred path: Opus/WebM through the session HTTP client.
    let opus_path = dir.path().join("video.webm");
    let opus = provider
        .download_audio_to_file("A2VpR8HahKc", Some("webm"), &opus_path, MAX_AUDIO_BYTES)
        .expect("opus download");
    println!(
        "opus itag={} mime={} bytes={} sha256={}",
        opus.stream.itag, opus.stream.mime_type, opus.summary.bytes, opus.summary.sha256
    );
    assert!(opus.stream.url.starts_with("https://"));
    assert!(opus.stream.mime_type.starts_with("audio/webm"));
    assert!(opus.summary.bytes > 100_000);
    assert_eq!(
        std::fs::metadata(&opus_path).expect("metadata").len(),
        opus.summary.bytes
    );

    // AAC/M4A fallback path.
    let aac_path = dir.path().join("video.m4a");
    let aac = provider
        .download_audio_to_file("A2VpR8HahKc", Some("mp4"), &aac_path, MAX_AUDIO_BYTES)
        .expect("aac download");
    let extension = audio_file_extension(&aac.stream.mime_type, Some("mp4"));
    println!(
        "aac itag={} mime={} bytes={} ext={extension} sha256={}",
        aac.stream.itag, aac.stream.mime_type, aac.summary.bytes, aac.summary.sha256
    );
    assert!(aac.stream.mime_type.starts_with("audio/mp4"));
    assert!(aac.summary.bytes > 100_000);
    assert!(aac_path.is_file());
}
