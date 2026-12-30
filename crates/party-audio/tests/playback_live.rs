//! Manual smoke test for real rodio output using the bundled offline fixtures (ignored by
//! default because it needs a working output device).
//!
//! Run with:
//! `PKG_CONFIG_PATH=/tmp/opencode/sysroot/usr/lib64/pkgconfig cargo test -p party-audio \
//!    --features rodio --test playback_live -- --ignored --nocapture --test-threads=1`

#![cfg(feature = "rodio")]

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use party_audio::{
    AudioPlayer, AutoDjMixMode, MixModeSource, TransitionDecision, TransitionEffect,
    TransitionPhase, TransitionStyle,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

#[test]
#[ignore = "requires a working audio output device"]
fn live_playback_webm_opus_and_transition() {
    let webm = fixture("opus_stereo_tone.webm");
    let player = AudioPlayer::new();

    player
        .play_file(&webm, 0.05)
        .expect("play_file should open WebM/Opus");
    thread::sleep(Duration::from_millis(120));
    let status = player.status();
    println!("single WebM/Opus status: {status:?}");
    assert!(status.playing || status.position_secs.unwrap_or(0.0) > 0.0);
    assert!(
        status
            .path
            .as_deref()
            .is_some_and(|path| path.ends_with("opus_stereo_tone.webm"))
    );
    player.stop_with_fade(0.05);
    thread::sleep(Duration::from_millis(150));

    let decision = TransitionDecision {
        style: TransitionStyle::BassSwapCrossfade,
        outgoing_start_secs: 0.10,
        outgoing_end_secs: 0.40,
        incoming_play_at_secs: 0.10,
        incoming_start_secs: 0.0,
        overlap_secs: 0.30,
        fade_in_secs: 0.30,
        fade_out_secs: 0.30,
        crossfade_bars: Some(1),
        effects: vec![TransitionEffect::BassSwap {
            low_shelf_hz: 200.0,
            cut_db: -12.0,
            swap_at_fraction: 0.5,
        }],
        score: 0,
        reasons: vec!["manual smoke test".to_owned()],
        effective_mix_mode: AutoDjMixMode::Balanced,
        mode_source: MixModeSource::Default,
        recipe: None,
        score_components: Vec::new(),
    };
    player
        .play_transition(&webm, &webm, &decision)
        .expect("play_transition should open");
    let mut seen_phases = Vec::new();
    for step in 0..25 {
        thread::sleep(Duration::from_millis(50));
        let transition = player.transition_status();
        let status = player.status();
        println!("step={step} status={status:?} transition={transition:?}");
        if let Some(transition) = transition {
            if seen_phases.last() != Some(&transition.phase) {
                seen_phases.push(transition.phase);
            }
            if transition.phase == TransitionPhase::Finished {
                break;
            }
        }
    }
    println!("observed phases: {seen_phases:?}");
    let status = player.status();
    assert!(status.playing || status.position_secs.unwrap_or(0.0) > 0.0);
    player.stop_with_fade(0.05);
    thread::sleep(Duration::from_millis(150));
    assert!(!player.status().playing);
}
