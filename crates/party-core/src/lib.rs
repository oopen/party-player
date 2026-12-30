//! `party-core` — pure, deterministic domain logic for party-player.
//!
//! This crate contains no I/O, no clocks, no randomness and no async runtime. It implements the
//! fair-turn scheduler, current-track-only skip voting, admission lobby, Auto-DJ transition
//! planning, core entities and the audit trail. All state transitions are driven by explicit
//! inputs so they can be replayed and property-tested.

pub mod audit;
pub mod autodj;
pub mod error;
pub mod events;
pub mod ids;
pub mod lobby;
pub mod notifications;
pub mod ordering;
pub mod party;
pub mod scheduler;
pub mod vote;

pub use audit::{AuditEntry, AuditEvent, AuditLog, HostOverride};
pub use autodj::{
    AutoDjDirector, AutoDjProfile, AutoDjSettings, BeatGrid, CuePoint, TrackAnalysis,
    TransitionDecision, TransitionEffect, TransitionStyle,
};
pub use error::CoreError;
pub use events::{
    DomainEvent, DomainEventKind, EventActor, EventBus, EventTrack, REMOVAL_REASON_HOST_REMOVED,
    REMOVAL_REASON_OFFLINE_GRACE_EXPIRED, SKIP_REJECTION_REASON_EXPIRED,
    SKIP_REJECTION_REASON_REJECTED,
};
pub use ids::{ParticipantId, PlaybackId, ProposalId, TrackId};
pub use lobby::{JoinOutcome, JoinPolicy, JoinRequest, Lobby, LobbyError, MAX_DISPLAY_NAME_CHARS};
pub use notifications::{
    NotificationCategory, NotificationDraft, NotificationPreferences, draft_from_domain_event,
    is_toast_worthy, toast_eligible,
};
pub use ordering::{TrackFeatures, order_proposals, transition_cost};
pub use party::{Participant, Proposal, TrackRef};
pub use scheduler::{
    DEFAULT_MAX_PENDING_PER_PARTICIPANT, FairTurnScheduler, ParticipantPriority, Round, Turn,
};
pub use vote::{GraceWindow, SkipMotion, SkipVoteChoice, VoteError, VoteOutcome};
