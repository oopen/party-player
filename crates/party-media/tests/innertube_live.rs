//! Live network probe for the `innertube-rs` provider (ignored by default).
//!
//! Run with:
//! `cargo test -p party-media --test innertube_live -- --ignored --nocapture`

use party_media::{InnertubeProvider, MAX_AUDIO_BYTES, audio_file_extension, download_to_file};

#[test]
#[ignore = "requires outbound network access to YouTube"]
fn live_innertube_searches_and_downloads_aac_stream() {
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

    let stream = provider
        .resolve_audio_stream_in_container("A2VpR8HahKc", Some("mp4"))
        .expect("mp4 audio stream");
    assert!(stream.url.starts_with("https://"));
    println!(
        "stream itag={} mime={} bitrate={} len={:?}",
        stream.itag, stream.mime_type, stream.bitrate, stream.content_length
    );
    assert!(
        stream.mime_type.starts_with("audio/mp4") || stream.mime_type.contains("mp4"),
        "expected an AAC/MP4 stream, got {}",
        stream.mime_type
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let extension = audio_file_extension(&stream.mime_type, Some("mp4"));
    let path = dir.path().join(format!("video.{extension}"));
    let summary = download_to_file(&stream.url, &path, MAX_AUDIO_BYTES).expect("download");
    println!(
        "downloaded {} bytes sha256={} ext={extension}",
        summary.bytes, summary.sha256
    );
    assert!(summary.bytes > 100_000, "expected a real audio file");
    assert!(path.is_file());
}
