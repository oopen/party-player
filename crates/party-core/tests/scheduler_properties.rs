use std::collections::{HashMap, HashSet};

use party_core::{FairTurnScheduler, ParticipantId, ProposalId, TrackRef};
use proptest::prelude::*;

proptest! {
    #[test]
    fn sliding_rounds_keep_one_title_per_participant_and_nondecreasing_rounds(
        counts in prop::collection::vec(0usize..=5, 1..=6),
    ) {
        let ids: Vec<ParticipantId> = (0..counts.len())
            .map(|index| ParticipantId::new(format!("p{index}")))
            .collect();
        let mut scheduler = FairTurnScheduler::new(ids.clone(), usize::MAX).expect("valid");
        let mut sequence = 0usize;
        for (index, count) in counts.iter().enumerate() {
            for _ in 0..*count {
                scheduler
                    .submit_proposal(
                        &ids[index],
                        ProposalId::new(format!("p-{sequence}")),
                        TrackRef::new("test", format!("track-{sequence}")),
                    )
                    .expect("unlimited submissions");
                sequence += 1;
            }
        }

        let ranked = scheduler.ranked_pending_with_round();
        prop_assert_eq!(ranked.len(), sequence);
        let mut last_round = 0u32;
        let mut seen_per_round: HashMap<u32, HashSet<ParticipantId>> = HashMap::new();
        let mut seen_ids = HashSet::new();
        for (round, proposal) in &ranked {
            prop_assert!(*round >= last_round);
            last_round = *round;
            prop_assert!(seen_ids.insert(proposal.id.clone()));
            let members = seen_per_round.entry(*round).or_default();
            prop_assert!(members.insert(proposal.participant.clone()));
        }

        // Popping turns preserves every proposal exactly once, with nondecreasing rounds.
        let mut popped = Vec::new();
        let mut popped_rounds = Vec::new();
        while let Some(turn) = scheduler.next_turn().expect("turn") {
            popped.push(turn.proposal.id.clone());
            popped_rounds.push(turn.round);
            if popped.len() > sequence + 1 {
                break;
            }
        }
        prop_assert_eq!(popped.len(), sequence);
        prop_assert!(popped_rounds.windows(2).all(|pair| pair[0] <= pair[1]));
        prop_assert_eq!(popped.len(), popped.iter().collect::<HashSet<_>>().len());
        prop_assert!(scheduler.next_turn().expect("idle").is_none());
        prop_assert_eq!(scheduler.total_pending(), 0);
    }

    #[test]
    fn removal_frees_slots_and_is_deterministic(
        counts in prop::collection::vec(0usize..=3, 1..=5),
        victim_seed in 0usize..8,
    ) {
        let ids: Vec<ParticipantId> = (0..counts.len())
            .map(|index| ParticipantId::new(format!("p{index}")))
            .collect();
        let build = || {
            let mut scheduler = FairTurnScheduler::new(ids.clone(), usize::MAX).expect("valid");
            let mut sequence = 0usize;
            for (index, count) in counts.iter().enumerate() {
                for _ in 0..*count {
                    scheduler
                        .submit_proposal(
                            &ids[index],
                            ProposalId::new(format!("p-{sequence}")),
                            TrackRef::new("test", format!("track-{sequence}")),
                        )
                        .expect("submit");
                    sequence += 1;
                }
            }
            scheduler
        };
        let mut first = build();
        let mut second = build();
        prop_assert_eq!(first.ranked_pending_with_round(), second.ranked_pending_with_round());

        let victim = &ids[victim_seed % ids.len()];
        prop_assert_eq!(
            first.remove_participant(victim),
            second.remove_participant(victim)
        );
        prop_assert_eq!(first.ranked_pending_with_round(), second.ranked_pending_with_round());
        prop_assert!(first
            .ranked_pending()
            .iter()
            .all(|proposal| &proposal.participant != victim));
        prop_assert_eq!(first.pending_count(victim), None);

        // Removed participant can rejoin and gets a fresh slot without duplicates.
        first.add_participant(victim.clone()).expect("readd");
        first
            .submit_proposal(
                victim,
                ProposalId::new("readded"),
                TrackRef::new("test", "readded"),
            )
            .expect("readded proposal");
        let pending = first.ranked_pending_with_round();
        let ids_in_queue: Vec<&ProposalId> = pending.iter().map(|(_, p)| &p.id).collect();
        let unique: HashSet<&ProposalId> = ids_in_queue.iter().copied().collect();
        prop_assert_eq!(ids_in_queue.len(), unique.len());
        let mut seen: HashMap<u32, HashSet<ParticipantId>> = HashMap::new();
        for (round, proposal) in pending {
            let members = seen.entry(round).or_default();
            prop_assert!(members.insert(proposal.participant));
        }
    }
}
