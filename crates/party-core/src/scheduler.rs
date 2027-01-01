//! Sliding-round scheduler.
//!
//! Rules:
//! - Every pending proposal belongs to a round. A participant may have at most one title per
//!   round (pending or currently playing).
//! - Submitting assigns the title to the earliest round `>= active_round` where the participant
//!   is not already a member. Files are unlimited by default.
//! - Removing a pending proposal frees its slot in that round.
//! - Pending titles inside each round are ordered by [`crate::ordering::order_proposals`],
//!   anchored on the last title of the previous round (or the currently playing title for the
//!   active round). A change of the last title cascades to the following rounds.
//! - `played_count` remains lifetime statistics only; it never influences ordering.
//! - Removing a participant discards their state and pending proposals.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::ids::{ParticipantId, ProposalId};
use crate::ordering::{TrackFeatures, order_proposals};
use crate::party::{Proposal, TrackRef};

/// Default maximum number of pending proposals per participant (unbounded).
pub const DEFAULT_MAX_PENDING_PER_PARTICIPANT: usize = usize::MAX;

/// A live view of the active sliding round.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Round {
    /// Monotonic round number.
    pub number: u32,
    /// Participants of the active round in playback order (current first, then pending).
    pub eligible_order: Vec<ParticipantId>,
}

/// A granted turn: one pending proposal popped from the active round.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    /// Round in which the turn was granted.
    pub round: u32,
    /// Participant receiving the turn.
    pub participant: ParticipantId,
    /// Proposal popped from the pending queue.
    pub proposal: Proposal,
}

/// Legacy priority view (kept for API compatibility; no longer used for ordering).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ParticipantPriority {
    /// Number of tracks completed normally by the participant.
    pub played_count: u64,
    /// Completion sequence of the most recent completed track, if any.
    pub last_played_seq: Option<u64>,
    /// Stable join sequence.
    pub join_seq: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ParticipantState {
    join_seq: u64,
    played_count: u64,
    last_played_seq: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RoundState {
    /// Participants who already have a title in this round (pending or playing).
    members: BTreeSet<ParticipantId>,
    /// Pending proposals in playback order.
    pending: Vec<Proposal>,
}

/// Pure, deterministic sliding-round scheduler with acoustic ordering.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FairTurnScheduler {
    max_pending_per_participant: usize,
    participants: BTreeMap<ParticipantId, ParticipantState>,
    join_order: Vec<ParticipantId>,
    pending_ids: BTreeSet<ProposalId>,
    features_by_proposal: BTreeMap<ProposalId, TrackFeatures>,
    rounds: BTreeMap<u32, RoundState>,
    active_round: Option<u32>,
    current_proposal: Option<Proposal>,
    current_round_view: Option<Round>,
    next_round_seq: u32,
    next_submission_seq: u64,
    next_play_seq: u64,
    next_join_seq: u64,
}

impl Default for FairTurnScheduler {
    fn default() -> Self {
        Self {
            max_pending_per_participant: DEFAULT_MAX_PENDING_PER_PARTICIPANT,
            participants: BTreeMap::new(),
            join_order: Vec::new(),
            pending_ids: BTreeSet::new(),
            features_by_proposal: BTreeMap::new(),
            rounds: BTreeMap::new(),
            active_round: None,
            current_proposal: None,
            current_round_view: None,
            next_round_seq: 1,
            next_submission_seq: 0,
            next_play_seq: 0,
            next_join_seq: 0,
        }
    }
}

impl FairTurnScheduler {
    /// Creates a scheduler with an initial member list and an optional per-participant cap.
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
            scheduler.add_participant(participant)?;
        }
        Ok(scheduler)
    }

    /// Returns whether a participant is already registered in the scheduler rotation.
    #[must_use]
    pub fn contains_participant(&self, id: &ParticipantId) -> bool {
        self.participants.contains_key(id)
    }

    /// Registers a new participant with zero played count.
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
            },
        );
        Ok(())
    }

    /// Removes a participant and all their pending proposals and round memberships.
    pub fn remove_participant(&mut self, participant: &ParticipantId) -> bool {
        if self.participants.remove(participant).is_none() {
            return false;
        }
        self.join_order.retain(|candidate| candidate != participant);
        for state in self.rounds.values_mut() {
            let before = state.pending.len();
            state.pending.retain(|proposal| {
                if &proposal.participant == participant {
                    self.pending_ids.remove(&proposal.id);
                    false
                } else {
                    true
                }
            });
            let _ = before;
            state.members.remove(participant);
        }
        if self
            .current_proposal
            .as_ref()
            .is_some_and(|proposal| &proposal.participant == participant)
        {
            self.current_proposal = None;
        }
        self.cleanup_rounds();
        self.resort_rounds();
        true
    }

    /// Submits a proposal into the earliest round `>= active_round` where the participant is
    /// not already present.
    pub fn submit_proposal(
        &mut self,
        participant: &ParticipantId,
        proposal_id: ProposalId,
        track: TrackRef,
    ) -> Result<Proposal, CoreError> {
        if !self.participants.contains_key(participant) {
            return Err(CoreError::UnknownParticipant(participant.clone()));
        }
        if self.pending_ids.contains(&proposal_id) {
            return Err(CoreError::DuplicateProposal(proposal_id));
        }
        if self.pending_count(participant).unwrap_or(0) >= self.max_pending_per_participant {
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

        if self.active_round.is_none() {
            if let Some(existing) = self
                .rounds
                .iter()
                .find(|(_, state)| !state.pending.is_empty())
                .map(|(round, _)| *round)
            {
                self.active_round = Some(existing);
            } else {
                let fresh = self.allocate_round();
                self.active_round = Some(fresh);
            }
        }
        let mut round = self.active_round.expect("active round ensured");
        loop {
            if let Some(state) = self.rounds.get(&round) {
                if !state.members.contains(participant) {
                    break;
                }
            } else {
                self.ensure_round(round);
                break;
            }
            round = round.saturating_add(1);
            if !self.rounds.contains_key(&round) {
                self.ensure_round(round);
                break;
            }
        }
        self.ensure_round(round);
        let state = self.rounds.get_mut(&round).expect("round exists");
        state.members.insert(participant.clone());
        state.pending.push(proposal.clone());
        self.pending_ids.insert(proposal_id);
        self.resort_rounds();
        Ok(proposal)
    }

    /// Removes a pending proposal and frees its slot in the round.
    pub fn remove_proposal(&mut self, proposal_id: &ProposalId) -> Option<Proposal> {
        let mut found: Option<(u32, usize, Proposal)> = None;
        for (round, state) in &self.rounds {
            if let Some(index) = state
                .pending
                .iter()
                .position(|proposal| &proposal.id == proposal_id)
            {
                found = Some((*round, index, state.pending[index].clone()));
                break;
            }
        }
        let (round, index, removed) = found?;
        let state = self.rounds.get_mut(&round)?;
        state.pending.remove(index);
        let current_same_participant = self.active_round == Some(round)
            && self
                .current_proposal
                .as_ref()
                .is_some_and(|proposal| proposal.participant == removed.participant);
        if !current_same_participant {
            state.members.remove(&removed.participant);
        }
        self.pending_ids.remove(proposal_id);
        if state.pending.is_empty()
            && !(self.active_round == Some(round) && self.current_proposal.is_some())
        {
            self.rounds.remove(&round);
        }
        self.cleanup_rounds();
        self.resort_rounds();
        Some(removed)
    }

    /// Supplies/updates analysis features for ordering. Safe to call before or after submission.
    pub fn set_proposal_features(&mut self, proposal_id: &ProposalId, features: TrackFeatures) {
        self.features_by_proposal
            .insert(proposal_id.clone(), features);
        self.resort_rounds();
    }

    /// Attaches features to every proposal (pending or current) referencing the same media track.
    pub fn set_track_features(&mut self, provider: &str, source_id: &str, features: TrackFeatures) {
        let ids: Vec<ProposalId> = self
            .rounds
            .values()
            .flat_map(|state| state.pending.iter())
            .chain(self.current_proposal.iter())
            .filter(|proposal| {
                proposal.track.provider == provider && proposal.track.source_id == source_id
            })
            .map(|proposal| proposal.id.clone())
            .collect();
        for id in ids {
            self.features_by_proposal.insert(id, features.clone());
        }
        self.resort_rounds();
    }

    /// Returns features attached to a proposal, if known.
    #[must_use]
    pub fn proposal_features(&self, proposal_id: &ProposalId) -> Option<&TrackFeatures> {
        self.features_by_proposal.get(proposal_id)
    }

    /// Returns the round assigned to a proposal (pending or current).
    #[must_use]
    pub fn round_for_proposal(&self, proposal_id: &ProposalId) -> Option<u32> {
        if self
            .current_proposal
            .as_ref()
            .is_some_and(|proposal| &proposal.id == proposal_id)
        {
            return self.active_round;
        }
        self.rounds.iter().find_map(|(round, state)| {
            state
                .pending
                .iter()
                .any(|proposal| &proposal.id == proposal_id)
                .then_some(*round)
        })
    }

    /// Marks lifetime playback statistics; never changes the queue order.
    pub fn record_play_completed(&mut self, participant: &ParticipantId) -> bool {
        let completion_seq = self.next_play_seq;
        let Some(state) = self.participants.get_mut(participant) else {
            return false;
        };
        state.played_count = state.played_count.saturating_add(1);
        state.last_played_seq = Some(completion_seq);
        self.next_play_seq = self.next_play_seq.saturating_add(1);
        true
    }

    /// Lifetime completed-play count.
    #[must_use]
    pub fn played_count(&self, participant: &ParticipantId) -> Option<u64> {
        self.participants
            .get(participant)
            .map(|state| state.played_count)
    }

    /// Legacy priority view, kept for API compatibility.
    #[must_use]
    pub fn participant_priority(&self, participant: &ParticipantId) -> Option<ParticipantPriority> {
        self.participants
            .get(participant)
            .map(|state| ParticipantPriority {
                played_count: state.played_count,
                last_played_seq: state.last_played_seq,
                join_seq: state.join_seq,
            })
    }

    /// Returns all pending proposals in playback order (with their round number).
    #[must_use]
    pub fn ranked_pending_with_round(&self) -> Vec<(u32, Proposal)> {
        let mut result = Vec::with_capacity(self.total_pending());
        for (round, state) in &self.rounds {
            for proposal in &state.pending {
                result.push((*round, proposal.clone()));
            }
        }
        result
    }

    /// Returns all pending proposals in playback order.
    #[must_use]
    pub fn ranked_pending(&self) -> Vec<Proposal> {
        self.ranked_pending_with_round()
            .into_iter()
            .map(|(_, proposal)| proposal)
            .collect()
    }

    /// Returns the next pending proposal in playback order without mutating state.
    #[must_use]
    pub fn next_pending_proposal(&self) -> Option<Proposal> {
        self.ranked_pending().into_iter().next()
    }

    /// Participants with pending proposals in playback order (unique).
    #[must_use]
    pub fn ranked_participants(&self) -> Vec<ParticipantId> {
        let mut seen = BTreeSet::new();
        let mut participants = Vec::new();
        for proposal in self.ranked_pending() {
            if seen.insert(proposal.participant.clone()) {
                participants.push(proposal.participant);
            }
        }
        participants
    }

    /// Returns the active sliding round view.
    pub fn start_next_round(&mut self) -> Result<Round, CoreError> {
        if self.active_round.is_none() {
            self.active_round = self
                .rounds
                .iter()
                .find(|(_, state)| !state.pending.is_empty())
                .map(|(round, _)| *round);
            self.cleanup_rounds();
        }
        self.current_round_view
            .clone()
            .ok_or(CoreError::NoEligibleParticipants)
    }

    /// Pops the next proposal in playback order and makes it the current playback anchor.
    ///
    /// When the active round has no pending proposal left, it advances to the next non-empty
    /// round. Returns `Ok(None)` when the queue is empty.
    pub fn next_turn(&mut self) -> Result<Option<Turn>, CoreError> {
        self.current_proposal = None;
        if self.active_round.is_none() {
            self.active_round = self
                .rounds
                .iter()
                .find(|(_, state)| !state.pending.is_empty())
                .map(|(round, _)| *round);
        }
        let Some(active) = self.active_round else {
            self.cleanup_rounds();
            return Ok(None);
        };
        let target = if self
            .rounds
            .get(&active)
            .is_some_and(|state| !state.pending.is_empty())
        {
            Some(active)
        } else {
            self.rounds
                .range(active.saturating_add(1)..)
                .find(|(_, state)| !state.pending.is_empty())
                .map(|(round, _)| *round)
        };
        let Some(target) = target else {
            let old_keys: Vec<u32> = self.rounds.keys().copied().collect();
            for key in old_keys {
                self.rounds.remove(&key);
            }
            self.active_round = None;
            self.cleanup_rounds();
            return Ok(None);
        };
        let old_keys: Vec<u32> = self
            .rounds
            .keys()
            .copied()
            .filter(|round| *round < target)
            .collect();
        for key in old_keys {
            self.rounds.remove(&key);
        }
        self.active_round = Some(target);
        let proposal = self
            .rounds
            .get_mut(&target)
            .and_then(|state| {
                if state.pending.is_empty() {
                    None
                } else {
                    Some(state.pending.remove(0))
                }
            })
            .expect("target round has a pending proposal");
        self.current_proposal = Some(proposal.clone());
        self.resort_rounds();
        self.cleanup_rounds();
        Ok(Some(Turn {
            round: target,
            participant: proposal.participant.clone(),
            proposal,
        }))
    }

    /// Returns the active round view, if any.
    #[must_use]
    pub fn current_round(&self) -> Option<&Round> {
        self.current_round_view.as_ref()
    }

    /// Whether an active round exists.
    #[must_use]
    pub fn is_round_active(&self) -> bool {
        self.active_round.is_some()
    }

    /// Current sliding round number (at least 1).
    #[must_use]
    pub fn current_round_number(&self) -> u32 {
        self.current_round_view
            .as_ref()
            .map(|round| round.number)
            .or(self.active_round)
            .unwrap_or_else(|| self.next_round_seq.saturating_sub(1).max(1))
    }

    /// Stable join order.
    #[must_use]
    pub fn rotation_order(&self) -> Vec<ParticipantId> {
        self.join_order.clone()
    }

    /// Configured pending cap.
    #[must_use]
    pub fn max_pending_per_participant(&self) -> usize {
        self.max_pending_per_participant
    }

    /// Number of pending proposals for a participant.
    #[must_use]
    pub fn pending_count(&self, participant: &ParticipantId) -> Option<usize> {
        self.participants.get(participant).map(|_| {
            self.rounds
                .values()
                .map(|state| {
                    state
                        .pending
                        .iter()
                        .filter(|proposal| &proposal.participant == participant)
                        .count()
                })
                .sum()
        })
    }

    /// Pending proposals for a participant in playback order.
    #[must_use]
    pub fn pending_for(&self, participant: &ParticipantId) -> Option<Vec<Proposal>> {
        self.participants.get(participant).map(|_| {
            self.ranked_pending()
                .into_iter()
                .filter(|proposal| &proposal.participant == participant)
                .collect()
        })
    }

    /// Total pending proposals.
    #[must_use]
    pub fn total_pending(&self) -> usize {
        self.rounds.values().map(|state| state.pending.len()).sum()
    }

    fn allocate_round(&mut self) -> u32 {
        let round = self.next_round_seq.max(1);
        self.next_round_seq = round.saturating_add(1);
        self.rounds.entry(round).or_default();
        round
    }

    fn ensure_round(&mut self, round: u32) {
        self.rounds.entry(round).or_default();
        if round >= self.next_round_seq {
            self.next_round_seq = round.saturating_add(1);
        }
    }

    fn cleanup_rounds(&mut self) {
        let has_current = self.current_proposal.is_some();
        if !has_current
            && let Some(active) = self.active_round
            && self
                .rounds
                .get(&active)
                .is_none_or(|state| state.pending.is_empty())
        {
            self.rounds.remove(&active);
            self.active_round = self.rounds.keys().next().copied();
        }
        let active = self.active_round;
        self.rounds.retain(|round, state| {
            !state.pending.is_empty() || (has_current && Some(*round) == active)
        });
        if self.active_round.is_none() {
            self.active_round = self
                .rounds
                .iter()
                .find(|(_, state)| !state.pending.is_empty())
                .map(|(round, _)| *round);
        }
        if let Some(active) = self.active_round
            && !has_current
            && self
                .rounds
                .get(&active)
                .is_none_or(|state| state.pending.is_empty())
        {
            self.rounds.remove(&active);
            self.active_round = self
                .rounds
                .iter()
                .find(|(_, state)| !state.pending.is_empty())
                .map(|(round, _)| *round);
        }
        self.refresh_round_view();
    }

    fn refresh_round_view(&mut self) {
        if self.total_pending() == 0 {
            self.current_round_view = None;
            return;
        }
        self.current_round_view = self.active_round.and_then(|number| {
            let state = self.rounds.get(&number)?;
            let mut eligible_order = Vec::new();
            if let Some(current) = &self.current_proposal {
                eligible_order.push(current.participant.clone());
            }
            for proposal in &state.pending {
                if !eligible_order.contains(&proposal.participant) {
                    eligible_order.push(proposal.participant.clone());
                }
            }
            if eligible_order.is_empty() {
                // Active round only has a current track; expose the next pending participant
                // order from the earliest future round for the live view.
                if let Some(next_state) = self
                    .rounds
                    .iter()
                    .find(|(_, state)| !state.pending.is_empty())
                    .map(|(_, state)| state)
                {
                    for proposal in &next_state.pending {
                        if !eligible_order.contains(&proposal.participant) {
                            eligible_order.push(proposal.participant.clone());
                        }
                    }
                }
            }
            if eligible_order.is_empty() {
                None
            } else {
                Some(Round {
                    number,
                    eligible_order,
                })
            }
        });
    }

    fn resort_rounds(&mut self) {
        let rounds: Vec<u32> = self.rounds.keys().copied().collect();
        let active = self.active_round;
        let current_feature = self
            .current_proposal
            .as_ref()
            .and_then(|proposal| self.features_by_proposal.get(&proposal.id).cloned());
        let features = &self.features_by_proposal;
        let states = &mut self.rounds;
        let mut anchor: Option<TrackFeatures> = None;

        for round in rounds {
            let is_active = Some(round) == active;
            let effective_anchor = if is_active && current_feature.is_some() {
                current_feature.as_ref()
            } else {
                anchor.as_ref()
            };
            let pending = {
                let Some(state) = states.get_mut(&round) else {
                    continue;
                };
                std::mem::take(&mut state.pending)
            };
            let ordered = order_proposals(&pending, effective_anchor, features);
            let next_anchor = ordered
                .last()
                .and_then(|proposal| features.get(&proposal.id).cloned())
                .or_else(|| {
                    if is_active {
                        current_feature.clone()
                    } else {
                        None
                    }
                });
            if let Some(state) = states.get_mut(&round) {
                state.pending = ordered;
            }
            anchor = next_anchor;
        }
        self.refresh_round_view();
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
        FairTurnScheduler::new(members.iter().map(|m| pid(m)), usize::MAX).expect("valid scheduler")
    }

    fn submit(s: &mut FairTurnScheduler, member: &str, proposal: &str, source: &str) -> Proposal {
        s.submit_proposal(&pid(member), ProposalId::new(proposal), track(source))
            .expect("proposal accepted")
    }

    #[test]
    fn sliding_round_places_one_title_per_participant_per_round() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "alice", "a2", "t2");
        submit(&mut s, "alice", "a3", "t3");
        submit(&mut s, "bob", "b1", "t4");

        let ranked = s.ranked_pending_with_round();
        assert_eq!(
            ranked
                .iter()
                .map(|(round, proposal)| (*round, proposal.id.as_str()))
                .collect::<Vec<_>>(),
            vec![(1, "a1"), (1, "b1"), (2, "a2"), (3, "a3")]
        );
        assert_eq!(s.pending_count(&pid("alice")), Some(3));
        assert_eq!(s.pending_count(&pid("bob")), Some(1));
    }

    #[test]
    fn late_participant_joins_active_round_before_future_titles() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "alice", "a2", "t2");
        let first = s.next_turn().unwrap().unwrap();
        assert_eq!(first.round, 1);
        assert_eq!(first.proposal.id.as_str(), "a1");
        // Bob arrives while round 1 is playing: he enters round 1, before Alice's round 2.
        submit(&mut s, "bob", "b1", "t3");
        let ranked = s.ranked_pending_with_round();
        assert_eq!(ranked[0].0, 1);
        assert_eq!(ranked[0].1.id.as_str(), "b1");
        assert_eq!(ranked[1].0, 2);
        assert_eq!(ranked[1].1.id.as_str(), "a2");
        let second = s.next_turn().unwrap().unwrap();
        assert_eq!((second.round, second.proposal.id.as_str()), (1, "b1"));
        let third = s.next_turn().unwrap().unwrap();
        assert_eq!((third.round, third.proposal.id.as_str()), (2, "a2"));
        assert!(s.next_turn().unwrap().is_none());
    }

    #[test]
    fn removing_pending_proposal_frees_the_round_slot() {
        let mut s = scheduler(&["alice", "bob"]);
        submit(&mut s, "alice", "a1", "t1");
        submit(&mut s, "alice", "a2", "t2");
        submit(&mut s, "bob", "b1", "t3");
        let removed = s.remove_proposal(&ProposalId::new("a1")).expect("removed");
        assert_eq!(removed.id.as_str(), "a1");
        assert_eq!(
            s.ranked_pending()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            vec!["b1", "a2"]
        );
        // Alice can immediately add another title back into round 1.
        submit(&mut s, "alice", "a1b", "t4");
        assert_eq!(s.round_for_proposal(&ProposalId::new("a1b")), Some(1));
    }

    #[test]
    fn ordering_anchors_first_track_across_rounds_and_cascades() {
        let mut s = scheduler(&["alice", "bob"]);
        let a1 = submit(&mut s, "alice", "a1", "house-125");
        let b1 = submit(&mut s, "bob", "b1", "disco-110");
        let a2 = submit(&mut s, "alice", "a2", "house-127");
        let b2 = submit(&mut s, "bob", "b2", "metal-170");

        let features = |bpm: f64, style: f32, energy: f32| TrackFeatures {
            bpm: Some(bpm),
            bpm_confidence: 0.9,
            style_vector: vec![style, 1.0 - style],
            energy: Some(energy),
            confidence: 0.9,
            ..TrackFeatures::default()
        };
        s.set_proposal_features(&a1.id, features(125.0, 1.0, 0.7));
        s.set_proposal_features(&b1.id, features(124.0, 1.0, 0.7));
        s.set_proposal_features(&a2.id, features(126.0, 1.0, 0.72));
        s.set_proposal_features(&b2.id, features(170.0, 0.0, 0.9));

        // Round 1 starts with Alice (125 BPM house).
        let first = s.next_turn().unwrap().unwrap();
        assert_eq!(first.proposal.id, a1.id);
        // Round 1 remaining is Bob; Round 2 anchor is Bob's round-1 last (110 BPM disco)
        // but round 2 has house 127 vs metal 170: house 127 is closer to 110? Both far; check
        // deterministic ordering and anchor edge included via direct snapshot order.
        let ranked = s.ranked_pending();
        assert_eq!(ranked.len(), 3);
        assert!(ranked.iter().any(|p| p.id == b1.id));
        assert!(ranked.iter().any(|p| p.id == a2.id));
        assert!(ranked.iter().any(|p| p.id == b2.id));

        // With a house anchor, round 2 starts with house 127 before metal 170.
        assert_eq!(ranked[0].id, b1.id);
        let second = s.next_turn().unwrap().unwrap();
        assert_eq!(second.proposal.id, b1.id);
        let third = s.next_turn().unwrap().unwrap();
        assert_eq!(third.proposal.id, a2.id);
    }

    #[test]
    fn position_is_not_played_count_based_and_remove_participant_cleans_up() {
        let mut s = scheduler(&["alice", "bob"]);
        assert_eq!(s.played_count(&pid("alice")), Some(0));
        assert!(s.record_play_completed(&pid("alice")));
        assert_eq!(s.played_count(&pid("alice")), Some(1));
        submit(&mut s, "alice", "a1", "t1");
        assert!(s.remove_participant(&pid("alice")));
        assert!(!s.remove_participant(&pid("alice")));
        assert_eq!(s.pending_count(&pid("alice")), None);
        assert_eq!(s.total_pending(), 0);
        assert!(s.next_turn().unwrap().is_none());
    }
}
