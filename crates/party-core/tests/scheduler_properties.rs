use std::collections::{BTreeMap, BTreeSet};

use party_core::{CoreError, FairTurnScheduler, ParticipantId, ProposalId, TrackRef};
use proptest::prelude::*;

proptest! {
    #[test]
    fn rounds_are_fair_and_bounded(
        pending_counts in prop::collection::vec(0usize..=3, 1..=6),
        requested_rounds in 1usize..=4,
    ) {
        let ids: Vec<ParticipantId> = (0..pending_counts.len())
            .map(|index| ParticipantId::new(format!("p{index}")))
            .collect();
        let mut scheduler = FairTurnScheduler::new(ids.clone(), 3).expect("valid scheduler");
        let mut expected: BTreeMap<ParticipantId, usize> = BTreeMap::new();
        let mut sequence = 0usize;

        for (index, count) in pending_counts.iter().enumerate() {
            expected.insert(ids[index].clone(), *count);
            for _ in 0..*count {
                scheduler
                    .submit_proposal(
                        &ids[index],
                        ProposalId::new(format!("proposal-{sequence}")),
                        TrackRef::new("test", format!("track-{sequence}")),
                    )
                    .expect("within pending cap");
                sequence += 1;
            }
        }

        for round_index in 0..requested_rounds {
            if expected.values().all(|count| *count == 0) {
                prop_assert_eq!(
                    scheduler.start_next_round().unwrap_err(),
                    CoreError::NoEligibleParticipants
                );
                break;
            }

            let round = scheduler.start_next_round().expect("eligible proposals exist");
            prop_assert_eq!(round.number as usize, round_index + 1);

            // Eligible order is the current rotation filtered to non-empty queues.
            let expected_eligible: Vec<ParticipantId> = scheduler
                .rotation_order()
                .into_iter()
                .filter(|participant| expected.get(participant).copied().unwrap_or(0) > 0)
                .collect();
            prop_assert_eq!(&round.eligible_order, &expected_eligible);

            let mut seen = BTreeSet::new();
            let mut actual_order = Vec::new();
            while let Some(turn) = scheduler.next_turn().expect("active round") {
                prop_assert_eq!(turn.round, round.number);
                prop_assert_eq!(&turn.participant, &turn.proposal.participant);
                prop_assert!(seen.insert(turn.participant.clone()), "one turn per participant per round");
                let remaining = expected
                    .get_mut(&turn.participant)
                    .expect("participant is known");
                prop_assert!(*remaining > 0, "turn granted only with a pending proposal");
                *remaining -= 1;
                actual_order.push(turn.participant);
            }

            prop_assert_eq!(actual_order, round.eligible_order);
            prop_assert!(!scheduler.is_round_active());
            prop_assert_eq!(scheduler.total_pending(), expected.values().sum::<usize>());
            prop_assert!(scheduler.current_round().is_none());
            prop_assert_eq!(scheduler.next_turn().unwrap_err(), CoreError::NoActiveRound);
        }
    }
}

#[test]
fn rotation_visits_every_participant_as_starter() {
    let ids: Vec<ParticipantId> = ["a", "b", "c", "d"]
        .iter()
        .map(|id| ParticipantId::new(*id))
        .collect();
    let mut scheduler = FairTurnScheduler::new(ids.clone(), 4).expect("valid scheduler");

    let mut starters = Vec::new();
    for round in 0..ids.len() {
        for (index, participant) in ids.iter().enumerate() {
            scheduler
                .submit_proposal(
                    participant,
                    ProposalId::new(format!("p-{index}-{round}")),
                    TrackRef::new("test", "t"),
                )
                .expect("accepted");
        }
        let started = scheduler.start_next_round().expect("round starts");
        starters.push(started.eligible_order[0].clone());
        while scheduler.next_turn().expect("active round").is_some() {}
    }

    let expected: Vec<ParticipantId> = vec![
        ParticipantId::new("a"),
        ParticipantId::new("b"),
        ParticipantId::new("c"),
        ParticipantId::new("d"),
    ];
    assert_eq!(starters, expected);
}
