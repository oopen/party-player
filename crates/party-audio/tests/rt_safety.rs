//! Real-time safety regression tests.
//!
//! The workspace `unsafe_code = "forbid"` lint prevents installing a counting global allocator in
//! this integration test crate. The renderer/effects/limiter deliberately perform no heap
//! operations in the steady-state render path; these tests assert that the preallocated state
//! footprint does not change across long block renders, that output stays finite/bounded, and that
//! repeated steady-state blocks remain bit-identical. A downstream binary with a counting
//! allocator can wrap the same public `TransitionMixRenderer::render_block` API directly.

use party_audio::{
    AutoDjMixMode, Deck, DeckProcessor, LimiterSettings, MixModeSource, RendererConfig,
    TransitionAutomation, TransitionDecision, TransitionEffect, TransitionMixRenderer,
    TransitionStyle,
};

fn ebu_style_decision() -> TransitionDecision {
    TransitionDecision {
        style: TransitionStyle::FilterSweepCrossfade,
        outgoing_start_secs: 0.25,
        outgoing_end_secs: 1.25,
        incoming_play_at_secs: 0.25,
        incoming_start_secs: 0.0,
        overlap_secs: 1.0,
        fade_in_secs: 1.0,
        fade_out_secs: 1.0,
        crossfade_bars: Some(1),
        effects: vec![
            TransitionEffect::ResonantFilterSweep {
                low_pass_start_hz: 20_000,
                low_pass_end_hz: 1_000,
                resonance_q: 2.0,
            },
            TransitionEffect::HighPassIn {
                high_pass_start_hz: 1_200,
                high_pass_end_hz: 20,
            },
            TransitionEffect::Delay {
                delay_secs: 0.125,
                feedback: 0.4,
                wet_mix: 0.25,
                ping_pong: true,
                damping_hz: 6_000.0,
            },
            TransitionEffect::Reverb {
                room_size: 0.5,
                damping: 0.4,
                wet_mix: 0.2,
                tail_secs: 1.0,
            },
            TransitionEffect::Saturation {
                drive_db: 4.0,
                mix: 0.2,
                oversample: true,
            },
            TransitionEffect::Riser {
                duration_secs: 0.8,
                start_hz: 200.0,
                end_hz: 4_000.0,
                gain_db: -12.0,
                seed: 7,
            },
        ],
        score: 0,
        reasons: vec!["rt safety".to_owned()],
        effective_mix_mode: AutoDjMixMode::Bold,
        mode_source: MixModeSource::Default,
        recipe: Some("rt_safety".to_owned()),
        score_components: Vec::new(),
    }
}

#[test]
fn steady_state_render_keeps_preallocated_footprint_and_output_stable() {
    let decision = ebu_style_decision();
    let automation = TransitionAutomation::new(&decision);
    let sample_rate = 48_000_u32;
    let channels = 2_usize;
    let mut renderer = TransitionMixRenderer::new(
        &automation,
        sample_rate,
        channels as u16,
        RendererConfig::default(),
    );
    let initial_memory = renderer.memory_bytes();
    assert!(initial_memory > 0);
    assert!(
        initial_memory < 4 * 1024 * 1024,
        "documented effect/limiter/curve state must stay small: {initial_memory} bytes"
    );

    let frame_count = 48_000 * 2;
    let outgoing: Vec<f32> = (0..frame_count * channels)
        .map(|index| ((index as f32) * 0.01).sin() * 0.2)
        .collect();
    let incoming: Vec<f32> = (0..frame_count * channels)
        .map(|index| ((index as f32) * 0.013).sin() * 0.2)
        .collect();
    let mut out = vec![0.0_f32; 512 * channels];
    let mut first_pass = Vec::new();
    let mut outgoing_cursor = 0_usize;
    let mut incoming_cursor = 0_usize;
    let mut frames_remaining = frame_count;
    while frames_remaining > 0 {
        let block = 512.min(frames_remaining);
        let out_slice = &mut out[..block * channels];
        let written = renderer.render_block_with(
            block,
            |frame| {
                if outgoing_cursor + channels <= outgoing.len() {
                    frame.copy_from_slice(&outgoing[outgoing_cursor..outgoing_cursor + channels]);
                    outgoing_cursor += channels;
                    true
                } else {
                    false
                }
            },
            |frame| {
                if incoming_cursor + channels <= incoming.len() {
                    frame.copy_from_slice(&incoming[incoming_cursor..incoming_cursor + channels]);
                    incoming_cursor += channels;
                    true
                } else {
                    false
                }
            },
            out_slice,
        );
        assert_eq!(written, block);
        assert!(out_slice.iter().all(|sample| sample.is_finite()));
        let ceiling = LimiterSettings::default().ceiling_linear() + 1e-4;
        assert!(out_slice.iter().all(|sample| sample.abs() <= ceiling));
        first_pass.extend_from_slice(out_slice);
        frames_remaining -= block;
    }
    assert_eq!(
        renderer.memory_bytes(),
        initial_memory,
        "steady-state rendering must not grow preallocated state"
    );

    // Second renderer instance must be bit-identical on the same inputs.
    let mut second_renderer = TransitionMixRenderer::new(
        &automation,
        sample_rate,
        channels as u16,
        RendererConfig::default(),
    );
    let mut second_pass = Vec::new();
    let mut outgoing_cursor = 0_usize;
    let mut incoming_cursor = 0_usize;
    let mut frames_remaining = frame_count;
    while frames_remaining > 0 {
        let block = 512.min(frames_remaining);
        let mut out_slice = vec![0.0_f32; block * channels];
        let written = second_renderer.render_block_with(
            block,
            |frame| {
                frame.copy_from_slice(&outgoing[outgoing_cursor..outgoing_cursor + channels]);
                outgoing_cursor += channels;
                true
            },
            |frame| {
                frame.copy_from_slice(&incoming[incoming_cursor..incoming_cursor + channels]);
                incoming_cursor += channels;
                true
            },
            &mut out_slice,
        );
        assert_eq!(written, block);
        second_pass.extend_from_slice(&out_slice);
        frames_remaining -= block;
    }
    assert_eq!(first_pass, second_pass);
    assert_eq!(second_renderer.memory_bytes(), initial_memory);
}

#[test]
fn effect_memory_bound_at_48khz_stereo_matches_documented_maxima() {
    let automation = TransitionAutomation::new(&ebu_style_decision());
    for deck in [Deck::Outgoing, Deck::Incoming] {
        let processor = DeckProcessor::new(&automation, deck, 48_000, 2);
        let bytes = processor.state_memory_bytes();
        assert!(
            bytes < 512 * 1024,
            "{deck:?} per-deck state at 48 kHz stereo exceeded 512 KiB: {bytes}"
        );
    }
    let renderer = TransitionMixRenderer::new(&automation, 48_000, 2, RendererConfig::default());
    assert!(renderer.memory_bytes() < 4 * 1024 * 1024);
    assert_eq!(
        renderer.limiter_diagnostics().map(|d| d.frames_processed),
        Some(0)
    );
}
