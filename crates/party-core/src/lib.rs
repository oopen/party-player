//! `party-core` — pure, deterministic domain logic for party-player.
//!
//! This crate contains no I/O, no clocks, no randomness and no async runtime. It implements the
//! fair-turn scheduler, current-track-only skip voting, admission lobby, Auto-DJ transition
//! planning, core entities and the audit trail. All state transitions are driven by explicit
//! inputs so they can be replayed and property-tested.

pub mod audit;
pub mod autodj;
pub mod autofill;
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
    AutoDjDirector, AutoDjMixMode, AutoDjProfile, AutoDjSettings, BeatGrid, CuePoint,
    DIRECTOR_ALGORITHM_VERSION, DSP_ALGORITHM_VERSION, EFFECTS_VERSION, GAIN_ALGORITHM_VERSION,
    GAIN_CACHE_SCHEMA_VERSION, LOUDNESS_ALGORITHM_VERSION, MixModeSource,
    PLAN_CACHE_SCHEMA_VERSION, PlanCache, PlanCacheKey, PlanCacheStats, ScoreComponent,
    TrackAnalysis, TransitionDecision, TransitionEffect, TransitionHistory, TransitionOption,
    TransitionPlan, TransitionPlanOptions, TransitionStyle,
};
pub use autofill::{
    AUTOFILL_RECENT_WINDOW, AUTOFILL_SELECTION_SEED_DEFAULT, AutoFillAnalysisState,
    AutoFillCandidate, AutoFillChoice, AutoFillHistoryEntry, AutoFillInput, AutoFillReason,
    AutoFillRemovalPolicy, AutoFillRemovalReason, AutoFillScore, AutoFillTier, HistoryScore,
    LikedArtistScore, TrackKey, TrackLikeStats, compare_auto_fill_choices,
    compare_auto_fill_scores, history_scores, is_recent_repeat, is_strictly_better_auto_fill_score,
    liked_artist_scores, normalize_artist_key, recent_history_keys, select_auto_fill,
    should_remove_auto_fill, should_remove_before_playback, should_replace_auto_fill,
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
    draft_queue_notification, is_toast_worthy, toast_eligible,
};
pub use ordering::{TrackFeatures, order_proposals, transition_cost};
pub use party::{Participant, Proposal, TrackRef};
pub use scheduler::{
    DEFAULT_MAX_PENDING_PER_PARTICIPANT, FairTurnScheduler, ParticipantPriority, Round, Turn,
};
pub use vote::{GraceWindow, SkipMotion, SkipVoteChoice, VoteError, VoteOutcome};
