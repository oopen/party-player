use std::collections::BTreeMap;

use party_core::autofill::{
    AutoFillAnalysisState, AutoFillCandidate, AutoFillHistoryEntry, AutoFillInput,
    AutoFillRemovalPolicy, AutoFillRemovalReason, AutoFillTier, TrackKey, TrackLikeStats,
    history_scores, is_recent_repeat, liked_artist_scores, normalize_artist_key, select_auto_fill,
};
use proptest::prelude::*;

fn key_strategy() -> impl Strategy<Value = TrackKey> {
    (
        prop::sample::select(vec!["local", "youtube", "soundcloud"]),
        0u8..10,
    )
        .prop_map(|(provider, id)| TrackKey::new(provider, format!("track-{id}")))
}

fn artist_strategy() -> impl Strategy<Value = Option<String>> {
    prop::option::of(prop::sample::select(vec![
        "Artist A",
        "artist  a",
        "Artist B",
        "DJ C",
        " ",
    ]))
    .prop_map(|value| value.map(str::to_owned))
}

type CandidateFields = (String, Option<String>, bool, u8, f32);

fn candidate_fields_strategy() -> impl Strategy<Value = CandidateFields> {
    (
        "[A-Za-z0-9 ]{1,12}",
        artist_strategy(),
        any::<bool>(),
        0u8..3,
        prop_oneof![Just(f32::NAN), Just(f32::INFINITY), 0.0f32..=1.0],
    )
}

fn history_entry_strategy() -> impl Strategy<Value = AutoFillHistoryEntry> {
    (key_strategy(), 0u64..100, 0u32..4).prop_map(|(key, played_at_secs, play_count)| {
        AutoFillHistoryEntry {
            provider: key.provider,
            source_id: key.source_id,
            played_at_secs,
            play_count,
        }
    })
}

fn input_strategy() -> impl Strategy<Value = AutoFillInput> {
    (
        prop::collection::btree_map(key_strategy(), candidate_fields_strategy(), 0..10),
        prop::collection::vec((key_strategy(), 0u32..6, 0u32..5), 0..8),
        prop::collection::vec(history_entry_strategy(), 0..30),
        prop::option::of(key_strategy()),
        prop::collection::vec(key_strategy(), 0..3),
        any::<bool>(),
        any::<u64>(),
    )
        .prop_map(
            |(candidate_map, like_rows, history, current, pending, enabled, seed)| {
                let candidates = candidate_map
                    .into_iter()
                    .map(
                        |(key, (title, artist, playable, state, confidence))| AutoFillCandidate {
                            provider: key.provider,
                            source_id: key.source_id,
                            title,
                            artist,
                            playable,
                            analysis_state: match state {
                                0 => AutoFillAnalysisState::Pending,
                                1 => AutoFillAnalysisState::Analyzed,
                                _ => AutoFillAnalysisState::Failed,
                            },
                            analysis_confidence: confidence,
                        },
                    )
                    .collect();
                let mut likes: BTreeMap<TrackKey, TrackLikeStats> = BTreeMap::new();
                for (key, like_count, distinct_likers) in like_rows {
                    likes.insert(key, TrackLikeStats::new(like_count, distinct_likers));
                }
                AutoFillInput {
                    candidates,
                    likes,
                    history,
                    current,
                    pending,
                    auto_fill_enabled: enabled,
                    selection_seed: seed,
                }
            },
        )
}

fn has_eligible_liked_artist(input: &AutoFillInput) -> bool {
    let artist_scores = liked_artist_scores(&input.candidates, &input.likes);
    input.candidates.iter().any(|candidate| {
        let key = candidate.key();
        let artist_known = candidate
            .artist
            .as_deref()
            .and_then(normalize_artist_key)
            .and_then(|artist| artist_scores.get(&artist))
            .is_some_and(|score| score.like_total > 0);
        key.is_valid()
            && candidate.playable
            && candidate.analysis_state != AutoFillAnalysisState::Failed
            && !is_recent_repeat(&key, &input.history, input.current.as_ref(), &input.pending)
            && artist_known
    })
}

proptest! {
    #[test]
    fn selection_is_deterministic_under_input_permutations(input in input_strategy(), rotation in any::<usize>()) {
        let expected = select_auto_fill(&input);
        let mut permuted = input.clone();
        permuted.candidates.reverse();
        let history_len = permuted.history.len().max(1);
        permuted.history.rotate_left(rotation % history_len);
        let actual = select_auto_fill(&permuted);
        prop_assert_eq!(actual, expected.clone());

        let mut reversed = input.clone();
        reversed.candidates.reverse();
        reversed.history.reverse();
        prop_assert_eq!(select_auto_fill(&reversed), expected);
    }

    #[test]
    fn selection_invariants_hold(input in input_strategy()) {
        let choice = select_auto_fill(&input);
        if !input.auto_fill_enabled {
            prop_assert!(choice.is_none());
        }
        let liked_eligible = input.auto_fill_enabled && has_eligible_liked_artist(&input);
        if liked_eligible {
            prop_assert!(choice.is_some());
            prop_assert_eq!(choice.as_ref().map(|choice| choice.score.tier), Some(AutoFillTier::LikedArtist));
        }
        if let Some(choice) = choice {
            let key = choice.key();
            prop_assert!(key.is_valid());
            prop_assert!(!is_recent_repeat(
                &key,
                &input.history,
                input.current.as_ref(),
                &input.pending
            ));
            prop_assert!(choice.score.analysis_confidence.is_finite());
            let candidates: Vec<_> = input
                .candidates
                .iter()
                .filter(|candidate| candidate.key() == key)
                .collect();
            prop_assert!(!candidates.is_empty());
            let playable = candidates.iter().any(|candidate| candidate.playable);
            let failed = candidates
                .iter()
                .all(|candidate| candidate.analysis_state == AutoFillAnalysisState::Failed);
            prop_assert!(playable);
            prop_assert!(!failed);
            match choice.score.tier {
                AutoFillTier::LikedArtist => prop_assert!(choice.score.artist_like_total > 0),
                AutoFillTier::HistoryFallback => {
                    prop_assert!(!liked_eligible);
                    prop_assert!(history_scores(&input.history).contains_key(&key));
                }
            }
        } else {
            prop_assert!(!liked_eligible);
        }
    }

    #[test]
    fn removal_policy_is_monotonic_and_respects_started_playback(
        pending in any::<bool>(),
        started in any::<bool>(),
        submitted in any::<bool>(),
        user_pending in any::<bool>(),
        user_analysis in any::<bool>(),
        better in any::<bool>(),
        replacement_used in any::<bool>(),
    ) {
        let policy = AutoFillRemovalPolicy {
            pending_auto_filled: pending,
            playback_started: started,
            user_proposal_submitted: submitted,
            user_proposal_pending: user_pending,
            user_track_analysis_changed: user_analysis,
            better_candidate_available: better,
            replacement_already_used: replacement_used,
        };
        let decision = policy.decide();
        if !pending || started {
            prop_assert!(decision.is_none());
        } else if submitted || user_pending {
            prop_assert_eq!(decision, Some(AutoFillRemovalReason::UserProposal));
        } else if user_analysis {
            prop_assert_eq!(decision, Some(AutoFillRemovalReason::UserTrackAnalysis));
        } else if better {
            prop_assert_eq!(decision, Some(AutoFillRemovalReason::BetterCandidate));
            prop_assert_eq!(
                policy.replacement_allowed(AutoFillRemovalReason::BetterCandidate),
                !replacement_used
            );
        } else {
            prop_assert!(decision.is_none());
        }
    }
}
