//! Error types for the scheduler and proposal submission rules.

use thiserror::Error;

use crate::ids::{ParticipantId, ProposalId};

/// Errors returned by the fair-turn scheduler.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum CoreError {
    /// The participant joining the party is already registered.
    #[error("participant already exists: {0}")]
    DuplicateParticipant(ParticipantId),

    /// A proposal referenced an unknown participant.
    #[error("unknown participant: {0}")]
    UnknownParticipant(ParticipantId),

    /// A proposal identifier was submitted twice (and is still pending).
    #[error("proposal already pending: {0}")]
    DuplicateProposal(ProposalId),

    /// The participant already has the maximum allowed pending proposals.
    #[error("pending proposal limit reached for {participant} (max {max})")]
    PendingLimitReached {
        /// Participant whose queue is full.
        participant: ParticipantId,
        /// Configured maximum number of pending proposals per participant.
        max: usize,
    },

    /// The configured pending cap must be at least one.
    #[error("max_pending_per_participant must be at least 1")]
    InvalidPendingLimit,

    /// A new round was requested while the current round still has turns.
    #[error("a round is already in progress")]
    RoundInProgress,

    /// No participant currently has a pending proposal.
    #[error("no eligible participants with pending proposals")]
    NoEligibleParticipants,

    /// `next_turn` was called while no round is active.
    #[error("no active round")]
    NoActiveRound,
}
