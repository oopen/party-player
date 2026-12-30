//! Fixture tests for the extended pure-Rust Symphonia/Opus format matrix.

use std::fs;
use std::path::{Path, PathBuf};

use party_analysis::{AnalysisEngine, AnalysisOptions};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn copy_fixture(name: &str, dir: &Path) -> PathBuf {
    let destination = dir.join(name);
    fs::copy(fixture(name), &destination).expect("copy fixture");
    destination
}

#[test]
fn extended_format_fixtures_analyze_with_waveform_and_fingerprint() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fixtures = [
        "tone.wav",
        "tone_adpcm.wav",
        "tone.mp3",
        "tone_aac.m4a",
        "tone_alac.m4a",
        "tone.flac",
        "tone.ogg",
        "tone.caf",
        "tone.mkv",
    ];
    for name in fixtures {
        let path = copy_fixture(name, dir.path());
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let outcome = engine
            .analyze_file_with_options_and_waveform(
                &path, None, name, None, None, None, None, false, false,
            )
            .unwrap_or_else(|error| panic!("{name} analysis failed: {error}"));
        assert!(
            outcome.data.duration_secs > 0.2 && outcome.data.duration_secs < 1.0,
            "{name} duration out of range: {}",
            outcome.data.duration_secs
        );
        assert!(
            outcome
                .data
                .audio_fingerprint
                .as_deref()
                .is_some_and(|fingerprint| fingerprint.len() == 64),
            "{name} should have a fingerprint"
        );
        let waveform = outcome
            .waveform
            .unwrap_or_else(|| panic!("{name} should produce waveform in the same decode"));
        assert!(
            waveform.peaks.len() == 128 && waveform.peaks.iter().any(|peak| *peak > 0.0),
            "{name} waveform invalid"
        );
        assert!(
            outcome.data.energy.unwrap_or(0.0) > 0.0,
            "{name} energy should be non-zero"
        );
    }
}

#[test]
fn webm_opus_fixture_uses_unified_single_decode_pipeline() {
    let dir = tempfile::tempdir().expect("tempdir");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
    let path = dir.path().join("opus.webm");
    fs::copy(&source, &path).expect("copy fixture");
    let mut engine = AnalysisEngine::new(AnalysisOptions {
        models_dir: dir.path().join("models"),
        reccobeats_enabled: false,
        local_models_enabled: false,
        allow_audio_upload: false,
    });
    let first = engine
        .analyze_file_with_options_and_waveform(
            &path, None, "Opus", None, None, None, None, false, false,
        )
        .expect("first analysis");
    let second = engine
        .analyze_file_with_options_and_waveform(
            &path, None, "Opus", None, None, None, None, false, false,
        )
        .expect("second analysis");
    assert_eq!(first.data.audio_fingerprint, second.data.audio_fingerprint);
    assert!(
        first
            .data
            .audio_fingerprint
            .as_deref()
            .is_some_and(|fingerprint| fingerprint.len() == 64)
    );
    assert!(first.waveform.is_some());
    assert!(second.waveform.is_some());
    let first_waveform = first.waveform.expect("first waveform");
    assert_eq!(
        first_waveform.peaks.len(),
        usize::from(party_analysis::WAVEFORM_DEFAULT_BINS)
    );
    assert!(first_waveform.duration_secs > 0.4);
}

#[test]
fn analyze_waveform_file_matches_analysis_waveform_and_respects_bins() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = copy_fixture("tone.wav", dir.path());
    let waveform = party_analysis::analyze_waveform_file(&path, 64, None).expect("waveform");
    assert_eq!(waveform.peaks.len(), 64);
    assert!(waveform.peaks.iter().any(|peak| *peak > 0.0));
    let waveform_128 =
        party_analysis::analyze_waveform_cancellable(&path, 128, None).expect("waveform 128");
    assert_eq!(waveform_128.peaks.len(), 128);
    assert!((waveform.duration_secs - waveform_128.duration_secs).abs() < 0.05);
}
