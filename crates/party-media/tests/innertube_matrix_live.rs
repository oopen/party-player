//! Live network matrix probe for YouTube audio downloads (ignored by default).
//!
//! Run with:
//! `cargo test -p party-media --test innertube_matrix_live -- --ignored --nocapture`

use std::time::Instant;

use party_media::{InnertubeProvider, MAX_AUDIO_BYTES, SearchRequest};

#[test]
#[ignore = "requires outbound network access to YouTube"]
fn live_innertube_downloads_diverse_search_results() {
    let provider = InnertubeProvider::new().expect("innertube init");
    let queries = [
        "daft punk one more time",
        "taylor swift shake it off",
        "nirvana smells like teen spirit",
        "queen bohemian rhapsody",
        "rick astley never gonna give you up",
        "pharrell williams happy",
        "adele hello",
        "billie eilish bad guy",
        "gotye somebody that i used to know",
        "mark ronson uptown funk",
    ];
    let mut selected = Vec::new();
    for query in queries {
        match provider.search_videos(SearchRequest::new(query, 4)) {
            Ok(results) => {
                for result in results {
                    if result
                        .duration_secs
                        .is_some_and(|seconds| (30..=480).contains(&seconds))
                        && !selected.iter().any(|item: &party_media::SearchResult| {
                            item.source_id == result.source_id
                        })
                    {
                        selected.push(result);
                        break;
                    }
                }
            }
            Err(error) => println!("search failed for {query}: {error}"),
        }
        if selected.len() >= 8 {
            break;
        }
    }
    assert!(selected.len() >= 4, "need a few search results");
    let dir = tempfile::tempdir().expect("tempdir");
    let mut succeeded = 0_usize;
    for result in &selected {
        let started = Instant::now();
        let webm = dir.path().join(format!("{}.webm", result.source_id));
        let outcome = provider
            .download_audio_to_file(&result.source_id, Some("webm"), &webm, MAX_AUDIO_BYTES)
            .or_else(|webm_error| {
                let m4a = dir.path().join(format!("{}.m4a", result.source_id));
                provider
                    .download_audio_to_file(&result.source_id, Some("mp4"), &m4a, MAX_AUDIO_BYTES)
                    .map_err(|aac_error| {
                        println!("  webm error: {webm_error}");
                        format!("{webm_error} | aac: {aac_error}")
                    })
            });
        match outcome {
            Ok(download) => {
                succeeded += 1;
                println!(
                    "OK {} | {} | itag={} mime={} bytes={} in {:.1}s",
                    result.source_id,
                    result.title,
                    download.stream.itag,
                    download.stream.mime_type,
                    download.summary.bytes,
                    started.elapsed().as_secs_f64()
                );
            }
            Err(error) => println!("FAIL {} | {} | {error}", result.source_id, result.title),
        }
    }
    println!("matrix summary: {succeeded}/{} succeeded", selected.len());
    assert_eq!(
        succeeded,
        selected.len(),
        "all diverse YouTube search results should download"
    );
}
