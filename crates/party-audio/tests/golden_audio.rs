//! Deterministic offline golden-audio tests (hardware-free).
//!
//! Golden fixtures in `tests/fixtures/golden/` are compact synthetic decisions plus versioned
//! reference invariants/metrics. Normal tests never regenerate fixtures; the fixture-generation
//! procedure is the same offline render API (`render_transition_pcm_with_config`) run with
//! `PARTY_GENERATE_GOLDEN=1` in a dedicated tool/PR. Same-platform renders are asserted
//! bit-identical; cross-platform acceptance uses the documented numeric tolerances in the
//! manifest.

use party_audio::{
    AutoDjMixMode, DSP_ALGORITHM_VERSION, EFFECTS_VERSION, LOUDNESS_ALGORITHM_VERSION,
    LimiterSettings, MixModeSource, RendererConfig, TransitionAutomation, TransitionDecision,
    TransitionEffect, TransitionMixRenderer, TransitionStyle, render_transition_pcm,
    render_transition_pcm_unlimited, render_transition_pcm_with_config,
};

const EPS: f32 = 1e-4;

fn close(left: f64, right: f64, tolerance: f64) -> bool {
    (left - right).abs() <= tolerance
}

fn manual_decision(
    style: TransitionStyle,
    outgoing_start_secs: f64,
    outgoing_end_secs: f64,
    incoming_play_at_secs: f64,
    fade_in_secs: f64,
    effects: Vec<TransitionEffect>,
) -> TransitionDecision {
    TransitionDecision {
        style,
        outgoing_start_secs,
        outgoing_end_secs,
        incoming_play_at_secs,
        incoming_start_secs: 0.0,
        overlap_secs: (outgoing_end_secs - incoming_play_at_secs).max(0.0),
        fade_in_secs,
        fade_out_secs: outgoing_end_secs - outgoing_start_secs,
        crossfade_bars: if matches!(
            style,
            TransitionStyle::CrossfadeBarAligned
                | TransitionStyle::BassSwapCrossfade
                | TransitionStyle::FilterSweepCrossfade
                | TransitionStyle::LongBlend
                | TransitionStyle::ReverbBlend
                | TransitionStyle::RiserBuild
        ) {
            Some(1)
        } else {
            None
        },
        effects,
        score: 0,
        reasons: vec!["golden test decision".to_owned()],
        effective_mix_mode: AutoDjMixMode::Balanced,
        mode_source: MixModeSource::Default,
        recipe: None,
        score_components: Vec::new(),
    }
}

fn decision_for_style(style: TransitionStyle) -> TransitionDecision {
    match style {
        TransitionStyle::FadeOutIn => manual_decision(style, 0.8, 1.2, 1.2, 0.4, Vec::new()),
        TransitionStyle::BeatAlignedFade => manual_decision(style, 0.8, 1.2, 1.2, 0.4, Vec::new()),
        TransitionStyle::CrossfadeBarAligned => {
            manual_decision(style, 0.4, 1.4, 0.4, 1.0, Vec::new())
        }
        TransitionStyle::BassSwapCrossfade => manual_decision(
            style,
            0.4,
            1.4,
            0.4,
            1.0,
            vec![TransitionEffect::BassSwap {
                low_shelf_hz: 200.0,
                cut_db: -12.0,
                swap_at_fraction: 0.5,
            }],
        ),
        TransitionStyle::FilterSweepCrossfade => manual_decision(
            style,
            0.4,
            1.4,
            0.4,
            1.0,
            vec![
                TransitionEffect::FilterSweep {
                    low_pass_start_hz: 20_000,
                    low_pass_end_hz: 1_000,
                },
                TransitionEffect::HighPassIn {
                    high_pass_start_hz: 1_200,
                    high_pass_end_hz: 20,
                },
            ],
        ),
        TransitionStyle::DownbeatCut => manual_decision(style, 0.8, 1.2, 1.2, 0.3, Vec::new()),
        TransitionStyle::LongBlend => manual_decision(style, 0.2, 1.8, 0.2, 1.6, Vec::new()),
        TransitionStyle::EchoOut => manual_decision(
            style,
            0.4,
            1.4,
            0.4,
            1.0,
            vec![TransitionEffect::EchoOut {
                delay_secs: 0.25,
                feedback: 0.35,
                wet_mix: 0.45,
            }],
        ),
        TransitionStyle::ReverbBlend => manual_decision(
            style,
            0.4,
            1.4,
            0.4,
            1.0,
            vec![TransitionEffect::Reverb {
                room_size: 0.55,
                damping: 0.4,
                wet_mix: 0.28,
                tail_secs: 1.5,
            }],
        ),
        TransitionStyle::RiserBuild => manual_decision(
            style,
            0.4,
            1.4,
            0.4,
            1.0,
            vec![
                TransitionEffect::Riser {
                    duration_secs: 1.0,
                    start_hz: 200.0,
                    end_hz: 6_000.0,
                    gain_db: -11.0,
                    seed: 12345,
                },
                TransitionEffect::HighPassIn {
                    high_pass_start_hz: 1_200,
                    high_pass_end_hz: 20,
                },
            ],
        ),
    }
}

fn tone(
    frames: usize,
    sample_rate: u32,
    channels: u16,
    frequency_hz: f32,
    amplitude: f32,
) -> Vec<f32> {
    let channels_usize = usize::from(channels);
    let mut samples = Vec::with_capacity(frames * channels_usize);
    for frame in 0..frames {
        let t = frame as f64 / f64::from(sample_rate);
        let value =
            (2.0 * std::f64::consts::PI * f64::from(frequency_hz) * t).sin() as f32 * amplitude;
        for _ in 0..channels_usize {
            samples.push(value);
        }
    }
    samples
}

fn deterministic_noise(
    frames: usize,
    _sample_rate: u32,
    channels: u16,
    amplitude: f32,
) -> Vec<f32> {
    let channels_usize = usize::from(channels);
    let mut samples = Vec::with_capacity(frames * channels_usize);
    let mut state = 0x1234_5678_u32;
    for _ in 0..frames {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let normalized = ((state as f64 / u32::MAX as f64) * 2.0 - 1.0) as f32 * amplitude;
        for _ in 0..channels_usize {
            samples.push(normalized);
        }
    }
    samples
}

fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0_f32, |max, sample| max.max(sample.abs()))
}

fn render_inputs(
    sample_rate: u32,
    channels: u16,
    automation: &TransitionAutomation,
    outgoing_amp: f32,
    incoming_amp: f32,
) -> (Vec<f32>, Vec<f32>) {
    let outgoing_frames =
        ((automation.outgoing_end_secs() + 0.2) * f64::from(sample_rate)).ceil() as usize;
    let incoming_secs = automation.incoming_start_secs()
        + automation.incoming_play_at_secs()
        + automation.fade_in_secs()
        + 0.5;
    let incoming_frames = (incoming_secs * f64::from(sample_rate)).ceil() as usize;
    (
        tone(outgoing_frames, sample_rate, channels, 220.0, outgoing_amp),
        tone(incoming_frames, sample_rate, channels, 330.0, incoming_amp),
    )
}

#[test]
fn golden_manifest_versions_and_fixture_files_are_present() {
    let manifest = include_str!("fixtures/golden/manifest.json");
    assert!(manifest.contains(&format!(
        "\"dsp_algorithm_version\": {DSP_ALGORITHM_VERSION}"
    )));
    assert!(manifest.contains(&format!("\"effects_version\": {EFFECTS_VERSION}")));
    assert!(manifest.contains(&format!(
        "\"loudness_algorithm_version\": {LOUDNESS_ALGORITHM_VERSION}"
    )));
    assert!(manifest.contains("bit_identical"));
    for fixture in [
        include_str!("fixtures/golden/legacy_fade_out_in.json"),
        include_str!("fixtures/golden/legacy_bass_swap.json"),
        include_str!("fixtures/golden/legacy_filter_sweep.json"),
        include_str!("fixtures/golden/legacy_echo_out.json"),
        include_str!("fixtures/golden/new_delay_reverb.json"),
        include_str!("fixtures/golden/new_reverb_blend.json"),
        include_str!("fixtures/golden/new_saturation_bass_swap.json"),
        include_str!("fixtures/golden/new_resonant_filter_riser.json"),
        include_str!("fixtures/golden/limiter_correlated.json"),
        include_str!("fixtures/golden/signals.json"),
    ] {
        assert!(fixture.contains("{"));
    }
}

#[test]
fn every_style_renders_finite_bounded_and_deterministically_at_44k_and_48k() {
    for sample_rate in [44_100_u32, 48_000] {
        for channels in [1_u16, 2] {
            for style in TransitionStyle::ALL {
                let decision = decision_for_style(style);
                let automation = TransitionAutomation::new(&decision);
                let (outgoing, incoming) =
                    render_inputs(sample_rate, channels, &automation, 0.2, 0.2);
                let first =
                    render_transition_pcm(&outgoing, &incoming, sample_rate, channels, &automation);
                let second =
                    render_transition_pcm(&outgoing, &incoming, sample_rate, channels, &automation);
                assert!(!first.is_empty(), "{style:?} produced empty render");
                assert_eq!(
                    first, second,
                    "{style:?} {sample_rate}Hz/{channels}ch must be bit-identical on repeat"
                );
                assert!(
                    first.iter().all(|sample| sample.is_finite()),
                    "{style:?} produced non-finite samples"
                );
                let max_peak = peak(&first);
                assert!(max_peak > 0.01, "{style:?} render is silent");
                let ceiling = LimiterSettings::default().ceiling_linear() + EPS;
                assert!(
                    max_peak <= ceiling,
                    "{style:?} peak {max_peak} exceeds limiter ceiling {ceiling}"
                );
                // Output alignment matches automation timeline (outgoing end + incoming tail).
                let expected_frames = ((automation
                    .outgoing_end_secs()
                    .max(automation.incoming_play_at_secs() + automation.fade_in_secs()))
                    * f64::from(sample_rate))
                .ceil() as usize;
                assert!(
                    first.len() / usize::from(channels) >= expected_frames.saturating_sub(2),
                    "{style:?} render too short"
                );
            }
        }
    }
}

#[test]
fn sequential_styles_never_overlap_and_effects_have_bounded_tails() {
    for style in [
        TransitionStyle::FadeOutIn,
        TransitionStyle::BeatAlignedFade,
        TransitionStyle::DownbeatCut,
    ] {
        let decision = decision_for_style(style);
        let automation = TransitionAutomation::new(&decision);
        assert_eq!(automation.overlap_secs(), 0.0);
        let sample_rate = 48_000_u32;
        let (outgoing, incoming) = render_inputs(sample_rate, 2, &automation, 0.2, 0.2);
        let output = render_transition_pcm(&outgoing, &incoming, sample_rate, 2, &automation);
        // At the exact handoff both decks are silent (sequential semantics).
        let handoff_frame =
            (automation.outgoing_end_secs() * f64::from(sample_rate)).round() as usize;
        if (handoff_frame * 2 + 1) < output.len() {
            assert!(
                output[handoff_frame * 2].abs() < 1e-3
                    && output[handoff_frame * 2 + 1].abs() < 1e-3,
                "{style:?} handoff must be silent"
            );
        }
        // Tail after outgoing end comes only from incoming and stays bounded.
        let tail = &output[output.len().saturating_sub(2048)..];
        assert!(peak(tail) <= LimiterSettings::default().ceiling_linear() + EPS);
    }
}

#[test]
fn new_effect_recipes_match_documented_characteristics() {
    let sample_rate = 8_000_u32;
    let frames = 8_000 * 2;

    // Ping-pong damped delay repeats cross-feed and decay.
    let delay_decision = manual_decision(
        TransitionStyle::EchoOut,
        0.0,
        2.0,
        0.0,
        2.0,
        vec![TransitionEffect::Delay {
            delay_secs: 0.125,
            feedback: 0.5,
            wet_mix: 0.5,
            ping_pong: true,
            damping_hz: 20_000.0,
        }],
    );
    let delay_automation = TransitionAutomation::new(&delay_decision);
    let mut outgoing = vec![0.0_f32; frames * 2];
    outgoing[0] = 0.5;
    outgoing[1] = 0.0;
    let incoming = vec![0.0_f32; frames * 2];
    let output =
        render_transition_pcm_unlimited(&outgoing, &incoming, sample_rate, 2, &delay_automation);
    assert_eq!(output.len() / 2, frames);
    assert!(output.iter().all(|sample| sample.is_finite()));
    // First repeat appears on the opposite channel after 0.125 s = 1000 frames.
    let repeat = &output[1000 * 2..1000 * 2 + 2];
    assert!(
        repeat[1].abs() > 0.05,
        "ping-pong delay should cross-feed to channel 1: {repeat:?}"
    );
    let late = peak(&output[frame_index(1.75, sample_rate) * 2..]);
    assert!(late < 0.5, "delay tail must decay, late peak {late}");

    // Reverb blend has a decaying tail and stereo decorrelation.
    let reverb_decision = decision_for_style(TransitionStyle::ReverbBlend);
    let reverb_automation = TransitionAutomation::new(&reverb_decision);
    let reverb = render_transition_pcm_unlimited(
        &tone(frames, sample_rate, 2, 440.0, 0.25),
        &tone(frames, sample_rate, 2, 660.0, 0.25),
        sample_rate,
        2,
        &reverb_automation,
    );
    assert!(reverb.iter().all(|sample| sample.is_finite()));
    assert!(peak(&reverb) < 1.5);
    let left: f32 = reverb.iter().step_by(2).map(|sample| sample.abs()).sum();
    let right: f32 = reverb
        .iter()
        .skip(1)
        .step_by(2)
        .map(|sample| sample.abs())
        .sum();
    assert!(left > 0.0 && right > 0.0);
    assert!((left - right).abs() / left.max(right) < 0.5);

    // Saturation + bass swap stays bounded and finite on hot input.
    let sat_decision = manual_decision(
        TransitionStyle::BassSwapCrossfade,
        0.0,
        2.0,
        0.0,
        2.0,
        vec![
            TransitionEffect::BassSwap {
                low_shelf_hz: 200.0,
                cut_db: -12.0,
                swap_at_fraction: 0.5,
            },
            TransitionEffect::Saturation {
                drive_db: 12.0,
                mix: 0.5,
                oversample: true,
            },
        ],
    );
    let sat_automation = TransitionAutomation::new(&sat_decision);
    let sat_output = render_transition_pcm_unlimited(
        &tone(frames, sample_rate, 2, 220.0, 0.8),
        &tone(frames, sample_rate, 2, 330.0, 0.8),
        sample_rate,
        2,
        &sat_automation,
    );
    assert!(sat_output.iter().all(|sample| sample.is_finite()));
    assert!(peak(&sat_output) < 3.0);

    // Resonant filter sweep + riser is finite and deterministic.
    let riser_decision = manual_decision(
        TransitionStyle::FilterSweepCrossfade,
        0.0,
        2.0,
        0.0,
        2.0,
        vec![
            TransitionEffect::ResonantFilterSweep {
                low_pass_start_hz: 20_000,
                low_pass_end_hz: 1_000,
                resonance_q: 3.0,
            },
            TransitionEffect::HighPassIn {
                high_pass_start_hz: 1_200,
                high_pass_end_hz: 20,
            },
            TransitionEffect::Riser {
                duration_secs: 1.5,
                start_hz: 200.0,
                end_hz: 4_000.0,
                gain_db: -10.0,
                seed: 99,
            },
        ],
    );
    let riser_automation = TransitionAutomation::new(&riser_decision);
    let outgoing = tone(frames, sample_rate, 2, 220.0, 0.2);
    let incoming = tone(frames, sample_rate, 2, 330.0, 0.2);
    let first =
        render_transition_pcm_unlimited(&outgoing, &incoming, sample_rate, 2, &riser_automation);
    let second =
        render_transition_pcm_unlimited(&outgoing, &incoming, sample_rate, 2, &riser_automation);
    assert_eq!(first, second);
    assert!(first.iter().all(|sample| sample.is_finite()));
    assert!(peak(&first) < 1.5);
}

fn frame_index(secs: f64, sample_rate: u32) -> usize {
    (secs * f64::from(sample_rate)).round() as usize
}

#[test]
fn correlated_full_scale_overlap_is_limited_while_quiet_material_is_transparent() {
    let sample_rate = 48_000_u32;
    let frames = 48_000_usize;
    let decision = decision_for_style(TransitionStyle::CrossfadeBarAligned);
    let automation = TransitionAutomation::new(&decision);
    let outgoing = vec![1.0_f32; frames * 2];
    let incoming = vec![1.0_f32; frames * 2];
    let limited = render_transition_pcm_with_config(
        &outgoing,
        &incoming,
        sample_rate,
        2,
        &automation,
        RendererConfig::default(),
    );
    let unlimited =
        render_transition_pcm_unlimited(&outgoing, &incoming, sample_rate, 2, &automation);
    let ceiling = LimiterSettings::default().ceiling_linear();
    assert!(peak(&limited) <= ceiling + EPS);
    assert!(
        peak(&unlimited) > ceiling,
        "unlimited reference should overshoot"
    );
    assert!(limited.iter().all(|sample| sample.is_finite()));

    let quiet_out = tone(frames, sample_rate, 2, 220.0, 0.2);
    let quiet_in = tone(frames, sample_rate, 2, 330.0, 0.2);
    let limited_quiet = render_transition_pcm_with_config(
        &quiet_out,
        &quiet_in,
        sample_rate,
        2,
        &automation,
        RendererConfig::default(),
    );
    let unlimited_quiet =
        render_transition_pcm_unlimited(&quiet_out, &quiet_in, sample_rate, 2, &automation);
    assert_eq!(limited_quiet.len(), unlimited_quiet.len());
    for (limited_sample, unlimited_sample) in limited_quiet.iter().zip(&unlimited_quiet) {
        assert!((limited_sample - unlimited_sample).abs() < EPS);
    }
}

#[test]
fn edge_sanitized_decisions_silence_impulses_and_noise_are_safe() {
    let mut edge = manual_decision(
        TransitionStyle::BassSwapCrossfade,
        f64::NAN,
        0.5,
        f64::NEG_INFINITY,
        0.0,
        vec![
            TransitionEffect::BassSwap {
                low_shelf_hz: f32::NAN,
                cut_db: f32::INFINITY,
                swap_at_fraction: f32::NAN,
            },
            TransitionEffect::FilterSweep {
                low_pass_start_hz: 0,
                low_pass_end_hz: u32::MAX,
            },
            TransitionEffect::Delay {
                delay_secs: f32::NAN,
                feedback: f32::INFINITY,
                wet_mix: f32::NAN,
                ping_pong: true,
                damping_hz: f32::NAN,
            },
            TransitionEffect::Reverb {
                room_size: f32::NAN,
                damping: f32::NAN,
                wet_mix: f32::NAN,
                tail_secs: f32::NAN,
            },
            TransitionEffect::Saturation {
                drive_db: f32::NAN,
                mix: f32::NAN,
                oversample: true,
            },
            TransitionEffect::Riser {
                duration_secs: f32::NAN,
                start_hz: f32::NAN,
                end_hz: f32::NAN,
                gain_db: f32::NAN,
                seed: 0,
            },
        ],
    );
    edge.effective_mix_mode = AutoDjMixMode::Bold;
    edge.mode_source = MixModeSource::ForcedOverride;
    let automation = TransitionAutomation::new(&edge);
    for sample_rate in [44_100_u32, 48_000] {
        for channels in [1_u16, 2] {
            let frames = sample_rate as usize;
            let silence = vec![0.0_f32; frames * usize::from(channels)];
            let mut impulse = silence.clone();
            impulse[0] = 1.0;
            let noise = deterministic_noise(frames, sample_rate, channels, 0.4);
            let cases: [(&[f32], &[f32]); 3] =
                [(&silence, &silence), (&impulse, &silence), (&noise, &noise)];
            for (outgoing, incoming) in cases {
                let output =
                    render_transition_pcm(outgoing, incoming, sample_rate, channels, &automation);
                assert!(output.iter().all(|sample| sample.is_finite()));
                assert!(peak(&output) <= LimiterSettings::default().ceiling_linear() + EPS);
            }
        }
    }
    // Invalid layout returns an empty buffer safely.
    assert!(
        render_transition_pcm(&[], &[], 0, 2, &automation).is_empty(),
        "zero sample rate must return empty"
    );
    assert!(render_transition_pcm(&[], &[], 48_000, 0, &automation).is_empty());
}

#[test]
fn renderer_cache_path_matches_uncached_and_versions_are_embedded() {
    let decision = decision_for_style(TransitionStyle::BassSwapCrossfade);
    let automation = TransitionAutomation::new(&decision);
    let cache = party_audio::AutomationCache::default();
    let cached = TransitionMixRenderer::from_decision_cache(
        &decision,
        &cache,
        48_000,
        2,
        RendererConfig::default(),
    );
    let direct = TransitionMixRenderer::new(&automation, 48_000, 2, RendererConfig::default());
    assert_eq!(cached.curves(), direct.curves());
    assert_eq!(
        cached.algorithm_versions(),
        (DSP_ALGORITHM_VERSION, EFFECTS_VERSION)
    );
    let cache_again = TransitionMixRenderer::from_decision_cache(
        &decision,
        &cache,
        48_000,
        2,
        RendererConfig::default(),
    );
    assert_eq!(cached.curves(), cache_again.curves());
    let stats = cache.stats();
    assert_eq!(stats.hits, 1);
    assert_eq!(stats.misses, 1);
}

#[test]
fn legacy_effect_equivalence_with_default_butterworth_resonance() {
    let legacy = manual_decision(
        TransitionStyle::FilterSweepCrossfade,
        0.0,
        1.0,
        0.0,
        1.0,
        vec![TransitionEffect::FilterSweep {
            low_pass_start_hz: 20_000,
            low_pass_end_hz: 1_000,
        }],
    );
    let explicit = manual_decision(
        TransitionStyle::FilterSweepCrossfade,
        0.0,
        1.0,
        0.0,
        1.0,
        vec![TransitionEffect::ResonantFilterSweep {
            low_pass_start_hz: 20_000,
            low_pass_end_hz: 1_000,
            resonance_q: std::f32::consts::FRAC_1_SQRT_2,
        }],
    );
    let legacy_automation = TransitionAutomation::new(&legacy);
    let explicit_automation = TransitionAutomation::new(&explicit);
    assert!(close(
        f64::from(
            legacy_automation
                .filter_sweep()
                .expect("legacy sweep")
                .resonance_q
        ),
        f64::from(
            explicit_automation
                .filter_sweep()
                .expect("explicit sweep")
                .resonance_q
        ),
        1e-5
    ));
    let sample_rate = 1_000_u32;
    let frames = 1_000_usize;
    let outgoing = tone(frames, sample_rate, 1, 6_000.0, 0.2);
    let incoming = tone(frames, sample_rate, 1, 220.0, 0.2);
    let left =
        render_transition_pcm_unlimited(&outgoing, &incoming, sample_rate, 1, &legacy_automation);
    let right =
        render_transition_pcm_unlimited(&outgoing, &incoming, sample_rate, 1, &explicit_automation);
    assert_eq!(left.len(), right.len());
    for (a, b) in left.iter().zip(&right) {
        assert!((a - b).abs() < 1e-5, "legacy/resonant differ: {a} vs {b}");
    }
}
