//! Deterministic fair-turn scheduler.
//!
//! Rules (validated in the project constitution and `specs/000-foundation/spec.md`):
//! - one turn per participant per round;
//! - the starting position rotates left by one on every new round;
//! - participants without a pending proposal are skipped without blocking others;
//! - each participant has at most `max_pending_per_participant` pending proposals;
//! - participants joining after the first round are appended at the end of the rotation,
//!   after the left rotation, and can receive their first turn in the next round;
//! - within one round, participants receive their oldest pending proposal first.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::ids::{ParticipantId, ProposalId};
use crate::party::{Proposal, TrackRef};

/// Default maximum number of pending proposals per participant.
pub const DEFAULT_MAX_PENDING_PER_PARTICIPANT: usize = 3;

/// A fairness round: the number and the ordered list of eligible participants.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Round {
    /// One-based round number, incremented on each successful `start_next_round`.
    pub number: u32,
    /// Participants that had at least one pending proposal when the round started.
    pub eligible_order: Vec<ParticipantId>,
}

/// A granted turn: one participant plays their oldest pending proposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    /// Round in which the turn was granted.
    pub round: u32,
    /// Participant receiving the turn.
    pub participant: ParticipantId,
    /// Proposal popped from the participant's pending queue.
    pub proposal: Proposal,
}

#[derive(Clone, Debug)]
struct ActiveRound {
    round: Round,
    cursor: usize,
}

/// Pure, deterministic allocator of reading turns.
#[derive(Clone, Debug)]
pub struct FairTurnScheduler {
    max_pending_per_participant: usize,
    /// Rotation order used to build rounds; rotated left at the start of every round after the first.
    base_order: Vec<ParticipantId>,
    /// Participants that joined after the first round; appended after the next rotation.
    newcomers: Vec<ParticipantId>,
    /// Pending proposals per participant, oldest first.
    pending: BTreeMap<ParticipantId, VecDeque<Proposal>>,
    /// Identifiers of all pending proposals (duplicate guard).
    pending_ids: BTreeSet<ProposalId>,
    next_submission_seq: u64,
    rounds_started: u32,
    current_round: Option<ActiveRound>,
}

impl Default for FairTurnScheduler {
    fn default() -> Self {
        Self {
            max_pending_per_participant: DEFAULT_MAX_PENDING_PER_PARTICIPANT,
            base_order: Vec::new(),
            newcomers: Vec::new(),
            pending: BTreeMap::new(),
            pending_ids: BTreeSet::new(),
            next_submission_seq: 0,
            rounds_started: 0,
            current_round: None,
        }
    }
}

impl FairTurnScheduler {
    /// Creates a scheduler with an initial member list and a per-participant pending cap.
    ///
    /// `initial_participants` defines the initial rotation order. Duplicate participants and a
    /// zero cap are rejected.
    pub fn new(
        initial_participants: impl IntoIterator<Item = ParticipantId>,
        max_pending_per_participant: usize,
    ) -> Result<Self, CoreError> {
        if max_pending_per_participant == 0 {
            return Err(CoreError::InvalidPendingLimit);
        }

        let mut base_order = Vec::new();
        let mut pending = BTreeMap::new();
        for participant in initial_participants {
            if pending.contains_key(&participant) {
                return Err(CoreError::DuplicateParticipant(participant));
            }
            base_order.push(participant.clone());
            pending.insert(participant, VecDeque::new());
        }

        Ok(Self {
            max_pending_per_participant,
            base_order,
            newcomers: Vec::new(),
            pending,
            pending_ids: BTreeSet::new(),
            next_submission_seq: 0,
            rounds_started: 0,
            current_round: None,
        })
    }

    /// Registers a new participant.
    ///
    /// Before the first round, the participant is appended to the initial order. After the
    /// first round has started, the participant is appended to the end of the rotation order
    /// when the next round begins (after the left rotation).
    pub fn add_participant(&mut self, id: ParticipantId) -> Result<(), CoreError> {
        if self.pending.contains_key(&id) {
            return Err(CoreError::DuplicateParticipant(id));
        }
        self.pending.insert(id.clone(), VecDeque::new());
        if self.rounds_started == 0 {
            self.base_order.push(id);
        } else {
            self.newcomers.push(id);
        }
        Ok(())
    }

    /// Removes a participant from the rotation, the pending queues and the active round.
    ///
    /// All pending proposals of the participant are discarded and their identifiers are freed
    /// for reuse. If a round is active, the participant is removed from its eligible order and
    /// the cursor is adjusted so that every remaining eligible participant still receives their
    /// turn without being skipped or played twice. A removed participant may be added again with
    /// [`FairTurnScheduler::add_participant`], as a newcomer if a round has already started.
    ///
    /// Returns `true` if the participant was registered.
    pub fn remove_participant(&mut self, participant: &ParticipantId) -> bool {
        let removed_pending = self.pending.remove(participant);
        if let Some(queue) = &removed_pending {
            for proposal in queue {
                self.pending_ids.remove(&proposal.id);
            }
        }
        let in_base_order = remove_all_occurrences(&mut self.base_order, participant);
        let in_newcomers = remove_all_occurrences(&mut self.newcomers, participant);

        let in_active_round = if let Some(active) = self.current_round.as_mut()
            && let Some(index) = active
                .round
                .eligible_order
                .iter()
                .position(|candidate| candidate == participant)
        {
            active.round.eligible_order.remove(index);
            if index < active.cursor {
                active.cursor -= 1;
            }
            active.cursor = active.cursor.min(active.round.eligible_order.len());
            true
        } else {
            false
        };

        removed_pending.is_some() || in_base_order || in_newcomers || in_active_round
    }

    /// Submits a proposal for a participant.
    ///
    /// Fails if the participant is unknown, the proposal id is already pending, or the
    /// participant already holds the maximum number of pending proposals.
    pub fn submit_proposal(
        &mut self,
        participant: &ParticipantId,
        proposal_id: ProposalId,
        track: TrackRef,
    ) -> Result<Proposal, CoreError> {
        let queue = self
            .pending
            .get(participant)
            .ok_or_else(|| CoreError::UnknownParticipant(participant.clone()))?;
        if self.pending_ids.contains(&proposal_id) {
            return Err(CoreError::DuplicateProposal(proposal_id));
        }
        if queue.len() >= self.max_pending_per_participant {
            return Err(CoreError::PendingLimitReached {
                participant: participant.clone(),
                max: self.max_pending_per_participant,
            });
        }

        let proposal = Proposal {
            id: proposal_id.clone(),
            participant: participant.clone(),
            track,
            submitted_seq: self.next_submission_seq,
        };
        self.next_submission_seq += 1;
        self.pending_ids.insert(proposal_id);
        if let Some(queue) = self.pending.get_mut(participant) {
            queue.push_back(proposal.clone());
        }

        Ok(proposal)
    }

    /// Starts the next round and returns its public description.
    ///
    /// The round's eligible order is the rotated rotation order filtered to participants with
    /// at least one pending proposal. If nobody has a pending proposal, the scheduler state is
    /// left untouched and [`CoreError::NoEligibleParticipants`] is returned.
    pub fn start_next_round(&mut self) -> Result<Round, CoreError> {
        if self.current_round.is_some() {
            return Err(CoreError::RoundInProgress);
        }

        let mut candidate_order = self.base_order.clone();
        if self.rounds_started > 0 && !candidate_order.is_empty() {
            candidate_order.rotate_left(1);
        }
        candidate_order.extend(self.newcomers.iter().cloned());

        let eligible_order: Vec<ParticipantId> = candidate_order
            .iter()
            .filter(|participant| {
                self.pending
                    .get(*participant)
                    .is_some_and(|queue| !queue.is_empty())
            })
            .cloned()
            .collect();

        if eligible_order.is_empty() {
            return Err(CoreError::NoEligibleParticipants);
        }

        self.base_order = candidate_order;
        self.newcomers.clear();
        self.rounds_started += 1;

        let round = Round {
            number: self.rounds_started,
            eligible_order,
        };
        self.current_round = Some(ActiveRound {
            round: round.clone(),
            cursor: 0,
        });
        Ok(round)
    }

    /// Grants the next turn of the active round.
    ///
    /// Returns `Ok(None)` when the round is complete (the active round is then cleared). The
    /// caller may start the next round afterwards.
    pub fn next_turn(&mut self) -> Result<Option<Turn>, CoreError> {
        let Some(active) = self.current_round.as_ref() else {
            return Err(CoreError::NoActiveRound);
        };
        let round_number = active.round.number;
        let eligible_len = active.round.eligible_order.len();
        let mut cursor = active.cursor;
        let mut found: Option<(ParticipantId, Proposal)> = None;

        while cursor < eligible_len {
            let participant = active.round.eligible_order[cursor].clone();
            cursor += 1;
            let popped = self
                .pending
                .get_mut(&participant)
                .and_then(VecDeque::pop_front);
            if let Some(proposal) = popped {
                self.pending_ids.remove(&proposal.id);
                found = Some((participant, proposal));
                break;
            }
        }

        if let Some((participant, proposal)) = found {
            if let Some(active) = self.current_round.as_mut() {
                active.cursor = cursor;
            }
            Ok(Some(Turn {
                round: round_number,
                participant,
                proposal,
            }))
        } else {
            self.current_round = None;
            Ok(None)
        }
    }

    /// Returns the active round, if any.
    #[must_use]
    pub fn current_round(&self) -> Option<&Round> {
        self.current_round.as_ref().map(|active| &active.round)
    }

    /// Returns whether a round is currently in progress.
    #[must_use]
    pub fn is_round_active(&self) -> bool {
        self.current_round.is_some()
    }

    /// Returns the rotation order that will be used to build the next round (before the left
    /// rotation) followed by newcomers waiting for the next round.
    #[must_use]
    pub fn rotation_order(&self) -> Vec<ParticipantId> {
        let mut order = self.base_order.clone();
        order.extend(self.newcomers.iter().cloned());
        order
    }

    /// Returns the configured pending-proposal cap per participant.
    #[must_use]
    pub fn max_pending_per_participant(&self) -> usize {
        self.max_pending_per_participant
    }

    /// Returns the number of pending proposals for a participant, if registered.
    #[must_use]
    pub fn pending_count(&self, participant: &ParticipantId) -> Option<usize> {
        self.pending.get(participant).map(VecDeque::len)
    }

    /// Returns a participant's pending proposals, oldest first.
    #[must_use]
    pub fn pending_for(&self, participant: &ParticipantId) -> Option<Vec<Proposal>> {
        self.pending
            .get(participant)
            .map(|queue| queue.iter().cloned().collect())
    }

    /// Returns the total number of pending proposals across all participants.
    #[must_use]
    pub fn total_pending(&self) -> usize {
        self.pending.values().map(VecDeque::len).sum()
    }
}

fn remove_all_occurrences(order: &mut Vec<ParticipantId>, participant: &ParticipantId) -> bool {
    let before = order.len();
    order.retain(|candidate| candidate != participant);
    order.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pid(id: &str) -> ParticipantId {
        ParticipantId::new(id)
    }

    fn track(source: &str) -> TrackRef {
        TrackRef::new("youtube", source)
    }

    fn scheduler(members: &[&str]) -> FairTurnScheduler {
        FairTurnScheduler::new(members.iter().map(|m| pid(m)), 3).expect("valid scheduler")
    }

    fn submit(s: &mut FairTurnScheduler, member: &str, proposal: &str, source: &str) {
        s.submit_proposal(&pid(member), ProposalId::new(proposal), track(source))
            .expect("proposal accepted");
    }

    #[test]
    fn rejects_zero_pending_limit() {
        assert_eq!(
            FairTurnScheduler::new([pid("a")], 0).unwrap_err(),
            CoreError::InvalidPendingLimit
        );
    }

    #[test]
    fn rejects_duplicate_members_and_proposals() {
        let mut s = scheduler(&["alice"]);
        assert_eq!(
            s.add_participant(pid("alice")).unwrap_err(),
            CoreError::DuplicateParticipant(pid("alice"))
        );
        submit(&mut s, "alice", "prop-1", "t1");
        assert_eq!(
            s.submit_proposal(&pid("alice"), ProposalId::new("prop-1"), track("t2"))
                .unwrap_err(),
            CoreError::DuplicateProposal(ProposalId::new("prop-1"))
        );
        assert_eq!(
            s.submit_proposal(&pid("ghost"), ProposalId::new("prop-x"), track("t3"))
                .unwrap_err(),
            CoreError::UnknownParticipant(pid("ghost"))
        );
    }

    #[test]
    fn round_grants_one_turn_per_participant_and_skips_empty_ones() {
        let mut s = scheduler(&["alice", "bob", "carol"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "alice", "a2", "t2");
        submit(&mut s, "carol", "c1", "t3");
        // Bob has no pending proposal and must not block Alice or Carol.

        let round = s.start_next_round().expect("round starts");
        assert_eq!(round.number, 1);
        assert_eq!(round.eligible_order, vec![pid("alice"), pid("carol")]);

        let t1 = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(t1.participant, pid("alice"));
        assert_eq!(t1.proposal.id, ProposalId::new("a1"));

        let t2 = s.next_turn().unwrap().expect("carol turn");
        assert_eq!(t2.participant, pid("carol"));
        assert_eq!(t2.proposal.id, ProposalId::new("c1"));

        assert!(s.next_turn().unwrap().is_none());
        assert!(!s.is_round_active());
        assert_eq!(s.pending_count(&pid("alice")), Some(1));
        assert_eq!(s.pending_count(&pid("carol")), Some(0));
    }

    #[test]
    fn starting_participant_rotates_each_round() {
        let mut s = scheduler(&["alice", "bob", "carol"]);
        for member in ["alice", "bob", "carol"] {
            submit(&mut s, member, &format!("{member}-r1"), "t");
            submit(&mut s, member, &format!("{member}-r2"), "t");
            submit(&mut s, member, &format!("{member}-r3"), "t");
        }

        let r1 = s.start_next_round().unwrap();
        assert_eq!(
            r1.eligible_order,
            vec![pid("alice"), pid("bob"), pid("carol")]
        );
        while s.next_turn().unwrap().is_some() {}

        let r2 = s.start_next_round().unwrap();
        assert_eq!(r2.number, 2);
        assert_eq!(
            r2.eligible_order,
            vec![pid("bob"), pid("carol"), pid("alice")]
        );
        while s.next_turn().unwrap().is_some() {}

        let r3 = s.start_next_round().unwrap();
        assert_eq!(
            r3.eligible_order,
            vec![pid("carol"), pid("alice"), pid("bob")]
        );
        while s.next_turn().unwrap().is_some() {}

        // Every participant played exactly once per round, oldest proposal first.
        assert_eq!(s.total_pending(), 0);
    }

    #[test]
    fn pending_cap_is_enforced_and_freed_after_play() {
        let mut s = FairTurnScheduler::new([pid("alice")], 2).unwrap();
        submit(&mut s, "alice", "p1", "t1");
        submit(&mut s, "alice", "p2", "t2");
        let err = s
            .submit_proposal(&pid("alice"), ProposalId::new("p3"), track("t3"))
            .unwrap_err();
        assert_eq!(
            err,
            CoreError::PendingLimitReached {
                participant: pid("alice"),
                max: 2
            }
        );

        s.start_next_round().unwrap();
        let turn = s.next_turn().unwrap().unwrap();
        assert_eq!(turn.proposal.id, ProposalId::new("p1"));
        submit(&mut s, "alice", "p3", "t3");
        assert_eq!(s.pending_count(&pid("alice")), Some(2));
    }

    #[test]
    fn newcomers_are_appended_after_rotation() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");
        let round1 = s.start_next_round().unwrap();
        assert_eq!(round1.eligible_order, vec![pid("alice"), pid("bob")]);
        s.next_turn().unwrap();
        s.next_turn().unwrap();
        assert!(s.next_turn().unwrap().is_none());

        // Carol joins after round 1 completed.
        s.add_participant(pid("carol")).unwrap();
        submit(&mut s, "alice", "a2", "t3");
        submit(&mut s, "carol", "c1", "t4");

        let round2 = s.start_next_round().unwrap();
        // Rotation of [alice, bob] -> [bob, alice], then newcomer carol appended.
        assert_eq!(round2.eligible_order, vec![pid("alice"), pid("carol")]);
        assert_eq!(
            s.rotation_order(),
            vec![pid("bob"), pid("alice"), pid("carol")]
        );
    }

    #[test]
    fn newcomers_before_first_round_join_initial_order() {
        let mut s = scheduler(&["alice"]);
        s.add_participant(pid("bob")).unwrap();
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");
        let round = s.start_next_round().unwrap();
        assert_eq!(round.eligible_order, vec![pid("alice"), pid("bob")]);
    }

    #[test]
    fn round_state_errors_are_explicit() {
        let mut s = scheduler(&["alice"]);
        assert_eq!(s.next_turn().unwrap_err(), CoreError::NoActiveRound);
        assert_eq!(
            s.start_next_round().unwrap_err(),
            CoreError::NoEligibleParticipants
        );

        submit(&mut s, "alice", "a1", "t1");
        s.start_next_round().unwrap();
        assert_eq!(
            s.start_next_round().unwrap_err(),
            CoreError::RoundInProgress
        );
    }

    #[test]
    fn no_eligible_participants_does_not_mutate_rotation() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "bob", "b1", "t1");
        let round1 = s.start_next_round().unwrap();
        assert_eq!(round1.eligible_order, vec![pid("bob")]);
        s.next_turn().unwrap();
        assert!(s.next_turn().unwrap().is_none());

        // No pending proposals: the next round must fail without rotating the base order.
        assert_eq!(
            s.start_next_round().unwrap_err(),
            CoreError::NoEligibleParticipants
        );
        assert_eq!(s.rotation_order(), vec![pid("alice"), pid("bob")]);

        submit(&mut s, "alice", "a1", "t2");
        let round2 = s.start_next_round().unwrap();
        // The failed start did not consume a rotation: [alice, bob] rotates to [bob, alice].
        assert_eq!(round2.number, 2);
        assert_eq!(round2.eligible_order, vec![pid("alice")]);
        assert_eq!(s.rotation_order(), vec![pid("bob"), pid("alice")]);
    }

    #[test]
    fn remove_participant_before_round_clears_rotation_pending_and_ids() {
        let mut s = scheduler(&["alice", "bob", "carol"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "alice", "a2", "t2");
        submit(&mut s, "bob", "b1", "t3");

        assert!(s.remove_participant(&pid("bob")));
        assert!(!s.remove_participant(&pid("bob")));
        assert!(!s.remove_participant(&pid("ghost")));
        assert_eq!(s.rotation_order(), vec![pid("alice"), pid("carol")]);
        assert_eq!(s.pending_count(&pid("bob")), None);
        assert_eq!(s.pending_for(&pid("bob")), None);
        assert_eq!(s.total_pending(), 2);

        // Removed pending proposal ids are freed for reuse.
        submit(&mut s, "alice", "b1", "t4");
        assert_eq!(s.total_pending(), 3);

        let round1 = s.start_next_round().unwrap();
        assert_eq!(round1.eligible_order, vec![pid("alice")]);
        while let Some(turn) = s.next_turn().unwrap() {
            assert_ne!(turn.participant, pid("bob"));
        }
        assert_eq!(s.rotation_order(), vec![pid("alice"), pid("carol")]);

        let round2 = s.start_next_round().unwrap();
        assert_eq!(round2.eligible_order, vec![pid("alice")]);
        assert_eq!(s.rotation_order(), vec![pid("carol"), pid("alice")]);
    }

    #[test]
    fn remove_participant_before_cursor_keeps_remaining_turns() {
        let mut s = scheduler(&["alice", "bob", "carol"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "alice", "a2", "t2");
        submit(&mut s, "bob", "b1", "t3");
        submit(&mut s, "carol", "c1", "t4");

        let round = s.start_next_round().unwrap();
        assert_eq!(
            round.eligible_order,
            vec![pid("alice"), pid("bob"), pid("carol")]
        );
        let first = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(first.participant, pid("alice"));

        // Alice already played (before cursor) and still had a pending proposal.
        assert!(s.remove_participant(&pid("alice")));
        assert_eq!(s.pending_count(&pid("alice")), None);
        assert_eq!(s.total_pending(), 2);
        assert_eq!(
            s.current_round().unwrap().eligible_order,
            vec![pid("bob"), pid("carol")]
        );

        let second = s.next_turn().unwrap().expect("bob turn");
        assert_eq!(second.participant, pid("bob"));
        let third = s.next_turn().unwrap().expect("carol turn");
        assert_eq!(third.participant, pid("carol"));
        assert!(s.next_turn().unwrap().is_none());

        assert_eq!(s.rotation_order(), vec![pid("bob"), pid("carol")]);
        submit(&mut s, "bob", "b2", "t5");
        submit(&mut s, "carol", "c2", "t6");
        let round2 = s.start_next_round().unwrap();
        assert_eq!(round2.eligible_order, vec![pid("carol"), pid("bob")]);
    }

    #[test]
    fn remove_participant_at_cursor_skips_to_following_turn() {
        let mut s = scheduler(&["alice", "bob", "carol"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");
        submit(&mut s, "carol", "c1", "t3");

        let round = s.start_next_round().unwrap();
        assert_eq!(
            round.eligible_order,
            vec![pid("alice"), pid("bob"), pid("carol")]
        );
        let first = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(first.participant, pid("alice"));

        // Bob is the next participant at the cursor.
        assert!(s.remove_participant(&pid("bob")));
        assert_eq!(
            s.current_round().unwrap().eligible_order,
            vec![pid("alice"), pid("carol")]
        );
        let second = s.next_turn().unwrap().expect("carol turn");
        assert_eq!(second.participant, pid("carol"));
        assert_eq!(second.proposal.id, ProposalId::new("c1"));
        assert!(s.next_turn().unwrap().is_none());
    }

    #[test]
    fn remove_participant_after_cursor_does_not_skip_next() {
        let mut s = scheduler(&["alice", "bob", "carol", "dave"]);
        for member in ["alice", "bob", "carol", "dave"] {
            submit(&mut s, member, &format!("{member}-1"), "t");
        }
        let round = s.start_next_round().unwrap();
        assert_eq!(
            round.eligible_order,
            vec![pid("alice"), pid("bob"), pid("carol"), pid("dave")]
        );
        let first = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(first.participant, pid("alice"));

        // Dave is after the cursor and must not disturb Bob/Carol's turns.
        assert!(s.remove_participant(&pid("dave")));
        assert_eq!(
            s.current_round().unwrap().eligible_order,
            vec![pid("alice"), pid("bob"), pid("carol")]
        );
        let second = s.next_turn().unwrap().expect("bob turn");
        assert_eq!(second.participant, pid("bob"));
        let third = s.next_turn().unwrap().expect("carol turn");
        assert_eq!(third.participant, pid("carol"));
        assert!(s.next_turn().unwrap().is_none());
    }

    #[test]
    fn remove_ineligible_participant_keeps_active_round_intact() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        let round = s.start_next_round().unwrap();
        assert_eq!(round.eligible_order, vec![pid("alice")]);

        assert!(s.remove_participant(&pid("bob")));
        assert_eq!(
            s.current_round().unwrap().eligible_order,
            vec![pid("alice")]
        );
        let turn = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(turn.participant, pid("alice"));
        assert!(s.next_turn().unwrap().is_none());
    }

    #[test]
    fn removing_last_eligible_participant_completes_round_safely() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        s.start_next_round().unwrap();

        assert!(s.remove_participant(&pid("alice")));
        assert!(s.current_round().is_some());
        assert!(s.current_round().unwrap().eligible_order.is_empty());
        assert_eq!(s.pending_count(&pid("alice")), None);
        assert_eq!(s.total_pending(), 0);
        assert!(s.next_turn().unwrap().is_none());
        assert!(!s.is_round_active());
    }

    #[test]
    fn removed_participant_can_be_added_again() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");
        let round1 = s.start_next_round().unwrap();
        assert_eq!(round1.eligible_order, vec![pid("alice"), pid("bob")]);
        let first = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(first.participant, pid("alice"));

        assert!(s.remove_participant(&pid("alice")));
        s.add_participant(pid("alice")).unwrap();
        assert_eq!(s.pending_count(&pid("alice")), Some(0));
        assert_eq!(s.current_round().unwrap().eligible_order, vec![pid("bob")]);
        let second = s.next_turn().unwrap().expect("bob turn");
        assert_eq!(second.participant, pid("bob"));
        assert!(s.next_turn().unwrap().is_none());

        // Re-added after the first round started: appended after the next left rotation.
        submit(&mut s, "alice", "a2", "t3");
        let round2 = s.start_next_round().unwrap();
        assert_eq!(s.rotation_order(), vec![pid("bob"), pid("alice")]);
        assert_eq!(round2.eligible_order, vec![pid("alice")]);
        let third = s.next_turn().unwrap().expect("alice turn round 2");
        assert_eq!(third.round, 2);
        assert_eq!(third.proposal.id, ProposalId::new("a2"));
    }

    #[test]
    fn remove_newcomer_before_next_round() {
        let mut s = scheduler(&["alice"]);
        submit(&mut s, "alice", "a1", "t1");
        s.start_next_round().unwrap();
        s.next_turn().unwrap().expect("alice turn");
        assert!(s.next_turn().unwrap().is_none());

        s.add_participant(pid("bob")).unwrap();
        submit(&mut s, "bob", "b1", "t2");
        assert!(s.remove_participant(&pid("bob")));
        assert!(!s.remove_participant(&pid("bob")));
        assert_eq!(s.rotation_order(), vec![pid("alice")]);
        assert_eq!(s.pending_count(&pid("bob")), None);

        submit(&mut s, "alice", "a2", "t3");
        let round2 = s.start_next_round().unwrap();
        assert_eq!(round2.eligible_order, vec![pid("alice")]);
    }
}
