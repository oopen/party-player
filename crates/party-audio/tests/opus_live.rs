//! Live network probe for YouTube itag 251 (WebM/Opus) decoding (ignored by default).
//!
//! Run with:
//! `cargo test -p party-audio --test opus_live -- --ignored --nocapture`
//!
//! Optionally set `PARTY_OPUS_LIVE_VIDEO_ID` to verify a specific (preferably short) video.
//! The resolved stream URL is downloaded into a temporary directory; decoding is pure Rust and
//! never invokes ffmpeg or any external binary.

use party_audio::{OPUS_SAMPLE_RATE_HZ, decode_opus_file};
use party_media::{
    InnertubeProvider, MAX_AUDIO_BYTES, SearchRequest, audio_file_extension, download_to_file,
};

#[test]
#[ignore = "requires outbound network access to YouTube"]
fn live_innertube_downloads_and_decodes_webm_opus() {
    let provider = InnertubeProvider::new().expect("innertube init");
    let explicit_id = std::env::var("PARTY_OPUS_LIVE_VIDEO_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.trim().to_owned());
    let mut candidates = Vec::new();
    if let Some(video_id) = explicit_id {
        candidates.push(video_id);
    } else {
        let results = provider
            .search_videos(SearchRequest::new("short beep test tone 15 seconds", 5))
            .expect("search");
        candidates.extend(
            results
                .iter()
                .filter(|result| {
                    result
                        .duration_secs
                        .is_some_and(|seconds| (3..=60).contains(&seconds))
                })
                .map(|result| result.source_id.clone()),
        );
        // Stable short fallback ("Me at the zoo", ~19 s) so the ignored probe is reproducible.
        candidates.push("jNQXAC9IVRw".to_owned());
    }

    let mut resolved = None;
    for candidate in &candidates {
        match provider.resolve_audio_stream_in_container(candidate, Some("webm")) {
            Ok(stream) => {
                resolved = Some((candidate.clone(), stream));
                break;
            }
            Err(error) => println!("video={candidate} webm resolution skipped: {error}"),
        }
    }
    let (video_id, stream) = resolved.expect("no candidate exposed a WebM/Opus stream");
    println!(
        "video={video_id} itag={} mime={} bitrate={} len={:?}",
        stream.itag, stream.mime_type, stream.bitrate, stream.content_length
    );
    assert!(stream.url.starts_with("https://"));
    assert!(
        stream.mime_type.contains("webm") || stream.mime_type.contains("opus"),
        "expected a WebM/Opus stream, got {}",
        stream.mime_type
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let extension = audio_file_extension(&stream.mime_type, Some("webm"));
    let path = dir.path().join(format!("{video_id}.{extension}"));
    let summary = download_to_file(&stream.url, &path, MAX_AUDIO_BYTES).expect("download");
    println!(
        "downloaded {} bytes sha256={} path={}",
        summary.bytes,
        summary.sha256,
        path.display()
    );
    assert!(summary.bytes > 1_000, "expected a real audio stream");

    let decoded = decode_opus_file(&path).expect("decode real WebM/Opus");
    println!(
        "decoded duration_secs={:.3} sample_rate={} channels={} frames={} peak={:.4}",
        decoded.duration_secs(),
        decoded.sample_rate,
        decoded.channels,
        decoded.frames(),
        decoded.peak()
    );
    assert_eq!(decoded.sample_rate, OPUS_SAMPLE_RATE_HZ);
    assert!(decoded.channels == 1 || decoded.channels == 2);
    assert!(decoded.frames() > 0, "decoded audio must not be empty");
    assert!(decoded.peak() > 0.001, "decoded audio should not be silent");
}
