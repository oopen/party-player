use std::collections::BTreeSet;

use party_core::{GraceWindow, ParticipantId, PlaybackId, SkipMotion, SkipVoteChoice, VoteOutcome};
use proptest::prelude::*;

fn voter(index: usize) -> ParticipantId {
    ParticipantId::new(format!("p{index}"))
}

proptest! {
    #[test]
    fn outcome_matches_strict_majority_of_all_eligible_voters(
        active in 1usize..=7,
        ballots in prop::collection::vec(any::<bool>(), 1..=7),
    ) {
        let voters: BTreeSet<ParticipantId> = (0..active).map(voter).collect();
        let choices: Vec<bool> = ballots.iter().copied().cycle().take(active).collect();
        let mut motion = SkipMotion::open(
            PlaybackId::new("pb-1"),
            0.0,
            None,
            voters,
            GraceWindow::default(),
        )
        .expect("motion opens immediately");
        prop_assert_eq!(motion.required_grace_secs(), 0.0);

        for (index, yes) in choices.iter().enumerate() {
            if motion.outcome() == VoteOutcome::Open {
                let choice = if *yes { SkipVoteChoice::Yes } else { SkipVoteChoice::No };
                let outcome = motion.cast_vote(&voter(index), choice).expect("eligible voter");
                prop_assert_eq!(outcome, motion.outcome());
            }
        }

        let yes_count = choices.iter().filter(|yes| **yes).count();
        let expected = if yes_count * 2 > active {
            VoteOutcome::Passed
        } else {
            VoteOutcome::Rejected
        };

        prop_assert_eq!(motion.outcome(), expected);
        prop_assert!(motion.votes_cast() <= active);
        prop_assert_eq!(motion.yes_votes() + motion.no_votes(), motion.votes_cast());
        if motion.outcome() == VoteOutcome::Passed {
            prop_assert!(motion.yes_votes() * 2 > motion.eligible_count());
        }
    }

    #[test]
    fn a_passed_motion_never_has_a_non_majority(
        active in 1usize..=12,
        yes_voters in 0usize..=12,
    ) {
        let yes_count = yes_voters.min(active);
        let voters: BTreeSet<ParticipantId> = (0..active).map(voter).collect();
        let mut motion = SkipMotion::open(
            PlaybackId::new("pb-2"),
            0.0,
            Some(200.0),
            voters,
            GraceWindow::default(),
        )
        .expect("motion opens immediately");
        prop_assert_eq!(motion.required_grace_secs(), 0.0);

        for index in 0..yes_count {
            if motion.is_open() {
                motion
                    .cast_vote(&voter(index), SkipVoteChoice::Yes)
                    .expect("eligible");
            }
        }

        if motion.outcome() == VoteOutcome::Passed {
            prop_assert!(yes_count * 2 > active);
        } else {
            prop_assert!(yes_count * 2 <= active || motion.outcome() == VoteOutcome::Open);
        }
    }
}

#[test]
fn non_votes_never_make_a_motion_pass() {
    let voters: BTreeSet<ParticipantId> = (0..5).map(voter).collect();
    let mut motion = SkipMotion::open(
        PlaybackId::new("pb-3"),
        0.0,
        None,
        voters,
        GraceWindow::default(),
    )
    .expect("motion opens immediately");
    assert_eq!(motion.required_grace_secs(), 0.0);

    // Two yes out of five is not enough: 2 * 2 = 4 is not > 5.
    assert_eq!(
        motion.cast_vote(&voter(0), SkipVoteChoice::Yes).unwrap(),
        VoteOutcome::Open
    );
    assert_eq!(
        motion.cast_vote(&voter(1), SkipVoteChoice::Yes).unwrap(),
        VoteOutcome::Open
    );
    assert_eq!(motion.outcome(), VoteOutcome::Open);
    assert_eq!(motion.expire(), VoteOutcome::Expired);
    assert_eq!(motion.outcome(), VoteOutcome::Expired);
}
