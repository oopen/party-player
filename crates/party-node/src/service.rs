//! Stateful party orchestration built on `party-core`.

use std::collections::BTreeMap;

use party_core::{
    AuditEntry, AuditEvent, AuditLog, CoreError, DEFAULT_MAX_PENDING_PER_PARTICIPANT,
    FairTurnScheduler, GraceWindow, HostOverride, JoinOutcome, JoinPolicy, JoinRequest, Lobby,
    LobbyError, MAX_DISPLAY_NAME_CHARS, ParticipantId, PlaybackId, Proposal, ProposalId, Round,
    SkipMotion, SkipVoteChoice, TrackRef, Turn, VoteError, VoteOutcome,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum accepted proposal title length (Unicode scalar values).
pub const MAX_PROPOSAL_TITLE_CHARS: usize = 120;

/// Errors returned by the party service.
#[derive(Debug, Error)]
pub enum ServiceError {
    /// Lobby rule violation.
    #[error(transparent)]
    Lobby(#[from] LobbyError),

    /// Scheduler rule violation.
    #[error(transparent)]
    Core(#[from] CoreError),

    /// Skip-vote rule violation.
    #[error(transparent)]
    Vote(#[from] VoteError),

    /// Display name is already used by a pending or approved participant.
    #[error("display name is already in use: {0}")]
    DisplayNameTaken(String),

    /// Provider key or source identifier is invalid.
    #[error("invalid media source: {0}")]
    InvalidSource(String),

    /// Participant is not an approved member of the party.
    #[error("participant is not an approved member: {0}")]
    NotApproved(ParticipantId),

    /// Proposal title is empty or too long.
    #[error("proposal title must contain 1..={MAX_PROPOSAL_TITLE_CHARS} characters")]
    InvalidTitle,

    /// A skip motion was requested while no track is playing.
    #[error("no track is currently playing")]
    NoCurrentPlayback,

    /// A skip motion is already open for the current playback.
    #[error("a skip motion is already open for the current track")]
    MotionAlreadyOpen,

    /// A vote was requested without an open motion.
    #[error("no skip motion is open")]
    NoActiveMotion,
}

/// Result of a guest join request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinResult {
    /// Generated party-scoped participant id.
    pub participant: ParticipantId,
    /// Trimmed display name.
    pub display_name: String,
    /// Whether the guest was admitted immediately or is pending host approval.
    pub outcome: JoinOutcome,
}

/// Pending lobby request view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingJoinView {
    /// Requesting participant id.
    pub participant: ParticipantId,
    /// Display name.
    pub display_name: String,
    /// Arrival sequence.
    pub sequence: u64,
}

/// Approved member view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberView {
    /// Participant id.
    pub participant: ParticipantId,
    /// Display name.
    pub display_name: String,
    /// Number of pending proposals for this member.
    pub pending_count: usize,
}

/// Pending proposal view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingProposalView {
    /// Participant who submitted the proposal.
    pub participant: ParticipantId,
    /// Display name of the participant.
    pub display_name: String,
    /// Proposal id.
    pub proposal_id: ProposalId,
    /// Title shown in the UI.
    pub title: String,
    /// Submission sequence.
    pub submitted_seq: u64,
}

/// Currently playing track view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackView {
    /// Playback instance identifier (scopes skip motions).
    pub playback_id: PlaybackId,
    /// Round in which the turn was granted.
    pub round: u32,
    /// Participant whose proposal is playing.
    pub participant: ParticipantId,
    /// Display name of the participant.
    pub display_name: Option<String>,
    /// Human-readable track title.
    pub title: String,
    /// Media provider key (`youtube`, `manual`, ...).
    pub provider: String,
    /// Provider-specific source identifier (video id, manual title, ...).
    pub source_id: String,
}

/// Skip motion view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipView {
    /// Playback the motion is scoped to.
    pub playback_id: PlaybackId,
    /// Current outcome.
    pub outcome: VoteOutcome,
    /// Number of eligible voters.
    pub eligible_voters: usize,
    /// Yes votes cast.
    pub yes_votes: usize,
    /// No votes cast.
    pub no_votes: usize,
    /// Votes cast so far.
    pub votes_cast: usize,
    /// Whether the motion is still open.
    pub open: bool,
}

/// Serializable snapshot of the party sent to the UI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartySnapshot {
    /// Party display name.
    pub party_name: String,
    /// Current admission policy.
    pub join_policy: JoinPolicy,
    /// Pending join requests, in arrival order.
    pub pending_joins: Vec<PendingJoinView>,
    /// Approved members.
    pub members: Vec<MemberView>,
    /// Pending proposals across all members, in submission order.
    pub pending_proposals: Vec<PendingProposalView>,
    /// Active round, if any.
    pub current_round: Option<Round>,
    /// Currently playing track, if any.
    pub current_playback: Option<PlaybackView>,
    /// Skip motion, if any.
    pub skip: Option<SkipView>,
    /// Append-only audit log (chronological).
    pub audit: Vec<AuditEntry>,
}

#[derive(Clone, Debug)]
struct PlaybackState {
    playback_id: PlaybackId,
    round: u32,
    proposal: Proposal,
}

/// In-memory party orchestration service.
#[derive(Debug)]
pub struct PartyService {
    party_name: String,
    lobby: Lobby,
    scheduler: FairTurnScheduler,
    display_names: BTreeMap<ParticipantId, String>,
    proposal_titles: BTreeMap<ProposalId, String>,
    audit: AuditLog,
    next_participant_seq: u64,
    next_proposal_seq: u64,
    next_playback_seq: u64,
    current_playback: Option<PlaybackState>,
    skip: Option<SkipMotion>,
}

impl PartyService {
    /// Creates a new party with an empty queue and an approval-required lobby.
    #[must_use]
    pub fn new(party_name: impl Into<String>) -> Self {
        let name = party_name.into();
        let trimmed = name.trim();
        let party_name = if trimmed.is_empty() {
            "Party".to_owned()
        } else {
            trimmed.to_owned()
        };
        let scheduler = FairTurnScheduler::new(
            std::iter::empty::<ParticipantId>(),
            DEFAULT_MAX_PENDING_PER_PARTICIPANT,
        )
        .expect("default pending cap is valid");
        Self {
            party_name,
            lobby: Lobby::default(),
            scheduler,
            display_names: BTreeMap::new(),
            proposal_titles: BTreeMap::new(),
            audit: AuditLog::new(),
            next_participant_seq: 0,
            next_proposal_seq: 0,
            next_playback_seq: 0,
            current_playback: None,
            skip: None,
        }
    }

    /// Returns the party display name.
    #[must_use]
    pub fn party_name(&self) -> &str {
        &self.party_name
    }

    /// Returns the current join policy.
    #[must_use]
    pub fn join_policy(&self) -> JoinPolicy {
        self.lobby.policy()
    }

    /// Changes the lobby admission policy.
    pub fn set_join_policy(&mut self, policy: JoinPolicy) {
        self.lobby.set_policy(policy);
    }

    /// Returns the audit log.
    #[must_use]
    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    /// Returns the active round, if any.
    #[must_use]
    pub fn current_round(&self) -> Option<&Round> {
        self.scheduler.current_round()
    }

    /// Returns the current playback, if any.
    #[must_use]
    pub fn current_playback(&self) -> Option<&Proposal> {
        self.current_playback
            .as_ref()
            .map(|playback| &playback.proposal)
    }

    fn display_name_taken(&self, candidate: &str) -> bool {
        let lowered = candidate.to_lowercase();
        self.lobby
            .pending_requests()
            .iter()
            .chain(self.lobby.approved_members())
            .any(|request| request.display_name.to_lowercase() == lowered)
    }

    /// Registers a guest join request, generating a party-scoped participant id.
    pub fn request_join(
        &mut self,
        display_name: impl AsRef<str>,
    ) -> Result<JoinResult, ServiceError> {
        let trimmed = display_name.as_ref().trim();
        if trimmed.is_empty() {
            return Err(LobbyError::EmptyDisplayName.into());
        }
        if trimmed.chars().count() > MAX_DISPLAY_NAME_CHARS {
            return Err(LobbyError::DisplayNameTooLong {
                max: MAX_DISPLAY_NAME_CHARS,
            }
            .into());
        }
        if self.display_name_taken(trimmed) {
            return Err(ServiceError::DisplayNameTaken(trimmed.to_owned()));
        }

        let participant = ParticipantId::new(format!("p-{}", self.next_participant_seq));
        self.next_participant_seq += 1;
        let outcome = self.lobby.request_join(participant.clone(), trimmed)?;
        self.display_names
            .insert(participant.clone(), trimmed.to_owned());
        self.audit.record(AuditEvent::JoinRequested {
            participant: participant.clone(),
        });

        if outcome == JoinOutcome::Admitted {
            self.scheduler.add_participant(participant.clone())?;
            self.audit.record(AuditEvent::JoinAdmitted {
                participant: participant.clone(),
            });
        }

        Ok(JoinResult {
            participant,
            display_name: trimmed.to_owned(),
            outcome,
        })
    }

    /// Approves a pending join request and adds the participant to the rotation.
    pub fn approve_join(
        &mut self,
        participant: &ParticipantId,
    ) -> Result<JoinRequest, ServiceError> {
        let request = self.lobby.approve(participant)?;
        self.scheduler
            .add_participant(request.participant.clone())?;
        self.audit.record(AuditEvent::JoinAdmitted {
            participant: request.participant.clone(),
        });
        Ok(request)
    }

    /// Rejects a pending join request.
    pub fn reject_join(
        &mut self,
        participant: &ParticipantId,
    ) -> Result<JoinRequest, ServiceError> {
        let request = self.lobby.reject(participant)?;
        self.display_names.remove(participant);
        self.audit.record(AuditEvent::JoinRejected {
            participant: request.participant.clone(),
        });
        Ok(request)
    }

    /// Submits a manual proposal (title only) for an approved member.
    pub fn submit_proposal(
        &mut self,
        participant: &ParticipantId,
        title: impl AsRef<str>,
    ) -> Result<Proposal, ServiceError> {
        let trimmed = title.as_ref().trim();
        self.submit_external_proposal(participant, trimmed, "manual", trimmed)
    }

    /// Submits a proposal referencing an external media source for an approved member.
    ///
    /// `title` is the human-readable label shown in the UI; `provider` and `source_id` describe
    /// how the playback layer can resolve the media (for example `youtube` + a video id).
    pub fn submit_external_proposal(
        &mut self,
        participant: &ParticipantId,
        title: impl AsRef<str>,
        provider: impl AsRef<str>,
        source_id: impl AsRef<str>,
    ) -> Result<Proposal, ServiceError> {
        if !self.lobby.is_approved(participant) {
            return Err(ServiceError::NotApproved(participant.clone()));
        }
        let trimmed_title = title.as_ref().trim();
        let title_len = trimmed_title.chars().count();
        if title_len == 0 || title_len > MAX_PROPOSAL_TITLE_CHARS {
            return Err(ServiceError::InvalidTitle);
        }
        let provider = provider.as_ref().trim();
        let source_id = source_id.as_ref().trim();
        if provider.is_empty()
            || provider.chars().count() > 32
            || source_id.is_empty()
            || source_id.chars().count() > 256
            || source_id.chars().any(char::is_control)
        {
            return Err(ServiceError::InvalidSource(
                "provider/source id must be non-empty, bounded and free of control characters"
                    .to_owned(),
            ));
        }

        let proposal_id = ProposalId::new(format!("proposal-{}", self.next_proposal_seq));
        self.next_proposal_seq += 1;
        let track = TrackRef::new(provider, source_id);
        let proposal = self
            .scheduler
            .submit_proposal(participant, proposal_id, track)?;
        self.proposal_titles
            .insert(proposal.id.clone(), trimmed_title.to_owned());
        self.audit.record(AuditEvent::ProposalSubmitted {
            participant: participant.clone(),
            proposal: proposal.id.clone(),
        });
        Ok(proposal)
    }

    /// Starts the next fairness round.
    pub fn start_next_round(&mut self) -> Result<Round, ServiceError> {
        Ok(self.scheduler.start_next_round()?)
    }

    /// Grants the next turn of the active round, if any, and makes it the current playback.
    ///
    /// Starting a new playback expires any still-open skip motion from the previous track.
    pub fn next_turn(&mut self) -> Result<Option<Turn>, ServiceError> {
        let next = self.scheduler.next_turn()?;
        if let Some(turn) = &next {
            if let Some(mut motion) = self.skip.take() {
                let playback = motion.playback_id().clone();
                let was_open = motion.is_open();
                let _ = motion.expire();
                if was_open {
                    self.audit.record(AuditEvent::MotionExpired { playback });
                }
            }
            self.next_playback_seq += 1;
            self.current_playback = Some(PlaybackState {
                playback_id: PlaybackId::new(format!("playback-{}", self.next_playback_seq)),
                round: turn.round,
                proposal: turn.proposal.clone(),
            });
        }
        Ok(next)
    }

    /// Opens a skip motion for the current playback.
    ///
    /// `elapsed_secs` is supplied by the caller (playback engine in the real app, a test or
    /// demo value in the console UI).
    pub fn open_skip_motion(&mut self, elapsed_secs: f64) -> Result<(), ServiceError> {
        let playback = self
            .current_playback
            .as_ref()
            .ok_or(ServiceError::NoCurrentPlayback)?;
        if self.skip.as_ref().is_some_and(SkipMotion::is_open) {
            return Err(ServiceError::MotionAlreadyOpen);
        }
        let eligible_voters = self
            .lobby
            .approved_members()
            .into_iter()
            .map(|request| request.participant.clone())
            .collect();
        let motion = SkipMotion::open(
            playback.playback_id.clone(),
            elapsed_secs,
            None,
            eligible_voters,
            GraceWindow::default(),
        )?;
        self.audit.record(AuditEvent::VoteOpened {
            playback: playback.playback_id.clone(),
            eligible_voters: motion.eligible_count(),
        });
        self.skip = Some(motion);
        Ok(())
    }

    /// Casts a final skip-vote ballot for an approved participant.
    pub fn cast_vote(
        &mut self,
        voter: &ParticipantId,
        choice: SkipVoteChoice,
    ) -> Result<VoteOutcome, ServiceError> {
        let playback = self
            .current_playback
            .as_ref()
            .map(|playback| playback.playback_id.clone())
            .ok_or(ServiceError::NoCurrentPlayback)?;
        let motion = self.skip.as_mut().ok_or(ServiceError::NoActiveMotion)?;
        if motion.playback_id() != &playback {
            return Err(ServiceError::NoActiveMotion);
        }
        let outcome = motion.cast_vote(voter, choice)?;
        self.audit.record(AuditEvent::VoteCast {
            playback: playback.clone(),
            voter: voter.clone(),
            choice,
        });
        if outcome != VoteOutcome::Open {
            self.audit
                .record(AuditEvent::VoteResolved { playback, outcome });
        }
        Ok(outcome)
    }

    /// Host override: ends the current playback immediately (the UI/playback layer applies the
    /// fade-out) and expires any open skip motion.
    pub fn host_skip_current(&mut self) -> Result<(), ServiceError> {
        if self.current_playback.is_none() {
            return Err(ServiceError::NoCurrentPlayback);
        }
        if let Some(mut motion) = self.skip.take() {
            let playback = motion.playback_id().clone();
            let was_open = motion.is_open();
            let _ = motion.expire();
            if was_open {
                self.audit.record(AuditEvent::MotionExpired { playback });
            }
        }
        self.audit.record(AuditEvent::HostOverride {
            action: HostOverride::SkipCurrent,
        });
        self.current_playback = None;
        Ok(())
    }

    /// Returns a serializable snapshot of the whole party state.
    #[must_use]
    pub fn snapshot(&self) -> PartySnapshot {
        let pending_joins = self
            .lobby
            .pending_requests()
            .iter()
            .map(|request| PendingJoinView {
                participant: request.participant.clone(),
                display_name: request.display_name.clone(),
                sequence: request.sequence,
            })
            .collect();

        let approved = self.lobby.approved_members();
        let members = approved
            .iter()
            .map(|request| MemberView {
                participant: request.participant.clone(),
                display_name: request.display_name.clone(),
                pending_count: self
                    .scheduler
                    .pending_count(&request.participant)
                    .unwrap_or(0),
            })
            .collect();

        let mut pending_proposals = Vec::new();
        for request in &approved {
            if let Some(proposals) = self.scheduler.pending_for(&request.participant) {
                for proposal in proposals {
                    pending_proposals.push(PendingProposalView {
                        participant: proposal.participant.clone(),
                        display_name: request.display_name.clone(),
                        proposal_id: proposal.id.clone(),
                        title: self
                            .proposal_titles
                            .get(&proposal.id)
                            .cloned()
                            .unwrap_or_else(|| proposal.track.source_id.clone()),
                        submitted_seq: proposal.submitted_seq,
                    });
                }
            }
        }
        pending_proposals.sort_by_key(|proposal| proposal.submitted_seq);

        let current_round = self.scheduler.current_round().cloned();
        let current_playback = self.current_playback.as_ref().map(|playback| PlaybackView {
            playback_id: playback.playback_id.clone(),
            round: playback.round,
            participant: playback.proposal.participant.clone(),
            display_name: self
                .display_names
                .get(&playback.proposal.participant)
                .cloned(),
            title: self
                .proposal_titles
                .get(&playback.proposal.id)
                .cloned()
                .unwrap_or_else(|| playback.proposal.track.source_id.clone()),
            provider: playback.proposal.track.provider.clone(),
            source_id: playback.proposal.track.source_id.clone(),
        });
        let skip = self.skip.as_ref().map(|motion| SkipView {
            playback_id: motion.playback_id().clone(),
            outcome: motion.outcome(),
            eligible_voters: motion.eligible_count(),
            yes_votes: motion.yes_votes(),
            no_votes: motion.no_votes(),
            votes_cast: motion.votes_cast(),
            open: motion.is_open(),
        });

        PartySnapshot {
            party_name: self.party_name.clone(),
            join_policy: self.lobby.policy(),
            pending_joins,
            members,
            pending_proposals,
            current_round,
            current_playback,
            skip,
            audit: self.audit.entries().to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approved_service(names: &[&str]) -> PartyService {
        let mut service = PartyService::new("Test Party");
        for name in names {
            let join = service.request_join(*name).expect("request");
            service.approve_join(&join.participant).expect("approve");
        }
        service
    }

    #[test]
    fn join_requests_require_approval_and_names_are_unique() {
        let mut service = PartyService::new("Friday");
        let alice = service.request_join("  Alice  ").expect("request");
        assert_eq!(alice.outcome, JoinOutcome::Pending);
        assert_eq!(alice.display_name, "Alice");

        let duplicate = service.request_join("alice").unwrap_err();
        assert!(matches!(duplicate, ServiceError::DisplayNameTaken(_)));

        let snapshot = service.snapshot();
        assert_eq!(snapshot.pending_joins.len(), 1);
        assert!(snapshot.members.is_empty());

        service.approve_join(&alice.participant).expect("approve");
        let snapshot = service.snapshot();
        assert!(snapshot.pending_joins.is_empty());
        assert_eq!(snapshot.members.len(), 1);
        assert_eq!(snapshot.members[0].display_name, "Alice");

        let bob = service.request_join("Bob").expect("request");
        service.reject_join(&bob.participant).expect("reject");
        // Rejected guests can request again and the name is free again.
        let bob_again = service.request_join("Bob").expect("re-request");
        assert_eq!(bob_again.outcome, JoinOutcome::Pending);
    }

    #[test]
    fn open_lobby_admits_immediately() {
        let mut service = PartyService::new("Open Party");
        service.set_join_policy(JoinPolicy::Open);
        let join = service.request_join("Alice").expect("join");
        assert_eq!(join.outcome, JoinOutcome::Admitted);
        let snapshot = service.snapshot();
        assert_eq!(snapshot.join_policy, JoinPolicy::Open);
        assert_eq!(snapshot.members.len(), 1);
        assert_eq!(snapshot.current_playback, None);
    }

    #[test]
    fn proposals_flow_through_rounds_and_turns() {
        let mut service = approved_service(&["alice", "bob", "carol"]);
        let ids: Vec<ParticipantId> = service
            .snapshot()
            .members
            .iter()
            .map(|member| member.participant.clone())
            .collect();
        service
            .submit_proposal(&ids[0], "Track A1")
            .expect("proposal");
        service
            .submit_proposal(&ids[0], "Track A2")
            .expect("proposal");
        service
            .submit_proposal(&ids[1], "Track B1")
            .expect("proposal");

        let snapshot = service.snapshot();
        assert_eq!(snapshot.pending_proposals.len(), 3);
        assert_eq!(snapshot.current_playback, None);

        let round = service.start_next_round().expect("round");
        assert_eq!(round.number, 1);
        assert_eq!(round.eligible_order, vec![ids[0].clone(), ids[1].clone()]);

        let first = service.next_turn().expect("turn").expect("first turn");
        assert_eq!(first.proposal.track.source_id, "Track A1");
        let snapshot = service.snapshot();
        assert_eq!(
            snapshot.current_playback.as_ref().unwrap().title,
            "Track A1"
        );
        assert_eq!(
            snapshot
                .current_playback
                .as_ref()
                .unwrap()
                .display_name
                .as_deref(),
            Some("alice")
        );
        assert_eq!(snapshot.pending_proposals.len(), 2);

        let second = service.next_turn().expect("turn").expect("second turn");
        assert_eq!(second.proposal.track.source_id, "Track B1");
        assert!(service.next_turn().expect("turn").is_none());
        assert!(service.snapshot().current_round.is_none());
    }

    #[test]
    fn external_proposals_keep_title_and_media_source() {
        let mut service = approved_service(&["alice"]);
        let alice = service.snapshot().members[0].participant.clone();
        let proposal = service
            .submit_external_proposal(
                &alice,
                "Daft Punk - One More Time",
                "youtube",
                "A2VpR8HahKc",
            )
            .expect("external proposal");
        assert_eq!(proposal.track.provider, "youtube");
        assert_eq!(proposal.track.source_id, "A2VpR8HahKc");
        let snapshot = service.snapshot();
        assert_eq!(
            snapshot.pending_proposals[0].title,
            "Daft Punk - One More Time"
        );

        service.start_next_round().expect("round");
        service.next_turn().expect("turn").expect("turn exists");
        let playback = service.snapshot().current_playback.expect("playback");
        assert_eq!(playback.title, "Daft Punk - One More Time");
        assert_eq!(playback.provider, "youtube");
        assert_eq!(playback.source_id, "A2VpR8HahKc");

        assert!(matches!(
            service
                .submit_external_proposal(&alice, "Title", "", "id")
                .unwrap_err(),
            ServiceError::InvalidSource(_)
        ));
        assert!(matches!(
            service
                .submit_external_proposal(&alice, "Title", "youtube", "bad\nid")
                .unwrap_err(),
            ServiceError::InvalidSource(_)
        ));
    }

    #[test]
    fn proposals_are_validated() {
        let mut service = approved_service(&["alice"]);
        let alice = service.snapshot().members[0].participant.clone();
        assert!(matches!(
            service.submit_proposal(&alice, "   ").unwrap_err(),
            ServiceError::InvalidTitle
        ));
        let too_long = "x".repeat(MAX_PROPOSAL_TITLE_CHARS + 1);
        assert!(matches!(
            service.submit_proposal(&alice, too_long).unwrap_err(),
            ServiceError::InvalidTitle
        ));
        let stranger = ParticipantId::new("stranger");
        assert!(matches!(
            service.submit_proposal(&stranger, "Track").unwrap_err(),
            ServiceError::NotApproved(_)
        ));
    }

    #[test]
    fn skip_vote_requires_playback_grace_and_strict_majority() {
        let mut service = approved_service(&["alice", "bob", "carol"]);
        let ids: Vec<ParticipantId> = service
            .snapshot()
            .members
            .iter()
            .map(|member| member.participant.clone())
            .collect();
        assert!(matches!(
            service.open_skip_motion(60.0).unwrap_err(),
            ServiceError::NoCurrentPlayback
        ));

        service
            .submit_proposal(&ids[0], "Track A")
            .expect("proposal");
        service.start_next_round().expect("round");
        service.next_turn().expect("turn").expect("turn exists");

        let grace_error = service.open_skip_motion(5.0).unwrap_err();
        assert!(matches!(
            grace_error,
            ServiceError::Vote(VoteError::GracePeriodActive { .. })
        ));
        service.open_skip_motion(60.0).expect("motion opens");
        assert!(matches!(
            service.open_skip_motion(60.0).unwrap_err(),
            ServiceError::MotionAlreadyOpen
        ));

        assert_eq!(
            service.cast_vote(&ids[0], SkipVoteChoice::Yes).unwrap(),
            VoteOutcome::Open
        );
        assert_eq!(
            service.cast_vote(&ids[1], SkipVoteChoice::Yes).unwrap(),
            VoteOutcome::Passed
        );
        let snapshot = service.snapshot();
        let skip = snapshot.skip.expect("skip view");
        assert_eq!(skip.outcome, VoteOutcome::Passed);
        assert_eq!(skip.yes_votes, 2);
        assert_eq!(skip.eligible_voters, 3);
        assert!(!skip.open);

        // Voting is closed after the motion passed.
        assert!(matches!(
            service.cast_vote(&ids[2], SkipVoteChoice::No).unwrap_err(),
            ServiceError::Vote(VoteError::MotionClosed(VoteOutcome::Passed))
        ));
        // The audit log contains the opened, cast and resolved events.
        let events: Vec<String> = snapshot
            .audit
            .iter()
            .map(|entry| serde_json::to_value(&entry.event).unwrap().to_string())
            .collect();
        assert!(events.iter().any(|event| event.contains("vote_opened")));
        assert!(events.iter().any(|event| event.contains("vote_resolved")));
    }

    #[test]
    fn next_turn_expires_open_skip_motion() {
        let mut service = approved_service(&["alice", "bob"]);
        let ids: Vec<ParticipantId> = service
            .snapshot()
            .members
            .iter()
            .map(|member| member.participant.clone())
            .collect();
        service.submit_proposal(&ids[0], "A").expect("proposal");
        service.submit_proposal(&ids[1], "B").expect("proposal");
        service.start_next_round().expect("round");
        service.next_turn().expect("turn").expect("turn exists");
        let first_playback = service.snapshot().current_playback.unwrap().playback_id;
        service.open_skip_motion(60.0).expect("motion opens");
        service.cast_vote(&ids[0], SkipVoteChoice::Yes).unwrap();

        service.next_turn().expect("turn").expect("next turn");
        let snapshot = service.snapshot();
        assert!(snapshot.skip.is_none());
        assert_ne!(
            snapshot.current_playback.unwrap().playback_id,
            first_playback
        );
        let expired = snapshot.audit.iter().any(|entry| {
            matches!(
                &entry.event,
                AuditEvent::MotionExpired { playback } if playback == &first_playback
            )
        });
        assert!(expired, "the open motion must expire and be audited");
    }

    #[test]
    fn host_override_skip_clears_playback_and_audits() {
        let mut service = approved_service(&["alice"]);
        let alice = service.snapshot().members[0].participant.clone();
        service.submit_proposal(&alice, "Track").expect("proposal");
        service.start_next_round().expect("round");
        service.next_turn().expect("turn").expect("turn exists");
        service.open_skip_motion(60.0).expect("motion opens");

        service.host_skip_current().expect("host skip");
        let snapshot = service.snapshot();
        assert!(snapshot.current_playback.is_none());
        assert!(snapshot.skip.is_none());
        let audit_text = serde_json::to_string(&snapshot.audit).unwrap();
        assert!(audit_text.contains("host_override"));
        assert!(audit_text.contains("motion_expired"));

        assert!(matches!(
            service.host_skip_current().unwrap_err(),
            ServiceError::NoCurrentPlayback
        ));
    }
}
