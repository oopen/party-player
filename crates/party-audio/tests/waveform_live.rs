//! Live waveform regression probe (ignored by default).
//!
//! Covers the long YouTube live session reported without a waveform:
//! `"Ondubground meets Crête & Moustache - No Logo Live Session"`.
//!
//! Run with:
//! `cargo test -p party-audio --features rodio --test waveform_live -- --ignored --nocapture`

#![cfg(feature = "rodio")]

use party_audio::analyze_waveform_with_duration;
use party_media::{InnertubeProvider, MAX_AUDIO_BYTES, SearchRequest};

#[test]
#[ignore = "requires outbound network access to YouTube"]
fn live_long_youtube_session_returns_peaks_and_decoded_duration() {
    let provider = InnertubeProvider::new().expect("innertube init");
    let query = "Ondubground meets Crête & Moustache - No Logo Live Session";
    let results = provider
        .search_videos(SearchRequest::new(query, 8))
        .expect("youtube search");
    let target = results
        .iter()
        .find(|result| {
            let title = result.title.to_lowercase();
            title.contains("ondubground") || (title.contains("no logo") && title.contains("live"))
        })
        .unwrap_or_else(|| {
            panic!(
                "target live session not found in search results: {:?}",
                results
                    .iter()
                    .map(|result| (&result.source_id, &result.title))
                    .collect::<Vec<_>>()
            )
        });
    println!(
        "target video={} title={:?} reported_duration={:?}",
        target.source_id, target.title, target.duration_secs
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let cache_path = std::env::var("PARTY_WAVEFORM_LIVE_CACHE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(std::path::PathBuf::from);
    let path = cache_path
        .clone()
        .unwrap_or_else(|| dir.path().join("no-logo-live.webm"));
    if path.is_file() && std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 10_000) {
        println!(
            "reusing cached download {} ({} bytes)",
            path.display(),
            std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0)
        );
    } else {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create cache dir");
        }
        let downloaded = provider
            .download_audio_to_file(&target.source_id, Some("webm"), &path, MAX_AUDIO_BYTES)
            .expect("download target audio");
        println!(
            "downloaded {} bytes itag={} mime={}",
            downloaded.summary.bytes, downloaded.stream.itag, downloaded.stream.mime_type
        );
        assert!(downloaded.summary.bytes > 10_000);
    }

    let analysis = analyze_waveform_with_duration(&path, 128, None).expect("analyze waveform");
    let max_peak = analysis.peaks.iter().copied().fold(0.0_f32, f32::max);
    let non_zero = analysis.peaks.iter().filter(|peak| **peak > 0.0).count();
    println!(
        "waveform peaks={} non_zero={} max={max_peak:.3} duration_secs={:.2}",
        analysis.peaks.len(),
        non_zero,
        analysis.duration_secs
    );
    assert_eq!(analysis.peaks.len(), 128);
    assert!(
        analysis.duration_secs > 1.0,
        "decoded duration fallback must be positive, got {}",
        analysis.duration_secs
    );
    assert!(
        analysis
            .peaks
            .iter()
            .all(|peak| peak.is_finite() && (0.0..=1.0).contains(peak)),
        "peaks must be normalized finite values"
    );
    assert!(
        max_peak > 0.5 && non_zero > 32,
        "expected a real waveform, got max={max_peak} non_zero={non_zero}"
    );
}
