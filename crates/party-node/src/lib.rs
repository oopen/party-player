//! `party-node` — orchestration service for a party hosted by the Master app.
//!
//! This crate wires the pure domain rules of `party-core` into a single stateful service:
//! lobby admission, fair-turn scheduling, current playback, skip motions and the audit trail.
//! It is deliberately storage- and UI-agnostic so the same service can later be driven by
//! the embedded guest web server (axum), Tauri IPC commands, or tests. SQLite persistence
//! and network transports are added by later specs around this service.

mod service;

pub use service::{
    HOST_PARTICIPANT_ID, JoinResult, MAX_PLAYBACK_HISTORY_ENTRIES, MAX_PROPOSAL_TITLE_CHARS,
    MAX_TRACK_ARTIST_CHARS, MAX_TRACK_METADATA_ENTRIES, MemberView, PartyService, PartySnapshot,
    PendingJoinView, PendingProposalView, PlaybackHistoryEntry, PlaybackOutcome, PlaybackView,
    ServiceError, SkipView, TrackMetadata,
};
