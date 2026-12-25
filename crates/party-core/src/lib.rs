//! `party-core` — pure, deterministic domain logic for party-player.
//!
//! This crate contains no I/O, no clocks, no randomness and no async runtime. It implements the
//! fair-turn scheduler, current-track-only skip voting, core entities and the audit trail. All
//! state transitions are driven by explicit inputs so they can be replayed and property-tested.

pub mod audit;
pub mod error;
pub mod ids;
pub mod party;
pub mod scheduler;
pub mod vote;

pub use audit::{AuditEntry, AuditEvent, AuditLog, HostOverride};
pub use error::CoreError;
pub use ids::{ParticipantId, PlaybackId, ProposalId, TrackId};
pub use party::{Participant, Proposal, TrackRef};
pub use scheduler::{DEFAULT_MAX_PENDING_PER_PARTICIPANT, FairTurnScheduler, Round, Turn};
pub use vote::{GraceWindow, SkipMotion, SkipVoteChoice, VoteError, VoteOutcome};
