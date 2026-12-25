use party_core::{
    AutoDjDirector, AutoDjProfile, AutoDjSettings, BeatGrid, TrackAnalysis, TransitionDecision,
    TransitionStyle,
};
use proptest::prelude::*;

const EPS: f64 = 1e-6;

fn grid_for(bpm: f64, duration: f64, confidence: f64) -> BeatGrid {
    let bar_len = 4.0 * 60.0 / bpm;
    let mut downbeats = Vec::new();
    let mut time = 0.0;
    while time <= duration + 1e-9 {
        downbeats.push(time);
        time += bar_len;
    }
    BeatGrid {
        bpm,
        beats: Vec::new(),
        downbeats,
        confidence,
    }
}

fn analysis_strategy() -> impl Strategy<Value = TrackAnalysis> {
    (
        20.0f64..400.0,
        60.0f64..200.0,
        0.0f64..=1.0,
        0.0f32..=1.0,
        0.0f32..=1.0,
        0.0f32..=1.0,
    )
        .prop_map(
            |(duration, bpm, confidence, intro, outro, bass)| TrackAnalysis {
                duration_secs: duration,
                grid: Some(grid_for(bpm, duration, confidence)),
                intro_cue: None,
                intro_energy: intro,
                outro_energy: outro,
                low_band_energy: bass,
            },
        )
}

fn settings_strategy() -> impl Strategy<Value = AutoDjSettings> {
    (0u8..3, 0u8..=5, 0.5f64..=15.0, any::<bool>()).prop_map(
        |(profile, bars, tolerance, intro_cut)| AutoDjSettings {
            profile: match profile {
                0 => AutoDjProfile::Off,
                1 => AutoDjProfile::Smooth,
                _ => AutoDjProfile::Smart,
            },
            intro_cut_enabled: intro_cut,
            crossfade_bars: bars,
            bpm_tolerance_pct: tolerance,
            ..AutoDjSettings::default()
        },
    )
}

fn is_overlap(style: TransitionStyle) -> bool {
    matches!(
        style,
        TransitionStyle::CrossfadeBarAligned
            | TransitionStyle::BassSwapCrossfade
            | TransitionStyle::FilterSweepCrossfade
    )
}

proptest! {
    #[test]
    fn decisions_have_consistent_timing_and_gates(
        outgoing in analysis_strategy(),
        incoming in analysis_strategy(),
        settings in settings_strategy(),
    ) {
        let decision = AutoDjDirector::plan(&outgoing, &incoming, &settings);

        for value in [
            decision.outgoing_start_secs,
            decision.outgoing_end_secs,
            decision.incoming_play_at_secs,
            decision.incoming_start_secs,
            decision.overlap_secs,
            decision.fade_in_secs,
            decision.fade_out_secs,
        ] {
            prop_assert!(value.is_finite(), "timing values must be finite");
            prop_assert!(value >= 0.0, "timing values must be non-negative");
        }

        prop_assert!(decision.outgoing_start_secs <= decision.outgoing_end_secs + EPS);
        prop_assert!(decision.outgoing_end_secs <= outgoing.duration_secs + EPS);
        prop_assert!(decision.incoming_play_at_secs >= decision.outgoing_start_secs - EPS);
        prop_assert!((decision.fade_out_secs - (decision.outgoing_end_secs - decision.outgoing_start_secs)).abs() <= EPS);
        prop_assert!(decision.score >= 0);
        prop_assert!(!decision.reasons.is_empty());

        if is_overlap(decision.style) {
            prop_assert!(decision.overlap_secs >= 2.0 - EPS);
            prop_assert!(decision.overlap_secs <= 6.0 + EPS);
            prop_assert!((decision.incoming_play_at_secs - decision.outgoing_start_secs).abs() <= EPS);
            prop_assert!((decision.outgoing_end_secs - decision.outgoing_start_secs - decision.overlap_secs).abs() <= EPS);
            prop_assert!((decision.fade_in_secs - decision.overlap_secs).abs() <= EPS);
            prop_assert!((decision.fade_out_secs - decision.overlap_secs).abs() <= EPS);
            let bars = decision.crossfade_bars.expect("crossfade exposes its bar count");
            prop_assert!((1..=4).contains(&bars));

            let out_grid = outgoing.grid.as_ref().expect("crossfade needs outgoing grid");
            let in_grid = incoming.grid.as_ref().expect("crossfade needs incoming grid");
            let diff_pct = (out_grid.bpm - in_grid.bpm).abs() / out_grid.bpm * 100.0;
            prop_assert!(diff_pct <= settings.bpm_tolerance_pct + 1e-6);
            prop_assert!(out_grid.confidence >= settings.min_grid_confidence - 1e-9);
            prop_assert!(in_grid.confidence >= settings.min_grid_confidence - 1e-9);
        } else {
            prop_assert_eq!(decision.overlap_secs, 0.0);
            prop_assert!((decision.incoming_play_at_secs - decision.outgoing_end_secs).abs() <= EPS);
            prop_assert!(decision.crossfade_bars.is_none());
        }

        let json = serde_json::to_string(&decision).expect("serializable");
        let decoded: TransitionDecision = serde_json::from_str(&json).expect("deserializable");
        prop_assert_eq!(decoded.style, decision.style);
        prop_assert_eq!(decoded.score, decision.score);
        prop_assert_eq!(decoded.reasons, decision.reasons);
        prop_assert_eq!(decoded.effects, decision.effects);
        prop_assert_eq!(decoded.crossfade_bars, decision.crossfade_bars);
        prop_assert!((decoded.outgoing_start_secs - decision.outgoing_start_secs).abs() <= EPS);
        prop_assert!((decoded.outgoing_end_secs - decision.outgoing_end_secs).abs() <= EPS);
        prop_assert!((decoded.incoming_start_secs - decision.incoming_start_secs).abs() <= EPS);
        prop_assert!((decoded.overlap_secs - decision.overlap_secs).abs() <= EPS);
    }

    #[test]
    fn profile_restrictions_are_respected(
        outgoing in analysis_strategy(),
        incoming in analysis_strategy(),
        mut settings in settings_strategy(),
    ) {
        settings.profile = AutoDjProfile::Off;
        let off = AutoDjDirector::plan(&outgoing, &incoming, &settings);
        prop_assert_eq!(off.style, TransitionStyle::FadeOutIn);

        settings.profile = AutoDjProfile::Smooth;
        let smooth = AutoDjDirector::plan(&outgoing, &incoming, &settings);
        prop_assert!(matches!(
            smooth.style,
            TransitionStyle::FadeOutIn | TransitionStyle::BeatAlignedFade | TransitionStyle::CrossfadeBarAligned
        ));
        prop_assert!(smooth.effects.is_empty());
    }

    #[test]
    fn missing_outgoing_grid_always_falls_back_to_fade_out_in(
        mut outgoing in analysis_strategy(),
        incoming in analysis_strategy(),
        settings in settings_strategy(),
    ) {
        outgoing.grid = None;
        let decision = AutoDjDirector::plan(&outgoing, &incoming, &settings);
        prop_assert_eq!(decision.style, TransitionStyle::FadeOutIn);
        prop_assert_eq!(decision.overlap_secs, 0.0);
        prop_assert!(decision.outgoing_end_secs <= outgoing.duration_secs + EPS);
    }
}
