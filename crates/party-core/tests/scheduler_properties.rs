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

    #[test]
    fn removal_at_any_cursor_position_preserves_fair_remaining_turns(
        pending_counts in prop::collection::vec(0usize..=3, 1..=6),
        victim_seed in 0usize..6,
        turns_before in 0usize..=6,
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

        let victim = ids[victim_seed % ids.len()].clone();
        let mut original_eligible = Vec::new();
        if scheduler.total_pending() > 0 {
            original_eligible = scheduler
                .start_next_round()
                .expect("pending proposals exist")
                .eligible_order;
        }

        let turns_before = turns_before.min(original_eligible.len());
        let mut played = Vec::new();
        for _ in 0..turns_before {
            let turn = scheduler
                .next_turn()
                .expect("active round")
                .expect("eligible turn");
            played.push(turn.participant.clone());
            let remaining = expected
                .get_mut(&turn.participant)
                .expect("participant is known");
            prop_assert!(*remaining > 0);
            *remaining -= 1;
        }

        prop_assert!(scheduler.remove_participant(&victim));
        prop_assert!(!scheduler.remove_participant(&victim));
        prop_assert!(!scheduler.rotation_order().contains(&victim));
        prop_assert_eq!(scheduler.pending_count(&victim), None);
        prop_assert_eq!(scheduler.pending_for(&victim), None);
        expected.insert(victim.clone(), 0);
        prop_assert_eq!(scheduler.total_pending(), expected.values().sum::<usize>());

        let expected_remaining: Vec<ParticipantId> = original_eligible
            .iter()
            .skip(played.len())
            .filter(|participant| **participant != victim)
            .cloned()
            .collect();
        let mut actual_remaining = Vec::new();
        if !original_eligible.is_empty() {
            while let Some(turn) = scheduler.next_turn().expect("round state") {
                prop_assert_ne!(&turn.participant, &victim);
                actual_remaining.push(turn.participant.clone());
                let remaining = expected
                    .get_mut(&turn.participant)
                    .expect("participant is known");
                prop_assert!(*remaining > 0);
                *remaining -= 1;
            }
        }
        prop_assert_eq!(actual_remaining, expected_remaining);
        prop_assert!(!scheduler.is_round_active());
        prop_assert_eq!(scheduler.total_pending(), expected.values().sum::<usize>());

        for (participant, count) in &expected {
            if participant == &victim {
                continue;
            }
            prop_assert_eq!(scheduler.pending_count(participant), Some(*count));
        }

        if expected.values().any(|count| *count > 0) {
            let next_round = scheduler.start_next_round().expect("remaining proposals exist");
            prop_assert!(!next_round.eligible_order.contains(&victim));
            while let Some(turn) = scheduler.next_turn().expect("active round") {
                prop_assert_ne!(&turn.participant, &victim);
                let remaining = expected
                    .get_mut(&turn.participant)
                    .expect("participant is known");
                prop_assert!(*remaining > 0);
                *remaining -= 1;
            }
        }
        prop_assert_eq!(scheduler.total_pending(), expected.values().sum::<usize>());
    }

    #[test]
    fn removed_participant_can_be_readded_at_any_phase(
        pending_counts in prop::collection::vec(0usize..=2, 1..=4),
        victim_seed in 0usize..4,
        turns_before in 0usize..=4,
    ) {
        let ids: Vec<ParticipantId> = (0..pending_counts.len())
            .map(|index| ParticipantId::new(format!("p{index}")))
            .collect();
        let mut scheduler = FairTurnScheduler::new(ids.clone(), 3).expect("valid scheduler");
        let mut sequence = 0usize;
        for (index, count) in pending_counts.iter().enumerate() {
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
        let victim = ids[victim_seed % ids.len()].clone();
        let eligible = if scheduler.total_pending() > 0 {
            scheduler
                .start_next_round()
                .expect("pending proposals exist")
                .eligible_order
        } else {
            Vec::new()
        };
        for _ in 0..turns_before.min(eligible.len()) {
            scheduler
                .next_turn()
                .expect("active round")
                .expect("eligible turn");
        }

        prop_assert!(scheduler.remove_participant(&victim));
        scheduler
            .add_participant(victim.clone())
            .expect("removed participant can be added again");
        prop_assert_eq!(scheduler.pending_count(&victim), Some(0));
        prop_assert_eq!(
            scheduler
                .rotation_order()
                .iter()
                .filter(|participant| **participant == victim)
                .count(),
            1
        );
        if scheduler.is_round_active() {
            let still_eligible = scheduler
                .current_round()
                .is_some_and(|round| round.eligible_order.contains(&victim));
            prop_assert!(!still_eligible);
            while let Some(turn) = scheduler.next_turn().expect("active round") {
                prop_assert_ne!(&turn.participant, &victim);
            }
        }

        scheduler
            .submit_proposal(
                &victim,
                ProposalId::new(format!("readded-{sequence}")),
                TrackRef::new("test", "track-readded"),
            )
            .expect("readded participant can propose");
        let round = scheduler.start_next_round().expect("readded proposal exists");
        prop_assert!(round.eligible_order.contains(&victim));
        let mut victim_turns = 0;
        while let Some(turn) = scheduler.next_turn().expect("active round") {
            if turn.participant == victim {
                victim_turns += 1;
            }
        }
        prop_assert_eq!(victim_turns, 1);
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
