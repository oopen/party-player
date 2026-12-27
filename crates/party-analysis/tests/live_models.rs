//! Manual/local probe for the ONNX models. Ignored by default because it downloads ~36 MB of
//! model weights into the cache directory on first run.
//!
//! Run with:
//! `PARTY_ANALYSIS_MODELS_DIR=/tmp/opencode/models PARTY_ANALYSIS_AUDIO=/tmp/click120.wav \
//!  cargo test -p party-analysis --test live_models -- --ignored --nocapture`

use std::path::PathBuf;

use party_analysis::{AnalysisEngine, AnalysisOptions};

#[test]
#[ignore]
fn analyzes_audio_with_beat_this_and_panns() {
    let models_dir = std::env::var("PARTY_ANALYSIS_MODELS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/tmp/opencode/models"));
    let audio = std::env::var("PARTY_ANALYSIS_AUDIO")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/tmp/click120.wav"));
    let options = AnalysisOptions {
        models_dir,
        reccobeats_enabled: false,
        local_models_enabled: true,
        allow_audio_upload: false,
    };
    let mut engine = AnalysisEngine::new(options);
    let warm_started = std::time::Instant::now();
    engine.warm_models();
    eprintln!(
        "model warmup took {:.2}s",
        warm_started.elapsed().as_secs_f64()
    );
    let analysis_started = std::time::Instant::now();
    let result = engine
        .analyze_file(&audio, "Click Test", Some("Probe"))
        .expect("analysis should succeed");
    eprintln!(
        "analysis pass took {:.2}s",
        analysis_started.elapsed().as_secs_f64()
    );
    println!(
        "source={} bpm={:?} conf={:.2} downbeats={} beats={} tags={:?} energy={:?} models_error={:?}",
        result.source,
        result.bpm,
        result.bpm_confidence,
        result.downbeats.len(),
        result.beats.len(),
        result.style_tags,
        result.energy,
        engine.models_error()
    );
    assert!(
        result.source.contains("local"),
        "local models should run: {result:?}"
    );
    assert!(result.bpm.is_some(), "bpm expected");
    assert!(!result.downbeats.is_empty(), "downbeats expected");
    assert!(
        !result.style_scores.is_empty(),
        "panns probabilities expected"
    );
}
