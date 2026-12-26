use std::collections::{BTreeMap, VecDeque};

use party_core::{FairTurnScheduler, ParticipantId, Proposal, ProposalId, TrackRef};
use proptest::prelude::*;

fn ranked_reference(
    join_order: &[ParticipantId],
    played: &BTreeMap<ParticipantId, u64>,
    last_seq: &BTreeMap<ParticipantId, Option<u64>>,
    pending: &BTreeMap<ParticipantId, VecDeque<Proposal>>,
) -> (Vec<ParticipantId>, Vec<Proposal>) {
    let mut ranked_participants: Vec<ParticipantId> = join_order
        .iter()
        .filter(|participant| {
            pending
                .get(*participant)
                .is_some_and(|queue| !queue.is_empty())
        })
        .cloned()
        .collect();
    ranked_participants.sort_by_key(|participant| {
        let join_index = join_order
            .iter()
            .position(|candidate| candidate == participant)
            .unwrap_or(usize::MAX);
        (
            played.get(participant).copied().unwrap_or(0),
            last_seq.get(participant).copied().flatten(),
            join_index,
        )
    });
    let ranked_proposals = ranked_participants
        .iter()
        .flat_map(|participant| {
            pending
                .get(participant)
                .map(|queue| queue.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        })
        .collect();
    (ranked_participants, ranked_proposals)
}

proptest! {
    #[test]
    fn dynamic_ranking_matches_reference_model_across_completions(
        pending_counts in prop::collection::vec(0usize..=3, 1..=6),
        completion_flags in prop::collection::vec(any::<bool>(), 1..=40),
    ) {
        let ids: Vec<ParticipantId> = (0..pending_counts.len())
            .map(|index| ParticipantId::new(format!("p{index}")))
            .collect();
        let mut scheduler = FairTurnScheduler::new(ids.clone(), 3).expect("valid scheduler");
        let mut played: BTreeMap<ParticipantId, u64> =
            ids.iter().map(|id| (id.clone(), 0)).collect();
        let mut last_seq: BTreeMap<ParticipantId, Option<u64>> =
            ids.iter().map(|id| (id.clone(), None)).collect();
        let mut pending: BTreeMap<ParticipantId, VecDeque<Proposal>> =
            ids.iter().map(|id| (id.clone(), VecDeque::new())).collect();
        let mut next_play_seq = 0u64;
        let mut sequence = 0usize;

        for (index, count) in pending_counts.iter().enumerate() {
            for _ in 0..*count {
                let proposal = scheduler
                    .submit_proposal(
                        &ids[index],
                        ProposalId::new(format!("proposal-{sequence}")),
                        TrackRef::new("test", format!("track-{sequence}")),
                    )
                    .expect("within pending cap");
                pending
                    .get_mut(&ids[index])
                    .expect("known participant")
                    .push_back(proposal);
                sequence += 1;
            }
        }

        for complete in completion_flags {
            let (expected_participants, expected_proposals) =
                ranked_reference(&ids, &played, &last_seq, &pending);
            let current_participants = scheduler.ranked_participants();
            let current_proposals = scheduler.ranked_pending();
            let current_next = scheduler.next_pending_proposal();
            prop_assert_eq!(&current_participants, &expected_participants);
            prop_assert_eq!(&current_proposals, &expected_proposals);
            prop_assert_eq!(current_next.as_ref(), expected_proposals.first());
            prop_assert_eq!(scheduler.total_pending(), expected_proposals.len());
            for id in &ids {
                prop_assert_eq!(
                    scheduler.pending_count(id),
                    Some(pending.get(id).map_or(0, VecDeque::len))
                );
                prop_assert_eq!(scheduler.played_count(id), Some(played[id]));
            }

            let Some(expected_next) = expected_proposals.first() else {
                prop_assert!(scheduler.next_turn().expect("no pending").is_none());
                break;
            };
            let turn = scheduler
                .next_turn()
                .expect("turn grant")
                .expect("pending proposal exists");
            prop_assert_eq!(&turn.participant, &expected_next.participant);
            prop_assert_eq!(&turn.proposal, expected_next);
            let expected_participant = expected_participants
                .first()
                .expect("ranked participant exists")
                .clone();
            prop_assert_eq!(turn.participant, expected_participant.clone());
            let popped = pending
                .get_mut(&expected_participant)
                .expect("known participant")
                .pop_front()
                .expect("pending proposal");
            prop_assert_eq!(popped, turn.proposal);

            prop_assert_eq!(
                scheduler.total_pending(),
                pending.values().map(VecDeque::len).sum::<usize>()
            );
            if complete {
                prop_assert!(scheduler.record_play_completed(&expected_participant));
                *played.get_mut(&expected_participant).expect("known participant") += 1;
                last_seq.insert(expected_participant.clone(), Some(next_play_seq));
                next_play_seq += 1;
            }
            prop_assert_eq!(
                scheduler.played_count(&expected_participant),
                Some(played[&expected_participant])
            );
        }
    }

    #[test]
    fn removal_and_readdition_reset_state_and_keep_queue_consistent(
        pending_counts in prop::collection::vec(0usize..=3, 1..=6),
        victim_seed in 0usize..6,
        turns_before in 0usize..=8,
        complete_every_other in any::<bool>(),
    ) {
        let ids: Vec<ParticipantId> = (0..pending_counts.len())
            .map(|index| ParticipantId::new(format!("p{index}")))
            .collect();
        let mut scheduler = FairTurnScheduler::new(ids.clone(), 3).expect("valid scheduler");
        let mut join_order = ids.clone();
        let mut played: BTreeMap<ParticipantId, u64> =
            ids.iter().map(|id| (id.clone(), 0)).collect();
        let mut last_seq: BTreeMap<ParticipantId, Option<u64>> =
            ids.iter().map(|id| (id.clone(), None)).collect();
        let mut pending: BTreeMap<ParticipantId, VecDeque<Proposal>> =
            ids.iter().map(|id| (id.clone(), VecDeque::new())).collect();
        let mut next_play_seq = 0u64;
        let mut sequence = 0usize;

        for (index, count) in pending_counts.iter().enumerate() {
            for _ in 0..*count {
                let proposal = scheduler
                    .submit_proposal(
                        &ids[index],
                        ProposalId::new(format!("proposal-{sequence}")),
                        TrackRef::new("test", format!("track-{sequence}")),
                    )
                    .expect("within pending cap");
                pending
                    .get_mut(&ids[index])
                    .expect("known participant")
                    .push_back(proposal);
                sequence += 1;
            }
        }

        for turn_index in 0..turns_before {
            let (_, expected_proposals) = ranked_reference(&join_order, &played, &last_seq, &pending);
            let Some(expected_next) = expected_proposals.first() else {
                break;
            };
            let turn = scheduler
                .next_turn()
                .expect("turn grant")
                .expect("pending proposal exists");
            prop_assert_eq!(&turn.proposal, expected_next);
            pending
                .get_mut(&turn.participant)
                .expect("known participant")
                .pop_front();
            if complete_every_other && turn_index % 2 == 0 {
                prop_assert!(scheduler.record_play_completed(&turn.participant));
                *played.get_mut(&turn.participant).expect("known participant") += 1;
                last_seq.insert(turn.participant.clone(), Some(next_play_seq));
                next_play_seq += 1;
            }
        }

        let victim = ids[victim_seed % ids.len()].clone();
        prop_assert!(scheduler.remove_participant(&victim));
        prop_assert!(!scheduler.remove_participant(&victim));
        prop_assert_eq!(scheduler.pending_count(&victim), None);
        prop_assert_eq!(scheduler.pending_for(&victim), None);
        prop_assert_eq!(scheduler.played_count(&victim), None);
        prop_assert_eq!(scheduler.participant_priority(&victim), None);
        prop_assert!(!scheduler.rotation_order().contains(&victim));
        join_order.retain(|candidate| candidate != &victim);
        pending.get_mut(&victim).expect("known participant").clear();
        played.remove(&victim);
        last_seq.remove(&victim);

        let (expected_participants, expected_proposals) =
            ranked_reference(&join_order, &played, &last_seq, &pending);
        let current_participants = scheduler.ranked_participants();
        let current_proposals = scheduler.ranked_pending();
        prop_assert_eq!(&current_participants, &expected_participants);
        prop_assert_eq!(&current_proposals, &expected_proposals);
        prop_assert_eq!(
            scheduler.total_pending(),
            pending.values().map(VecDeque::len).sum::<usize>()
        );

        scheduler
            .add_participant(victim.clone())
            .expect("removed participant can be added again");
        prop_assert_eq!(scheduler.played_count(&victim), Some(0));
        prop_assert_eq!(scheduler.pending_count(&victim), Some(0));
        let rotation_order = scheduler.rotation_order();
        prop_assert_eq!(
            rotation_order
                .iter()
                .filter(|participant| **participant == victim)
                .count(),
            1
        );
        prop_assert_eq!(rotation_order.last(), Some(&victim));
        join_order.push(victim.clone());
        played.insert(victim.clone(), 0);
        last_seq.insert(victim.clone(), None);
        pending.insert(victim.clone(), VecDeque::new());

        let refreshed = scheduler
            .submit_proposal(
                &victim,
                ProposalId::new(format!("readded-{sequence}")),
                TrackRef::new("test", "track-readded"),
            )
            .expect("readded participant can propose");
        pending
            .get_mut(&victim)
            .expect("known participant")
            .push_back(refreshed);

        loop {
            let (_, expected_proposals) =
                ranked_reference(&join_order, &played, &last_seq, &pending);
            let current_proposals = scheduler.ranked_pending();
            prop_assert_eq!(&current_proposals, &expected_proposals);
            let Some(expected_next) = expected_proposals.first() else {
                break;
            };
            let turn = scheduler
                .next_turn()
                .expect("turn grant")
                .expect("pending proposal exists");
            prop_assert_eq!(&turn.proposal, expected_next);
            prop_assert_eq!(&turn.participant, &expected_next.participant);
            pending
                .get_mut(&turn.participant)
                .expect("known participant")
                .pop_front();
            // Complete every remaining play so the queue drains deterministically.
            prop_assert!(scheduler.record_play_completed(&turn.participant));
            *played.get_mut(&turn.participant).expect("known participant") += 1;
            last_seq.insert(turn.participant.clone(), Some(next_play_seq));
            next_play_seq += 1;
        }
        prop_assert!(scheduler.next_turn().expect("no pending").is_none());
        prop_assert!(!scheduler.is_round_active());
        prop_assert_eq!(scheduler.total_pending(), 0);
    }

    #[test]
    fn completed_plays_cycle_all_participants_fairly(
        participant_count in 1usize..=6,
        cycles in 1usize..=4,
    ) {
        let ids: Vec<ParticipantId> = (0..participant_count)
            .map(|index| ParticipantId::new(format!("p{index}")))
            .collect();
        let mut scheduler = FairTurnScheduler::new(ids.clone(), 3).expect("valid scheduler");
        let mut sequence = 0usize;

        for cycle in 0..cycles {
            for participant in &ids {
                scheduler
                    .submit_proposal(
                        participant,
                        ProposalId::new(format!("proposal-{sequence}")),
                        TrackRef::new("test", format!("track-{sequence}")),
                    )
                    .expect("within pending cap");
                sequence += 1;
            }

            let mut order = Vec::new();
            while let Some(turn) = scheduler.next_turn().expect("turn grant") {
                prop_assert_eq!(&turn.participant, &turn.proposal.participant);
                prop_assert!(scheduler.record_play_completed(&turn.participant));
                order.push(turn.participant);
            }
            prop_assert_eq!(&order, &ids);
            for participant in &ids {
                prop_assert_eq!(scheduler.played_count(participant), Some((cycle + 1) as u64));
            }
            prop_assert_eq!(scheduler.total_pending(), 0);
        }
    }

    #[test]
    fn deterministic_operations_produce_identical_rankings(
        pending_counts in prop::collection::vec(0usize..=3, 1..=5),
        completion_bits in prop::collection::vec(any::<bool>(), 1..=20),
    ) {
        let ids: Vec<ParticipantId> = (0..pending_counts.len())
            .map(|index| ParticipantId::new(format!("p{index}")))
            .collect();

        fn build(
            ids: &[ParticipantId],
            pending_counts: &[usize],
            completion_bits: &[bool],
        ) -> FairTurnScheduler {
            let mut scheduler = FairTurnScheduler::new(ids.to_vec(), 3).expect("valid scheduler");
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
            for complete in completion_bits {
                let Ok(Some(turn)) = scheduler.next_turn() else {
                    break;
                };
                if *complete {
                    scheduler.record_play_completed(&turn.participant);
                }
            }
            scheduler
        }

        let first = build(&ids, &pending_counts, &completion_bits);
        let second = build(&ids, &pending_counts, &completion_bits);
        prop_assert_eq!(first.rotation_order(), second.rotation_order());
        prop_assert_eq!(first.ranked_participants(), second.ranked_participants());
        prop_assert_eq!(first.ranked_pending(), second.ranked_pending());
        prop_assert_eq!(
            first.next_pending_proposal(),
            second.next_pending_proposal()
        );
        for id in &ids {
            prop_assert_eq!(first.played_count(id), second.played_count(id));
            prop_assert_eq!(
                first.participant_priority(id),
                second.participant_priority(id)
            );
        }
    }
}
