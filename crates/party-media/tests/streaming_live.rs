//! Live network probes for progressive (growing-file) downloads (ignored by default).
//!
//! Run with:
//! `cargo test -p party-media --test streaming_live -- --ignored --nocapture`

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use party_media::{
    InnertubeProvider, MAX_AUDIO_BYTES, MediaError, SearchRequest, SoundCloudAnonProvider,
    SoundCloudDownloadStart,
};

#[test]
#[ignore = "requires outbound network access to SoundCloud and YouTube"]
fn live_streaming_downloads_publish_bytes_before_completion() {
    // SoundCloud: the progress callback pauses briefly after the first published bytes so the
    // growing-file reader can observe data while the job is still active.
    let soundcloud = SoundCloudAnonProvider::new().expect("soundcloud init");
    let results = soundcloud
        .search(SearchRequest::new("daft punk", 5))
        .expect("soundcloud search");
    let mut soundcloud_checked = false;
    for result in results.iter().take(3) {
        let dir = tempfile::tempdir().expect("tempdir");
        let job =
            match soundcloud.start_download_audio(&result.source_id, dir.path(), MAX_AUDIO_BYTES) {
                Ok(SoundCloudDownloadStart::Streaming(job)) => job,
                Ok(SoundCloudDownloadStart::Cached(_)) => continue,
                Err(error) => {
                    println!("soundcloud start failed for {}: {error}", result.title);
                    continue;
                }
            };
        let growing = job.growing_file().clone();
        let temp_path = job.temp_path().to_path_buf();
        let final_path = job.final_path().to_path_buf();
        let mime = job.mime_type().to_owned();
        let gated = Arc::new(AtomicBool::new(false));
        let job_gate = Arc::clone(&gated);
        let handle = thread::spawn(move || {
            job.run(|progress| {
                if progress.bytes > 0 && !job_gate.swap(true, Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(150));
                }
                true
            })
        });
        let mut reader = growing.reader();
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 32 * 1024];
        let mut saw_before_completion = false;
        loop {
            let read = reader
                .read(&mut buffer)
                .expect("read growing soundcloud file");
            if read == 0 {
                break;
            }
            if !growing.is_completed() {
                saw_before_completion = true;
            }
            bytes.extend_from_slice(&buffer[..read]);
        }
        let download = match handle.join().expect("join soundcloud job") {
            Ok(download) => download,
            Err(error) => {
                println!("soundcloud streaming failed for {}: {error}", result.title);
                continue;
            }
        };
        assert!(gated.load(Ordering::SeqCst), "progress callback should run");
        assert!(
            saw_before_completion,
            "reader should receive bytes before download completion"
        );
        assert_eq!(bytes.len() as u64, download.summary.bytes);
        assert_eq!(download.path, final_path);
        assert_eq!(download.mime_type, mime);
        assert!(final_path.is_file());
        assert!(
            !temp_path.exists(),
            "temporary .part file should be renamed"
        );
        assert!(download.duration_secs.is_some());
        println!(
            "soundcloud streaming ok: {} bytes mime={mime} path={}",
            download.summary.bytes,
            final_path.display()
        );
        soundcloud_checked = true;
        break;
    }
    assert!(
        soundcloud_checked,
        "at least one SoundCloud track should stream"
    );

    // YouTube: Opus/WebM progressive job through the innertube-rs session client.
    let youtube = Arc::new(InnertubeProvider::new().expect("innertube init"));
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("video.webm");
    let job = youtube
        .start_streaming_download("A2VpR8HahKc", Some("webm"), &dest, MAX_AUDIO_BYTES)
        .expect("start youtube streaming download");
    let growing = job.growing_file().clone();
    let temp_path = job.temp_path().to_path_buf();
    let mime = job.stream().mime_type.clone();
    let gated = Arc::new(AtomicBool::new(false));
    let job_gate = Arc::clone(&gated);
    let handle = thread::spawn(move || {
        job.run(|progress| {
            if progress.bytes > 0 && !job_gate.swap(true, Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(150));
            }
            true
        })
    });
    let mut reader = growing.reader();
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 32 * 1024];
    let mut saw_before_completion = false;
    loop {
        let read = reader.read(&mut buffer).expect("read growing youtube file");
        if read == 0 {
            break;
        }
        if !growing.is_completed() {
            saw_before_completion = true;
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    let downloaded = handle
        .join()
        .expect("join youtube job")
        .expect("youtube download");
    assert!(gated.load(Ordering::SeqCst), "progress callback should run");
    assert!(
        saw_before_completion,
        "reader should receive YouTube bytes before completion"
    );
    assert_eq!(bytes.len() as u64, downloaded.summary.bytes);
    assert!(mime.starts_with("audio/webm"));
    assert!(dest.is_file());
    assert!(!temp_path.exists());
    println!(
        "youtube streaming ok: {} bytes mime={mime} path={}",
        downloaded.summary.bytes,
        dest.display()
    );
}

#[test]
#[ignore = "requires outbound network access to SoundCloud"]
fn live_streaming_soundcloud_cancellation_cleans_temporary_file() {
    let soundcloud = SoundCloudAnonProvider::new().expect("soundcloud init");
    let results = soundcloud
        .search(SearchRequest::new("daft punk", 5))
        .expect("soundcloud search");
    let mut checked = false;
    for result in results.iter().take(3) {
        let dir = tempfile::tempdir().expect("tempdir");
        let job =
            match soundcloud.start_download_audio(&result.source_id, dir.path(), MAX_AUDIO_BYTES) {
                Ok(SoundCloudDownloadStart::Streaming(job)) => job,
                Ok(SoundCloudDownloadStart::Cached(_)) => continue,
                Err(_) => continue,
            };
        let growing = job.growing_file().clone();
        let temp_path = job.temp_path().to_path_buf();
        let error = job
            .run(|progress| progress.segments_completed == 0 && progress.bytes < 100_000)
            .expect_err("download should be cancelled");
        assert!(matches!(error, MediaError::Cancelled), "got {error}");
        assert!(
            !temp_path.exists(),
            "cancelled download should remove temp file"
        );
        assert!(growing.failure().is_some());
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .collect();
        assert!(leftovers.is_empty(), "leftover files: {leftovers:?}");
        println!("soundcloud streaming cancellation ok for {}", result.title);
        checked = true;
        break;
    }
    assert!(
        checked,
        "at least one SoundCloud track should start streaming"
    );
}
