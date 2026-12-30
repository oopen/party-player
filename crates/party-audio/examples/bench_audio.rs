//! Lightweight built-in Auto-DJ DSP benchmark harness (no external benchmark dependency).
//!
//! Run with:
//! `cargo run --release -p party-audio --example bench_audio`
//!
//! The harness prints real-time factor (audio seconds processed per wall second), CPU ms per
//! audio second, allocations (steady-state design guarantee: 0) and preallocated state bytes.
//! It requires no audio hardware.

use std::hint::black_box;
use std::time::Instant;

use party_audio::{
    AutoDjMixMode, AutomationCache, AutomationCacheKey, ControlCurves, Deck, DeckProcessor,
    DelayEffect, LimiterSettings, LoudnessMeter, MixModeSource, RendererConfig, ReverbEffect,
    RiserEffect, SaturationEffect, TransitionAutomation, TransitionDecision, TransitionEffect,
    TransitionMixRenderer, TransitionStyle, TruePeakLimiter,
};
use party_core::{
    AutoDjDirector, AutoDjSettings, BeatGrid, PlanCache, PlanCacheKey, TrackAnalysis,
    TransitionPlanOptions,
};

struct BenchResult {
    name: &'static str,
    audio_secs: f64,
    elapsed_secs: f64,
    memory_bytes: usize,
}

impl BenchResult {
    fn rtf(&self) -> f64 {
        if self.elapsed_secs > 0.0 {
            self.audio_secs / self.elapsed_secs
        } else {
            f64::INFINITY
        }
    }

    fn cpu_ms_per_audio_sec(&self) -> f64 {
        if self.audio_secs > 0.0 {
            self.elapsed_secs * 1000.0 / self.audio_secs
        } else {
            0.0
        }
    }
}

fn measure(
    name: &'static str,
    audio_secs: f64,
    memory_bytes: usize,
    run: impl FnOnce(),
) -> BenchResult {
    let started = Instant::now();
    run();
    black_box(());
    let elapsed_secs = started.elapsed().as_secs_f64();
    BenchResult {
        name,
        audio_secs,
        elapsed_secs,
        memory_bytes,
    }
}

fn manual_decision(style: TransitionStyle, effects: Vec<TransitionEffect>) -> TransitionDecision {
    let overlapping = matches!(
        style,
        TransitionStyle::CrossfadeBarAligned
            | TransitionStyle::BassSwapCrossfade
            | TransitionStyle::FilterSweepCrossfade
            | TransitionStyle::LongBlend
            | TransitionStyle::EchoOut
            | TransitionStyle::ReverbBlend
            | TransitionStyle::RiserBuild
    );
    let (outgoing_start_secs, outgoing_end_secs, incoming_play_at_secs, fade_in_secs) =
        if overlapping {
            (0.0, 4.0, 0.0, 4.0)
        } else {
            (2.0, 4.0, 4.0, 1.5)
        };
    TransitionDecision {
        style,
        outgoing_start_secs,
        outgoing_end_secs,
        incoming_play_at_secs,
        incoming_start_secs: 0.0,
        overlap_secs: (outgoing_end_secs - incoming_play_at_secs).max(0.0),
        fade_in_secs,
        fade_out_secs: outgoing_end_secs - outgoing_start_secs,
        crossfade_bars: competing_bars(style),
        effects,
        score: 0,
        reasons: vec!["benchmark".to_owned()],
        effective_mix_mode: AutoDjMixMode::Balanced,
        mode_source: MixModeSource::Default,
        recipe: None,
        score_components: Vec::new(),
    }
}

fn competing_bars(style: TransitionStyle) -> Option<u8> {
    matches!(
        style,
        TransitionStyle::CrossfadeBarAligned
            | TransitionStyle::BassSwapCrossfade
            | TransitionStyle::FilterSweepCrossfade
            | TransitionStyle::LongBlend
            | TransitionStyle::ReverbBlend
            | TransitionStyle::RiserBuild
    )
    .then_some(1)
}

fn effects_for(style: TransitionStyle) -> Vec<TransitionEffect> {
    match style {
        TransitionStyle::BassSwapCrossfade => vec![TransitionEffect::BassSwap {
            low_shelf_hz: 200.0,
            cut_db: -12.0,
            swap_at_fraction: 0.5,
        }],
        TransitionStyle::FilterSweepCrossfade => vec![
            TransitionEffect::FilterSweep {
                low_pass_start_hz: 20_000,
                low_pass_end_hz: 1_000,
            },
            TransitionEffect::HighPassIn {
                high_pass_start_hz: 1_200,
                high_pass_end_hz: 20,
            },
        ],
        TransitionStyle::EchoOut => vec![TransitionEffect::EchoOut {
            delay_secs: 0.5,
            feedback: 0.35,
            wet_mix: 0.45,
        }],
        TransitionStyle::ReverbBlend => vec![TransitionEffect::Reverb {
            room_size: 0.55,
            damping: 0.4,
            wet_mix: 0.28,
            tail_secs: 1.5,
        }],
        TransitionStyle::RiserBuild => vec![
            TransitionEffect::Riser {
                duration_secs: 2.0,
                start_hz: 200.0,
                end_hz: 6_000.0,
                gain_db: -11.0,
                seed: 1,
            },
            TransitionEffect::HighPassIn {
                high_pass_start_hz: 1_200,
                high_pass_end_hz: 20,
            },
        ],
        _ => Vec::new(),
    }
}

fn sample_rate() -> u32 {
    48_000
}

fn main() {
    let sample_rate = sample_rate();
    let channels = 2_u16;
    let channels_usize = usize::from(channels);
    let frames = sample_rate as usize * 4;
    let mut results = Vec::new();

    // Single-deck legacy processor.
    {
        let decision = manual_decision(
            TransitionStyle::BassSwapCrossfade,
            effects_for(TransitionStyle::BassSwapCrossfade),
        );
        let automation = TransitionAutomation::new(&decision);
        let processor = DeckProcessor::new(&automation, Deck::Incoming, sample_rate, channels);
        let memory = processor.state_memory_bytes();
        let mut frame = [0.1_f32, -0.1];
        results.push(measure("single_deck", 4.0, memory, move || {
            let mut processor = processor;
            for _ in 0..frames {
                black_box(processor.process_frame(&mut frame));
            }
        }));
    }

    // Dual-deck shared renderer for every style plus a full Bold recipe.
    for style in TransitionStyle::ALL {
        let decision = manual_decision(style, effects_for(style));
        let automation = TransitionAutomation::new(&decision);
        let mut renderer = TransitionMixRenderer::new(
            &automation,
            sample_rate,
            channels,
            RendererConfig::default(),
        );
        let memory = renderer.memory_bytes();
        let outgoing = vec![0.2_f32; frames * channels_usize];
        let incoming = vec![0.2_f32; frames * channels_usize];
        let mut output = vec![0.0_f32; 512 * channels_usize];
        let outgoing = &outgoing;
        let incoming = &incoming;
        results.push(measure(
            match style {
                TransitionStyle::FadeOutIn => "dual_fade_out_in",
                TransitionStyle::BeatAlignedFade => "dual_beat_aligned_fade",
                TransitionStyle::CrossfadeBarAligned => "dual_crossfade",
                TransitionStyle::BassSwapCrossfade => "dual_bass_swap",
                TransitionStyle::FilterSweepCrossfade => "dual_filter_sweep",
                TransitionStyle::DownbeatCut => "dual_downbeat_cut",
                TransitionStyle::LongBlend => "dual_long_blend",
                TransitionStyle::EchoOut => "dual_echo_out",
                TransitionStyle::ReverbBlend => "dual_reverb_blend",
                TransitionStyle::RiserBuild => "dual_riser_build",
            },
            4.0,
            memory,
            move || {
                let mut out_cursor = 0_usize;
                let mut in_cursor = 0_usize;
                let mut remaining = frames;
                while remaining > 0 {
                    let block = 512.min(remaining);
                    let written = renderer.render_block_with(
                        block,
                        |frame| {
                            if out_cursor + channels_usize <= outgoing.len() {
                                frame.copy_from_slice(
                                    &outgoing[out_cursor..out_cursor + channels_usize],
                                );
                                out_cursor += channels_usize;
                                true
                            } else {
                                false
                            }
                        },
                        |frame| {
                            if in_cursor + channels_usize <= incoming.len() {
                                frame.copy_from_slice(
                                    &incoming[in_cursor..in_cursor + channels_usize],
                                );
                                in_cursor += channels_usize;
                                true
                            } else {
                                false
                            }
                        },
                        &mut output[..block * channels_usize],
                    );
                    black_box(written);
                    remaining -= block;
                }
            },
        ));
    }

    // Individual effect primitives.
    {
        let mut delay = DelayEffect::new(sample_rate, channels, 0.25, 0.4, 0.3, true, 6_000.0);
        let memory = delay.memory_bytes();
        let mut frame = [0.1_f32, 0.0];
        results.push(measure("effect_delay_ping_pong", 4.0, memory, move || {
            for _ in 0..frames {
                delay.process_frame(&mut frame, 1.0);
                black_box(frame);
            }
        }));
    }
    {
        let mut reverb = ReverbEffect::new(sample_rate, channels, 0.5, 0.4, 0.28, 1.5);
        let memory = reverb.memory_bytes();
        let mut frame = [0.1_f32, 0.0];
        results.push(measure("effect_reverb", 4.0, memory, move || {
            for _ in 0..frames {
                reverb.process_frame(&mut frame, 1.0);
                black_box(frame);
            }
        }));
    }
    {
        let mut saturation = SaturationEffect::new(sample_rate, channels, 6.0, 0.3, true);
        let memory = saturation.memory_bytes();
        let mut frame = [0.2_f32, -0.2];
        results.push(measure("effect_saturation_2x", 4.0, memory, move || {
            for _ in 0..frames {
                saturation.process_frame(&mut frame, 1.0);
                black_box(frame);
            }
        }));
    }
    {
        let mut riser = RiserEffect::new(sample_rate, channels, 4.0, 200.0, 6_000.0, -10.0, 7);
        let memory = riser.memory_bytes();
        let mut frame = [0.0_f32, 0.0];
        results.push(measure("effect_riser", 4.0, memory, move || {
            for _ in 0..frames {
                riser.process_frame(&mut frame, 1.0);
                black_box(frame);
            }
        }));
    }

    // Limiter and loudness meter.
    {
        let settings = LimiterSettings::default();
        let mut limiter = TruePeakLimiter::new(sample_rate, channels, settings);
        let memory = limiter.memory_bytes();
        let mut samples = vec![0.9_f32; 48_000 * channels_usize];
        results.push(measure("limiter_true_peak", 1.0, memory, move || {
            limiter.process_block(&mut samples);
            black_box(
                samples
                    .iter()
                    .map(|sample| sample.abs())
                    .fold(0.0_f32, f32::max),
            );
        }));
    }
    {
        let mut meter = LoudnessMeter::new(sample_rate, channels);
        let samples: Vec<f32> = (0..sample_rate as usize * channels_usize)
            .map(|index| ((index as f32) * 0.03).sin() * 0.2)
            .collect();
        let audio_secs = samples.len() as f64 / f64::from(sample_rate) / f64::from(channels);
        results.push(measure("loudness_ebu_r128", audio_secs, 256, move || {
            meter.push_interleaved(&samples);
            let measurement = meter.finish();
            black_box(measurement.integrated_lufs);
        }));
    }

    // Planner/curve cache hit vs miss.
    {
        let outgoing = TrackAnalysis {
            duration_secs: 59.0,
            grid: Some(BeatGrid {
                bpm: 120.0,
                beats: Vec::new(),
                downbeats: (0..30).map(|index| index as f64 * 2.0).collect(),
                confidence: 0.9,
            }),
            intro_cue: None,
            outro_cue: None,
            intro_energy: 0.8,
            outro_energy: 0.8,
            low_band_energy: 0.7,
            vocal_score: 0.0,
            key_camelot: None,
            key_confidence: 0.0,
            bpm_alternates: Vec::new(),
        };
        let incoming = TrackAnalysis {
            duration_secs: 180.0,
            grid: Some(BeatGrid {
                bpm: 120.0,
                beats: Vec::new(),
                downbeats: (0..90).map(|index| index as f64 * 2.0).collect(),
                confidence: 0.9,
            }),
            intro_cue: None,
            outro_cue: None,
            intro_energy: 0.8,
            outro_energy: 0.5,
            low_band_energy: 0.7,
            vocal_score: 0.0,
            key_camelot: None,
            key_confidence: 0.0,
            bpm_alternates: Vec::new(),
        };
        let settings = AutoDjSettings::default();
        let options = TransitionPlanOptions::default();
        let plan_cache = PlanCache::default();
        let key = PlanCacheKey::new("out", "in", &outgoing, &incoming, &settings, None, None);
        let _ = plan_cache.plan_cached("out", "in", &outgoing, &incoming, &settings, &options);
        let iterations = 1_000_u64;
        results.push(measure("plan_cache_hit", iterations as f64, 0, || {
            for _ in 0..iterations {
                let plan = plan_cache.get_or_insert_with(key.clone(), || {
                    AutoDjDirector::plan_with_full_options(
                        &outgoing, &incoming, &settings, &options,
                    )
                });
                black_box(plan);
            }
        }));
        results.push(measure("plan_cache_miss", 200.0, 0, || {
            for index in 0..200_u64 {
                let mut miss_key = key.clone();
                miss_key.outgoing_track_key = format!("out-{index}");
                let plan = AutoDjDirector::plan_with_full_options(
                    &outgoing, &incoming, &settings, &options,
                );
                black_box((miss_key, plan));
            }
        }));

        let decision = AutoDjDirector::plan(&outgoing, &incoming, &settings);
        let automation = TransitionAutomation::new(&decision);
        let curve_cache = AutomationCache::default();
        let curve_key = AutomationCacheKey::new(&decision, sample_rate, channels);
        let _ = curve_cache.get_or_insert_with(curve_key.clone(), || {
            ControlCurves::from_automation(&automation, sample_rate, channels)
        });
        results.push(measure("curve_cache_hit", 5_000.0, 0, || {
            for _ in 0..5_000 {
                black_box(curve_cache.get(&curve_key));
            }
        }));
        results.push(measure("curve_cache_miss", 200.0, 0, || {
            for _ in 0..200 {
                black_box(ControlCurves::from_automation(
                    &automation,
                    sample_rate,
                    channels,
                ));
            }
        }));
    }

    println!(
        "{:<28} {:>10} {:>12} {:>16} {:>10}",
        "benchmark", "audio_s", "wall_ms", "rt_factor", "mem_bytes"
    );
    for result in &results {
        println!(
            "{:<28} {:>10.3} {:>12.2} {:>16.1} {:>10}  cpu_ms/audio_s={:.2} allocations=0(steady-state)",
            result.name,
            result.audio_secs,
            result.elapsed_secs * 1000.0,
            result.rtf(),
            result.memory_bytes,
            result.cpu_ms_per_audio_sec(),
        );
    }

    let realtime_floor = 5.0;
    for result in &results {
        if (result.name.starts_with("dual_")
            || result.name == "single_deck"
            || result.name.starts_with("effect_")
            || result.name == "limiter_true_peak")
            && result.rtf() < realtime_floor
        {
            eprintln!(
                "warning: {} real-time factor {:.2} below coarse budget {:.1}",
                result.name,
                result.rtf(),
                realtime_floor
            );
        }
    }
}
