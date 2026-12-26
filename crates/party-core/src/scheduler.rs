//! Dynamic least-played-first fair-turn scheduler.
//!
//! Rules (validated by the owner and recorded in the project specs):
//! - Each participant tracks a `played_count` (incremented only when one of their tracks
//!   completes normally) and a `last_played_seq` (the completion sequence of their most recent
//!   completed play).
//! - Pending proposals are ranked dynamically from the current state: lower `played_count`
//!   first; then `last_played_seq` ascending where never-played (`None`) sorts before any
//!   played sequence; then the stable join order; then the proposal's `submitted_seq`.
//! - All pending proposals of a participant share that participant's priority and are ordered
//!   oldest first. After a play completes, the participant's count increases and their
//!   remaining proposals drop behind less-played participants.
//! - Failed, skipped or merely granted plays never change the played counters; callers must
//!   explicitly call [`FairTurnScheduler::record_play_completed`].
//! - Pending proposals are unlimited by default (`DEFAULT_MAX_PENDING_PER_PARTICIPANT` is
//!   `usize::MAX`): every addition is accepted and immediately re-ranked. Callers may still
//!   construct a scheduler with an explicit cap through [`FairTurnScheduler::new`].
//! - Removing a participant discards their state and pending proposals; re-adding them starts
//!   again at zero plays at the end of the join order.
//!
//! The legacy round API is kept for compatibility with existing callers. A "round" is now a
//! logical turn/cycle counter rather than a fixed one-turn-per-participant cycle:
//! [`FairTurnScheduler::start_next_round`] returns a [`Round`] whose `number` is a monotonic
//! counter and whose `eligible_order` is the live ranked participant order; [`FairTurnScheduler::next_turn`]
//! always pops the highest-priority pending proposal and works with or without an explicitly
//! started round. Implicit turns (without `start_next_round`) advance the counter once per
//! granted turn, while turns granted under an explicitly started round share that round's
//! number.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::ids::{ParticipantId, ProposalId};
use crate::party::{Proposal, TrackRef};

/// Default maximum number of pending proposals per participant (unbounded).
pub const DEFAULT_MAX_PENDING_PER_PARTICIPANT: usize = usize::MAX;

/// A fairness round: the number and the ordered list of eligible participants.
///
/// In the dynamic model the number is a monotonic turn/cycle counter and `eligible_order` is
/// the current priority order of participants with at least one pending proposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Round {
    /// One-based monotonic turn/cycle number.
    pub number: u32,
    /// Participants with at least one pending proposal, in current priority order.
    pub eligible_order: Vec<ParticipantId>,
}

/// A granted turn: one participant plays the highest-priority pending proposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    /// Turn/cycle number in which the turn was granted.
    pub round: u32,
    /// Participant receiving the turn.
    pub participant: ParticipantId,
    /// Highest-priority proposal popped from the pending queue.
    pub proposal: Proposal,
}

/// Total ordering key for participant priority.
///
/// Ordering is derived in field order: lower `played_count` first, then `last_played_seq`
/// ascending (`None` sorts before `Some`), then the stable `join_seq` tie-break.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ParticipantPriority {
    /// Number of tracks completed normally by the participant.
    pub played_count: u64,
    /// Completion sequence of the most recent completed track, if any.
    pub last_played_seq: Option<u64>,
    /// Stable join sequence used as deterministic tie-break.
    pub join_seq: u64,
}

#[derive(Clone, Debug)]
struct ParticipantState {
    join_seq: u64,
    played_count: u64,
    last_played_seq: Option<u64>,
    pending: VecDeque<Proposal>,
}

impl ParticipantState {
    fn priority(&self) -> ParticipantPriority {
        ParticipantPriority {
            played_count: self.played_count,
            last_played_seq: self.last_played_seq,
            join_seq: self.join_seq,
        }
    }
}

/// Pure, deterministic allocator of reading turns.
#[derive(Clone, Debug)]
pub struct FairTurnScheduler {
    max_pending_per_participant: usize,
    /// Per-participant fairness state and pending queue, oldest proposal first.
    participants: BTreeMap<ParticipantId, ParticipantState>,
    /// Stable join order used for deterministic tie-breaking and `rotation_order`.
    join_order: Vec<ParticipantId>,
    /// Identifiers of all pending proposals (duplicate guard).
    pending_ids: BTreeSet<ProposalId>,
    next_submission_seq: u64,
    next_play_seq: u64,
    next_join_seq: u64,
    /// Monotonic turn/cycle counter.
    cycle_counter: u32,
    /// Explicitly started active round, if any.
    current_round: Option<Round>,
}

impl Default for FairTurnScheduler {
    fn default() -> Self {
        Self {
            max_pending_per_participant: DEFAULT_MAX_PENDING_PER_PARTICIPANT,
            participants: BTreeMap::new(),
            join_order: Vec::new(),
            pending_ids: BTreeSet::new(),
            next_submission_seq: 0,
            next_play_seq: 0,
            next_join_seq: 0,
            cycle_counter: 0,
            current_round: None,
        }
    }
}

impl FairTurnScheduler {
    /// Creates a scheduler with an initial member list and a per-participant pending cap.
    ///
    /// `initial_participants` defines the initial stable join order. Duplicate participants and
    /// a zero cap are rejected.
    pub fn new(
        initial_participants: impl IntoIterator<Item = ParticipantId>,
        max_pending_per_participant: usize,
    ) -> Result<Self, CoreError> {
        if max_pending_per_participant == 0 {
            return Err(CoreError::InvalidPendingLimit);
        }

        let mut scheduler = Self {
            max_pending_per_participant,
            ..Self::default()
        };
        for participant in initial_participants {
            if scheduler.participants.contains_key(&participant) {
                return Err(CoreError::DuplicateParticipant(participant));
            }
            let join_seq = scheduler.next_join_seq;
            scheduler.next_join_seq = scheduler.next_join_seq.saturating_add(1);
            scheduler.join_order.push(participant.clone());
            scheduler.participants.insert(
                participant,
                ParticipantState {
                    join_seq,
                    played_count: 0,
                    last_played_seq: None,
                    pending: VecDeque::new(),
                },
            );
        }

        Ok(scheduler)
    }

    /// Registers a new participant at the end of the stable join order with zero played count.
    pub fn add_participant(&mut self, id: ParticipantId) -> Result<(), CoreError> {
        if self.participants.contains_key(&id) {
            return Err(CoreError::DuplicateParticipant(id));
        }
        let join_seq = self.next_join_seq;
        self.next_join_seq = self.next_join_seq.saturating_add(1);
        self.join_order.push(id.clone());
        self.participants.insert(
            id,
            ParticipantState {
                join_seq,
                played_count: 0,
                last_played_seq: None,
                pending: VecDeque::new(),
            },
        );
        self.refresh_active_round();
        Ok(())
    }

    /// Removes a participant and all associated fairness state and pending proposals.
    ///
    /// Pending proposal identifiers are freed for reuse. Re-adding the same participant id
    /// starts a fresh state at zero played count, at the end of the join order.
    ///
    /// Returns `true` if the participant was registered.
    pub fn remove_participant(&mut self, participant: &ParticipantId) -> bool {
        let Some(removed) = self.participants.remove(participant) else {
            return false;
        };
        for proposal in removed.pending {
            self.pending_ids.remove(&proposal.id);
        }
        self.join_order.retain(|candidate| candidate != participant);
        self.refresh_active_round();
        true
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
        let queue_len = self
            .participants
            .get(participant)
            .ok_or_else(|| CoreError::UnknownParticipant(participant.clone()))?
            .pending
            .len();
        if self.pending_ids.contains(&proposal_id) {
            return Err(CoreError::DuplicateProposal(proposal_id));
        }
        if queue_len >= self.max_pending_per_participant {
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
        self.next_submission_seq = self.next_submission_seq.saturating_add(1);
        self.pending_ids.insert(proposal_id);
        if let Some(state) = self.participants.get_mut(participant) {
            state.pending.push_back(proposal.clone());
        }
        self.refresh_active_round();

        Ok(proposal)
    }

    /// Removes a pending proposal from its participant queue without changing fairness counters.
    ///
    /// The participant's `played_count` and `last_played_seq` are preserved; remaining proposals
    /// are re-ranked immediately. Returns the removed proposal, or `None` if the identifier is
    /// not pending. A removed proposal identifier may be submitted again later.
    pub fn remove_proposal(&mut self, proposal_id: &ProposalId) -> Option<Proposal> {
        let location = self.participants.iter().find_map(|(participant, state)| {
            state
                .pending
                .iter()
                .position(|proposal| &proposal.id == proposal_id)
                .map(|index| (participant.clone(), index))
        })?;
        let state = self.participants.get_mut(&location.0)?;
        let removed = state.pending.remove(location.1)?;
        self.pending_ids.remove(proposal_id);
        self.refresh_active_round();
        Some(removed)
    }

    /// Records that a playback of `participant`'s proposal completed normally.
    ///
    /// Increments the participant's `played_count` and stamps `last_played_seq` with the next
    /// monotonic completion sequence, then immediately re-ranks pending proposals. Skipped or
    /// failed tracks must not call this. Returns `false` if the participant is unknown.
    pub fn record_play_completed(&mut self, participant: &ParticipantId) -> bool {
        let completion_seq = self.next_play_seq;
        let Some(state) = self.participants.get_mut(participant) else {
            return false;
        };
        state.played_count = state.played_count.saturating_add(1);
        state.last_played_seq = Some(completion_seq);
        self.next_play_seq = self.next_play_seq.saturating_add(1);
        self.refresh_active_round();
        true
    }

    /// Returns a participant's completed-play count, if registered.
    #[must_use]
    pub fn played_count(&self, participant: &ParticipantId) -> Option<u64> {
        self.participants
            .get(participant)
            .map(|state| state.played_count)
    }

    /// Returns a participant's priority key, if registered.
    #[must_use]
    pub fn participant_priority(&self, participant: &ParticipantId) -> Option<ParticipantPriority> {
        self.participants
            .get(participant)
            .map(ParticipantState::priority)
    }

    /// Returns all pending proposals in exact dynamic priority order.
    #[must_use]
    pub fn ranked_pending(&self) -> Vec<Proposal> {
        let mut states: Vec<&ParticipantState> = self
            .participants
            .values()
            .filter(|state| !state.pending.is_empty())
            .collect();
        states.sort_by_key(|state| state.priority());

        let mut ranked = Vec::with_capacity(self.total_pending());
        for state in states {
            let mut queue: Vec<&Proposal> = state.pending.iter().collect();
            queue.sort_by_key(|proposal| proposal.submitted_seq);
            ranked.extend(queue.into_iter().cloned());
        }
        ranked
    }

    /// Returns the highest-priority pending proposal without mutating the scheduler.
    #[must_use]
    pub fn next_pending_proposal(&self) -> Option<Proposal> {
        self.participants
            .values()
            .filter(|state| !state.pending.is_empty())
            .min_by_key(|state| state.priority())
            .and_then(|state| state.pending.front().cloned())
    }

    /// Returns participants with at least one pending proposal in current priority order.
    #[must_use]
    pub fn ranked_participants(&self) -> Vec<ParticipantId> {
        let mut states: Vec<(&ParticipantId, &ParticipantState)> = self
            .participants
            .iter()
            .filter(|(_, state)| !state.pending.is_empty())
            .collect();
        states.sort_by_key(|(_, state)| state.priority());
        states.into_iter().map(|(id, _)| id.clone()).collect()
    }

    /// Starts a logical round/cycle and returns its description.
    ///
    /// The round's `number` is the next monotonic counter value and its `eligible_order` is the
    /// current ranked list of participants with pending proposals. If nobody has a pending
    /// proposal, the scheduler state is left untouched and [`CoreError::NoEligibleParticipants`]
    /// is returned. Returns [`CoreError::RoundInProgress`] if a round is already active.
    pub fn start_next_round(&mut self) -> Result<Round, CoreError> {
        if self.current_round.is_some() {
            return Err(CoreError::RoundInProgress);
        }
        let eligible_order = self.ranked_participants();
        if eligible_order.is_empty() {
            return Err(CoreError::NoEligibleParticipants);
        }

        self.cycle_counter = self.cycle_counter.saturating_add(1);
        let round = Round {
            number: self.cycle_counter,
            eligible_order,
        };
        self.current_round = Some(round.clone());
        Ok(round)
    }

    /// Grants the highest-priority pending proposal.
    ///
    /// Works with or without an explicitly started round. When an explicit round is active the
    /// turn inherits its number; otherwise the monotonic cycle counter advances so implicit
    /// turns still carry increasing numbers. Returns `Ok(None)` when nothing is pending (and
    /// clears any active round).
    pub fn next_turn(&mut self) -> Result<Option<Turn>, CoreError> {
        let Some((participant, proposal)) = self.pop_highest_priority() else {
            self.current_round = None;
            return Ok(None);
        };

        let round_number = if let Some(round) = self.current_round.as_ref() {
            round.number
        } else {
            self.cycle_counter = self.cycle_counter.saturating_add(1);
            self.cycle_counter
        };

        if self.current_round.is_some() {
            self.refresh_active_round();
            if self
                .current_round
                .as_ref()
                .is_some_and(|round| round.eligible_order.is_empty())
            {
                self.current_round = None;
            }
        }

        Ok(Some(Turn {
            round: round_number,
            participant,
            proposal,
        }))
    }

    /// Returns the active explicitly-started round, if any.
    ///
    /// Its `eligible_order` is refreshed whenever the scheduler state changes. Callers that
    /// need a live round even when no round was explicitly started can use
    /// [`FairTurnScheduler::ranked_participants`] and
    /// [`FairTurnScheduler::current_round_number`].
    #[must_use]
    pub fn current_round(&self) -> Option<&Round> {
        self.current_round.as_ref()
    }

    /// Returns whether an explicitly-started round is active.
    #[must_use]
    pub fn is_round_active(&self) -> bool {
        self.current_round.is_some()
    }

    /// Returns the current turn/cycle number (always at least 1).
    #[must_use]
    pub fn current_round_number(&self) -> u32 {
        self.current_round
            .as_ref()
            .map_or_else(|| self.cycle_counter.max(1), |round| round.number)
    }

    /// Returns the stable join order used as deterministic tie-break.
    ///
    /// In the dynamic model this order is no longer rotated; it is the join order of currently
    /// registered participants.
    #[must_use]
    pub fn rotation_order(&self) -> Vec<ParticipantId> {
        self.join_order.clone()
    }

    /// Returns the configured pending-proposal cap per participant.
    #[must_use]
    pub fn max_pending_per_participant(&self) -> usize {
        self.max_pending_per_participant
    }

    /// Returns the number of pending proposals for a participant, if registered.
    #[must_use]
    pub fn pending_count(&self, participant: &ParticipantId) -> Option<usize> {
        self.participants
            .get(participant)
            .map(|state| state.pending.len())
    }

    /// Returns a participant's pending proposals, oldest first.
    #[must_use]
    pub fn pending_for(&self, participant: &ParticipantId) -> Option<Vec<Proposal>> {
        self.participants
            .get(participant)
            .map(|state| state.pending.iter().cloned().collect())
    }

    /// Returns the total number of pending proposals across all participants.
    #[must_use]
    pub fn total_pending(&self) -> usize {
        self.participants
            .values()
            .map(|state| state.pending.len())
            .sum()
    }

    fn pop_highest_priority(&mut self) -> Option<(ParticipantId, Proposal)> {
        let participant = self
            .participants
            .iter()
            .filter(|(_, state)| !state.pending.is_empty())
            .min_by_key(|(_, state)| state.priority())
            .map(|(id, _)| id.clone())?;
        let state = self.participants.get_mut(&participant)?;
        let proposal = state.pending.pop_front()?;
        self.pending_ids.remove(&proposal.id);
        Some((participant, proposal))
    }

    fn refresh_active_round(&mut self) {
        let eligible_order = self.ranked_participants();
        if let Some(round) = self.current_round.as_mut() {
            round.eligible_order = eligible_order;
        }
    }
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

    fn proposal_ids(proposals: &[Proposal]) -> Vec<&str> {
        proposals
            .iter()
            .map(|proposal| proposal.id.as_str())
            .collect()
    }

    fn complete(s: &mut FairTurnScheduler, member: &str) {
        assert!(s.record_play_completed(&pid(member)));
    }

    #[test]
    fn rejects_zero_pending_limit() {
        assert_eq!(
            FairTurnScheduler::new([pid("a")], 0).unwrap_err(),
            CoreError::InvalidPendingLimit
        );
    }

    #[test]
    fn default_pending_queue_is_unbounded_and_accepts_many_additions() {
        let mut s = FairTurnScheduler::default();
        s.add_participant(pid("alice")).unwrap();
        assert_eq!(s.max_pending_per_participant(), usize::MAX);
        for index in 0..12 {
            submit(&mut s, "alice", &format!("p{index}"), &format!("t{index}"));
        }
        assert_eq!(s.pending_count(&pid("alice")), Some(12));
        assert_eq!(s.total_pending(), 12);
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
    fn joined_participant_orders_by_played_count_then_recency_then_join_order() {
        let mut s = scheduler(&["alice", "bob", "carol"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");
        submit(&mut s, "carol", "c1", "t3");

        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a1", "b1", "c1"]);
        assert_eq!(
            s.next_pending_proposal().map(|proposal| proposal.id),
            Some(ProposalId::new("a1"))
        );

        // First completion gives Alice played_count 1, so 0-played participants jump ahead.
        let first = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(first.proposal.id, ProposalId::new("a1"));
        complete(&mut s, "alice");
        assert_eq!(s.played_count(&pid("alice")), Some(1));
        assert_eq!(s.played_count(&pid("bob")), Some(0));
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["b1", "c1"]);

        // Complete Bob and Carol in order; all now have one play.
        assert_eq!(
            s.next_turn().unwrap().expect("bob turn").proposal.id,
            ProposalId::new("b1")
        );
        complete(&mut s, "bob");
        assert_eq!(
            s.next_turn().unwrap().expect("carol turn").proposal.id,
            ProposalId::new("c1")
        );
        complete(&mut s, "carol");

        // Equal played_count: least recently played (smallest last_played_seq) goes first.
        submit(&mut s, "alice", "a2", "t4");
        submit(&mut s, "bob", "b2", "t5");
        submit(&mut s, "carol", "c2", "t6");
        assert_eq!(
            s.ranked_participants(),
            vec![pid("alice"), pid("bob"), pid("carol")]
        );
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a2", "b2", "c2"]);
    }

    #[test]
    fn completion_re_ranks_remaining_proposals_of_same_participant_behind_others() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "alice", "a2", "t2");
        submit(&mut s, "bob", "b1", "t3");

        // Same participant priority applies to every pending proposal, oldest first.
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a1", "a2", "b1"]);

        let round = s.start_next_round().unwrap();
        assert_eq!(round.number, 1);
        assert_eq!(round.eligible_order, vec![pid("alice"), pid("bob")]);

        let first = s.next_turn().unwrap().expect("first turn");
        assert_eq!(first.round, 1);
        assert_eq!(first.participant, pid("alice"));
        assert_eq!(first.proposal.id, ProposalId::new("a1"));

        // Popping a proposal does not count as played until completion is recorded.
        assert_eq!(s.played_count(&pid("alice")), Some(0));
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a2", "b1"]);

        complete(&mut s, "alice");
        assert_eq!(s.played_count(&pid("alice")), Some(1));
        assert_eq!(s.played_count(&pid("bob")), Some(0));
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["b1", "a2"]);
        assert_eq!(
            s.current_round().unwrap().eligible_order,
            vec![pid("bob"), pid("alice")]
        );

        let second = s.next_turn().unwrap().expect("second turn");
        assert_eq!(second.round, 1);
        assert_eq!(second.participant, pid("bob"));
        assert_eq!(second.proposal.id, ProposalId::new("b1"));
        complete(&mut s, "bob");

        let third = s.next_turn().unwrap().expect("third turn");
        assert_eq!(third.round, 1);
        assert_eq!(third.participant, pid("alice"));
        assert_eq!(third.proposal.id, ProposalId::new("a2"));
        assert!(!s.is_round_active());
        assert!(s.next_turn().unwrap().is_none());
        assert_eq!(s.total_pending(), 0);
    }

    #[test]
    fn newcomer_with_zero_plays_outranks_played_participant_immediately() {
        let mut s = scheduler(&["alice"]);
        submit(&mut s, "alice", "a1", "t1");
        assert_eq!(
            s.next_turn().unwrap().expect("turn").proposal.id,
            ProposalId::new("a1")
        );
        complete(&mut s, "alice");
        submit(&mut s, "alice", "a2", "t2");
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a2"]);

        s.add_participant(pid("bob")).unwrap();
        submit(&mut s, "bob", "b1", "t3");
        // Bob joined later and submitted later but has 0 plays, so he jumps ahead immediately.
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["b1", "a2"]);
        assert_eq!(s.ranked_participants(), vec![pid("bob"), pid("alice")]);

        assert_eq!(
            s.next_turn().unwrap().expect("bob turn").proposal.id,
            ProposalId::new("b1")
        );
        complete(&mut s, "bob");

        // Carol joins with 0 plays and outranks both one-play participants.
        s.add_participant(pid("carol")).unwrap();
        submit(&mut s, "carol", "c1", "t4");
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["c1", "a2"]);
    }

    #[test]
    fn adding_participant_with_pending_reranks_but_empty_addition_does_not_block() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");
        s.add_participant(pid("carol")).unwrap();
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a1", "b1"]);
        assert_eq!(s.ranked_participants(), vec![pid("alice"), pid("bob")]);
        submit(&mut s, "carol", "c1", "t3");
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a1", "b1", "c1"]);
    }

    #[test]
    fn join_order_breaks_ties_not_participant_id_or_proposal_submission_order() {
        let mut s = scheduler(&["zoe", "amy"]);
        // Amy submitted first, but Zoe joined first with the same played state.
        submit(&mut s, "amy", "amy-1", "t1");
        submit(&mut s, "zoe", "zoe-1", "t2");
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["zoe-1", "amy-1"]);

        // Within one participant, the oldest proposal by submitted_seq goes first.
        submit(&mut s, "zoe", "zoe-2", "t3");
        assert_eq!(
            proposal_ids(&s.ranked_pending()),
            vec!["zoe-1", "zoe-2", "amy-1"]
        );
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

        let turn = s.next_turn().unwrap().unwrap();
        assert_eq!(turn.proposal.id, ProposalId::new("p1"));
        assert_eq!(turn.round, 1);
        submit(&mut s, "alice", "p3", "t3");
        assert_eq!(s.pending_count(&pid("alice")), Some(2));
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["p2", "p3"]);
    }

    #[test]
    fn remove_proposal_updates_ranked_queue_without_touching_played_counters() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "alice", "a2", "t2");
        submit(&mut s, "bob", "b1", "t3");
        let round = s.start_next_round().unwrap();
        assert_eq!(round.eligible_order, vec![pid("alice"), pid("bob")]);

        let removed = s
            .remove_proposal(&ProposalId::new("a1"))
            .expect("pending proposal removed");
        assert_eq!(removed.id, ProposalId::new("a1"));
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a2", "b1"]);
        assert_eq!(s.pending_count(&pid("alice")), Some(1));
        assert_eq!(s.played_count(&pid("alice")), Some(0));
        assert_eq!(
            s.current_round().unwrap().eligible_order,
            vec![pid("alice"), pid("bob")]
        );
        assert!(s.remove_proposal(&ProposalId::new("a1")).is_none());
        assert!(s.remove_proposal(&ProposalId::new("missing")).is_none());

        // The freed proposal id can be submitted again.
        submit(&mut s, "alice", "a1", "t4");
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a2", "a1", "b1"]);
    }

    #[test]
    fn start_round_tracks_ranked_eligible_order_dynamically() {
        let mut s = scheduler(&["alice", "bob", "carol"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");

        let round = s.start_next_round().unwrap();
        assert_eq!(round.number, 1);
        assert_eq!(round.eligible_order, vec![pid("alice"), pid("bob")]);

        submit(&mut s, "carol", "c1", "t3");
        assert_eq!(
            s.current_round().unwrap().eligible_order,
            vec![pid("alice"), pid("bob"), pid("carol")]
        );

        let first = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(first.proposal.id, ProposalId::new("a1"));
        complete(&mut s, "alice");
        submit(&mut s, "alice", "a2", "t4");
        assert_eq!(
            s.current_round().unwrap().eligible_order,
            vec![pid("bob"), pid("carol"), pid("alice")]
        );

        assert!(s.remove_participant(&pid("bob")));
        assert_eq!(
            s.current_round().unwrap().eligible_order,
            vec![pid("carol"), pid("alice")]
        );
        let second = s.next_turn().unwrap().expect("carol turn");
        assert_eq!(second.round, 1);
        assert_eq!(second.participant, pid("carol"));
        assert_eq!(second.proposal.id, ProposalId::new("c1"));
        let third = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(third.round, 1);
        assert_eq!(third.participant, pid("alice"));
        assert_eq!(third.proposal.id, ProposalId::new("a2"));
        assert!(!s.is_round_active());
    }

    #[test]
    fn round_state_errors_and_implicit_turns_are_monotonic() {
        let mut s = scheduler(&["alice", "bob"]);
        assert!(s.next_turn().unwrap().is_none());
        assert_eq!(
            s.start_next_round().unwrap_err(),
            CoreError::NoEligibleParticipants
        );

        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");
        let round = s.start_next_round().unwrap();
        assert_eq!(round.number, 1);
        assert_eq!(
            s.start_next_round().unwrap_err(),
            CoreError::RoundInProgress
        );

        let first = s.next_turn().unwrap().unwrap();
        assert_eq!((first.round, first.participant.clone()), (1, pid("alice")));
        let second = s.next_turn().unwrap().unwrap();
        assert_eq!((second.round, second.participant.clone()), (1, pid("bob")));
        assert!(s.next_turn().unwrap().is_none());
        assert!(!s.is_round_active());
        assert_eq!(s.current_round_number(), 1);

        // Implicit turns work without start_next_round and keep numbers monotonic.
        submit(&mut s, "alice", "a2", "t3");
        submit(&mut s, "bob", "b2", "t4");
        let third = s.next_turn().unwrap().unwrap();
        assert_eq!((third.round, third.participant.clone()), (2, pid("alice")));
        let fourth = s.next_turn().unwrap().unwrap();
        assert_eq!((fourth.round, fourth.participant.clone()), (3, pid("bob")));
        assert!(!s.is_round_active());
        assert_eq!(s.current_round_number(), 3);

        // A later explicit round continues the same monotonic counter.
        submit(&mut s, "alice", "a3", "t5");
        let next_round = s.start_next_round().unwrap();
        assert_eq!(next_round.number, 4);
        assert_eq!(next_round.eligible_order, vec![pid("alice")]);
    }

    #[test]
    fn no_eligible_participants_does_not_mutate_cycle_counter() {
        let mut s = scheduler(&["alice", "bob"]);
        assert!(s.next_turn().unwrap().is_none());
        assert_eq!(s.current_round_number(), 1);
        assert_eq!(
            s.start_next_round().unwrap_err(),
            CoreError::NoEligibleParticipants
        );
        assert_eq!(s.current_round_number(), 1);
        submit(&mut s, "bob", "b1", "t1");
        let round = s.start_next_round().unwrap();
        assert_eq!(round.number, 1);
        assert_eq!(round.eligible_order, vec![pid("bob")]);
    }

    #[test]
    fn remove_participant_discards_state_and_readd_starts_at_zero() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");
        assert_eq!(
            s.next_turn().unwrap().expect("turn").proposal.id,
            ProposalId::new("a1")
        );
        complete(&mut s, "alice");
        submit(&mut s, "alice", "a2", "t3");
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["b1", "a2"]);

        assert!(s.remove_participant(&pid("bob")));
        assert!(!s.remove_participant(&pid("bob")));
        assert!(!s.remove_participant(&pid("ghost")));
        assert_eq!(s.pending_count(&pid("bob")), None);
        assert_eq!(s.played_count(&pid("bob")), None);
        assert_eq!(s.participant_priority(&pid("bob")), None);
        assert_eq!(s.rotation_order(), vec![pid("alice")]);
        assert_eq!(s.total_pending(), 1);

        // Removed pending proposal ids are freed for reuse.
        submit(&mut s, "alice", "b1", "t4");
        assert_eq!(s.total_pending(), 2);

        // Re-adding Bob resets his state and joins at the end of the stable order.
        s.add_participant(pid("bob")).unwrap();
        assert_eq!(s.played_count(&pid("bob")), Some(0));
        assert_eq!(s.pending_count(&pid("bob")), Some(0));
        assert_eq!(s.rotation_order(), vec![pid("alice"), pid("bob")]);
        submit(&mut s, "bob", "b2", "t5");
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["b2", "a2", "b1"]);

        // Removing Alice discards her played count; re-adding starts at zero again.
        complete(&mut s, "bob");
        assert!(s.remove_participant(&pid("alice")));
        assert_eq!(s.played_count(&pid("alice")), None);
        s.add_participant(pid("alice")).unwrap();
        assert_eq!(s.played_count(&pid("alice")), Some(0));
        assert_eq!(s.rotation_order(), vec![pid("bob"), pid("alice")]);
        submit(&mut s, "alice", "a3", "t6");
        submit(&mut s, "bob", "b3", "t7");
        // Alice has zero plays after re-adding, so she outranks one-play Bob.
        assert_eq!(proposal_ids(&s.ranked_pending()), vec!["a3", "b2", "b3"]);
    }

    #[test]
    fn removing_last_pending_participant_completes_active_round_safely() {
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
    fn removed_participant_can_be_readded_and_propose() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "bob", "b1", "t2");
        let round1 = s.start_next_round().unwrap();
        assert_eq!(round1.eligible_order, vec![pid("alice"), pid("bob")]);
        let first = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(first.participant, pid("alice"));
        complete(&mut s, "alice");

        assert!(s.remove_participant(&pid("alice")));
        s.add_participant(pid("alice")).unwrap();
        assert_eq!(s.pending_count(&pid("alice")), Some(0));
        assert_eq!(s.current_round().unwrap().eligible_order, vec![pid("bob")]);
        let second = s.next_turn().unwrap().expect("bob turn");
        assert_eq!(second.participant, pid("bob"));
        assert!(s.next_turn().unwrap().is_none());

        submit(&mut s, "alice", "a2", "t3");
        let round2 = s.start_next_round().unwrap();
        assert_eq!(s.rotation_order(), vec![pid("bob"), pid("alice")]);
        assert_eq!(round2.eligible_order, vec![pid("alice")]);
        let third = s.next_turn().unwrap().expect("alice turn");
        assert_eq!(third.round, round2.number);
        assert_eq!(third.proposal.id, ProposalId::new("a2"));
    }

    #[test]
    fn record_play_completed_rejects_unknown_participant() {
        let mut s = scheduler(&["alice"]);
        assert!(!s.record_play_completed(&pid("ghost")));
        assert_eq!(s.played_count(&pid("ghost")), None);
    }

    #[test]
    fn peek_helpers_do_not_mutate_state() {
        let mut s = scheduler(&["alice", "bob"]);
        assert!(s.next_pending_proposal().is_none());
        assert!(s.ranked_pending().is_empty());
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "alice", "a2", "t2");
        submit(&mut s, "bob", "b1", "t3");

        let ranked = s.ranked_pending();
        assert_eq!(s.next_pending_proposal().as_ref(), ranked.first());
        assert_eq!(s.total_pending(), 3);
        assert_eq!(s.pending_count(&pid("alice")), Some(2));
        assert_eq!(s.pending_count(&pid("bob")), Some(1));
        let priority = s.participant_priority(&pid("alice")).unwrap();
        assert_eq!(priority.played_count, 0);
        assert_eq!(priority.last_played_seq, None);
        assert_eq!(priority.join_seq, 0);
    }

    #[test]
    fn deterministic_state_and_ranking_are_reproducible() {
        fn run() -> FairTurnScheduler {
            let mut s = scheduler(&["alice", "bob", "carol"]);
            submit(&mut s, "alice", "a1", "t1");
            submit(&mut s, "bob", "b1", "t2");
            submit(&mut s, "carol", "c1", "t3");
            let _ = s.next_turn().unwrap();
            complete(&mut s, "alice");
            submit(&mut s, "alice", "a2", "t4");
            s.add_participant(pid("dave")).unwrap();
            submit(&mut s, "dave", "d1", "t5");
            let _ = s.next_turn().unwrap();
            complete(&mut s, "dave");
            assert!(s.remove_participant(&pid("bob")));
            s.add_participant(pid("bob")).unwrap();
            submit(&mut s, "bob", "b2", "t6");
            s
        }

        let first = run();
        let second = run();
        assert_eq!(first.rotation_order(), second.rotation_order());
        assert_eq!(first.ranked_participants(), second.ranked_participants());
        assert_eq!(first.ranked_pending(), second.ranked_pending());
        for participant in first.rotation_order() {
            assert_eq!(
                first.participant_priority(&participant),
                second.participant_priority(&participant)
            );
            assert_eq!(
                first.played_count(&participant),
                second.played_count(&participant)
            );
        }
    }
}
